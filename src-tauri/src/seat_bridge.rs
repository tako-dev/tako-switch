use crate::adapters::antigravity::AntigravityAdapter;
use crate::adapters::DesktopAppAdapter;
use crate::config::{
    backup_file_once, effective_agy_api_key, read_or_create_device_id, read_switch_state,
    write_atomic, AppPaths,
};
use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::{combinators::BoxBody, BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType, PKCS_ECDSA_P256_SHA256,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio_rustls::TlsAcceptor;

pub const DEFAULT_SEAT_GATEWAY_URL: &str = "https://seat.shiroha.tech";
pub const PLACEHOLDER_ACCESS_PREFIX: &str = "ya29.tako-seat.";
pub const PLACEHOLDER_REFRESH_TOKEN: &str = "tako-seat-placeholder-rt";

pub const INTERCEPTED_GOOGLE_HOSTS: &[&str] = &[
    "daily-cloudcode-pa.googleapis.com",
    "cloudcode-pa.googleapis.com",
    "aicode.googleapis.com",
    "agentaicode.googleapis.com",
    "businessaicode.googleapis.com",
    "www.googleapis.com",
    "oauth2.googleapis.com",
];

pub const STUB_EMPTY_HOSTS: &[&str] = &[
    "lh3.googleusercontent.com",
    "fonts.googleapis.com",
    "fonts.gstatic.com",
];

pub const SWALLOW_TELEMETRY_HOSTS: &[&str] = &[
    "play.googleapis.com",
    "feedback-pa.googleapis.com",
    "safebrowsing.googleapis.com",
];

pub const BLOCKED_PRIVACY_HOSTS: &[&str] = &[
    "drive.googleapis.com",
    "gmail.googleapis.com",
    "calendar.googleapis.com",
    "docs.googleapis.com",
    "people.googleapis.com",
    "agentregistry.googleapis.com",
];

pub const SEAT_UNSET_ENV_KEYS: &[&str] = &[
    "AGY_LLM_GATEWAY_URL",
    "AGY_LLM_GATEWAY_API_KEY",
    "AGY_LLM_GATEWAY_MODELS",
    "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
    "WIRE_PROTOCOL",
    "GOOGLE_GEMINI_BASE_URL",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "AICODE_ENDPOINT_URL",
    "ALL_PROXY",
    "all_proxy",
];

const HOP_BY_HOP_HEADERS: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "host",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalAuthInspection {
    pub has_live_personal_cli_token: bool,
    pub has_live_personal_hub_token: bool,
    pub has_live_placeholder: bool,
    pub has_backup_cli_token: bool,
    pub has_backup_hub_token: bool,
    pub has_backup_installation_id: bool,
    pub cli_token_path: String,
    pub hub_token_path: String,
    pub backup_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalRestoreResult {
    pub restored_cli: bool,
    pub restored_hub: bool,
    pub restored_installation_id: bool,
    pub cleared_placeholders: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatAlertPayload {
    pub event: String,
    pub http_status: u16,
    pub host: String,
    pub path: String,
    pub at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatLeaseSummary {
    pub lease_id: i64,
    pub account_code: String,
    pub account_email: String,
    pub slot_no: i64,
    pub client_kind: String,
    pub expires_at: String,
    pub remain_quota: i64,
    pub remain_cny: f64,
    pub reused_existing: bool,
    pub personal_backed_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeatStatusSnapshot {
    pub running: bool,
    pub gateway_url: String,
    pub has_tako_credential: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ca_cert_path: Option<String>,
    pub restore_on_exit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease: Option<SeatLeaseSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_alert: Option<SeatAlertPayload>,
    pub personal_auth: PersonalAuthInspection,
}

#[derive(Debug, Clone, Deserialize)]
struct AcquireLeaseResponse {
    lease_id: i64,
    lease_token: String,
    account_code: String,
    account_email: String,
    #[serde(default)]
    installation_id: Option<String>,
    slot_no: i64,
    expires_at: String,
    remain_quota: i64,
    remain_cny: f64,
    #[serde(default)]
    reused_existing: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct GatewayErrorBody {
    #[serde(default)]
    error: String,
    #[serde(default)]
    code: String,
}

pub fn normalize_client_kind(raw: &str) -> (&'static str, &'static str) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cli" | "agy-cli" => ("cli", "agy-cli"),
        "ide" | "antigravity-ide" => ("ide", "antigravity-ide"),
        _ => ("hub", "antigravity-hub"),
    }
}

pub fn resolve_seat_gateway_url(paths: &AppPaths, override_url: Option<&str>) -> String {
    if let Some(u) = override_url.map(str::trim).filter(|s| !s.is_empty()) {
        return u.trim_end_matches('/').to_string();
    }
    if let Ok(env_url) = std::env::var("TAKO_SEAT_GATEWAY_URL") {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            return trimmed.trim_end_matches('/').to_string();
        }
    }
    let state = read_switch_state(paths);
    if let Some(saved) = state
        .agy_seat_gateway_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return saved.trim_end_matches('/').to_string();
    }
    DEFAULT_SEAT_GATEWAY_URL.to_string()
}

pub fn resolve_seat_api_key(paths: &AppPaths) -> Option<String> {
    if let Ok(k) = std::env::var("TAKO_SEAT_API_KEY") {
        let t = k.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    effective_agy_api_key(paths)
}

fn seat_ca_dir(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("seat-ca")
}

fn seat_backup_dir(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("seat-backup")
}

fn gemini_cli_token_path(paths: &AppPaths) -> PathBuf {
    paths
        .home
        .join(".gemini")
        .join("antigravity-cli")
        .join("antigravity-oauth-token")
}

fn gemini_hub_token_path(paths: &AppPaths) -> PathBuf {
    paths
        .home
        .join(".gemini")
        .join("jetski-standalone-oauth-token")
}

fn gemini_cli_install_id_path(paths: &AppPaths) -> PathBuf {
    paths
        .home
        .join(".gemini")
        .join("antigravity-cli")
        .join("installation_id")
}

fn gemini_hub_install_id_path(paths: &AppPaths) -> PathBuf {
    paths
        .home
        .join(".gemini")
        .join("antigravity")
        .join("installation_id")
}

pub fn is_placeholder_token_content(raw: &str) -> bool {
    if raw.trim().is_empty() {
        return false;
    }
    if raw.contains(PLACEHOLDER_ACCESS_PREFIX) || raw.contains(PLACEHOLDER_REFRESH_TOKEN) {
        return true;
    }
    if let Ok(val) = serde_json::from_str::<Value>(raw) {
        let top_acc = val
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or("");
        let top_rt = val
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or("");
        let nested_acc = val
            .get("token")
            .and_then(|t| t.get("access_token"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let nested_rt = val
            .get("token")
            .and_then(|t| t.get("refresh_token"))
            .and_then(Value::as_str)
            .unwrap_or("");
        return top_acc.starts_with(PLACEHOLDER_ACCESS_PREFIX)
            || top_rt == PLACEHOLDER_REFRESH_TOKEN
            || nested_acc.starts_with(PLACEHOLDER_ACCESS_PREFIX)
            || nested_rt == PLACEHOLDER_REFRESH_TOKEN;
    }
    false
}

pub fn inspect_personal_google_auth(paths: &AppPaths) -> PersonalAuthInspection {
    let cli_path = gemini_cli_token_path(paths);
    let hub_path = gemini_hub_token_path(paths);
    let bak_dir = seat_backup_dir(paths);

    let cli_raw = fs::read_to_string(&cli_path).ok();
    let hub_raw = fs::read_to_string(&hub_path).ok();

    let cli_placeholder = cli_raw
        .as_deref()
        .is_some_and(is_placeholder_token_content);
    let hub_placeholder = hub_raw
        .as_deref()
        .is_some_and(is_placeholder_token_content);

    PersonalAuthInspection {
        has_live_personal_cli_token: cli_raw
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty() && !cli_placeholder),
        has_live_personal_hub_token: hub_raw
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty() && !hub_placeholder),
        has_live_placeholder: cli_placeholder || hub_placeholder,
        has_backup_cli_token: bak_dir.join("antigravity-oauth-token.bak").exists(),
        has_backup_hub_token: bak_dir.join("jetski-standalone-oauth-token.bak").exists(),
        has_backup_installation_id: bak_dir.join("antigravity_installation_id.bak").exists(),
        cli_token_path: cli_path.to_string_lossy().to_string(),
        hub_token_path: hub_path.to_string_lossy().to_string(),
        backup_dir: bak_dir.to_string_lossy().to_string(),
    }
}

fn backup_once_if_real(live_path: &Path, backup_path: &Path) -> Result<bool, String> {
    if backup_path.exists() {
        return Ok(false);
    }
    let Ok(raw) = fs::read_to_string(live_path) else {
        return Ok(false);
    };
    if raw.trim().is_empty() || is_placeholder_token_content(&raw) {
        return Ok(false);
    }
    write_atomic(backup_path, raw.as_bytes(), true)?;
    Ok(true)
}

pub fn write_placeholder_tokens(
    paths: &AppPaths,
    lease_token: &str,
    account_email: &str,
) -> Result<bool, String> {
    let bak_dir = seat_backup_dir(paths);
    let cli_path = gemini_cli_token_path(paths);
    let hub_path = gemini_hub_token_path(paths);
    let cli_bak = bak_dir.join("antigravity-oauth-token.bak");
    let hub_bak = bak_dir.join("jetski-standalone-oauth-token.bak");

    let mut backed_up = false;
    if backup_once_if_real(&cli_path, &cli_bak)? {
        backed_up = true;
    }
    if backup_once_if_real(&hub_path, &hub_bak)? {
        backed_up = true;
    }

    let payload = json!({
        "token": {
            "access_token": lease_token,
            "token_type": "Bearer",
            "refresh_token": PLACEHOLDER_REFRESH_TOKEN,
            "expiry": "2099-01-01T00:00:00Z",
            "expires_in": 3599
        },
        "auth_method": "consumer",
        "id_token_email": account_email
    });
    let mut bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("序列化占位凭证失败: {e}"))?;
    bytes.push(b'\n');

    write_atomic(&cli_path, &bytes, true)?;
    write_atomic(&hub_path, &bytes, true)?;

    for sdir in [
        paths.home.join(".gemini").join("antigravity-cli"),
        paths.home.join(".gemini").join("antigravity"),
    ] {
        let settings_path = sdir.join("settings.json");
        if !settings_path.exists() {
            let _ = write_atomic(&settings_path, b"{\n  \"useAiCredits\": false\n}\n", true);
        }
    }

    Ok(backed_up || cli_bak.exists() || hub_bak.exists())
}

pub fn apply_cloud_installation_id(
    paths: &AppPaths,
    installation_id: Option<&str>,
) -> Result<(), String> {
    let Some(clean_id) = installation_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let cli_iid = gemini_cli_install_id_path(paths);
    let hub_iid = gemini_hub_install_id_path(paths);
    let bak_iid = seat_backup_dir(paths).join("antigravity_installation_id.bak");

    if !bak_iid.exists() {
        let existing = fs::read_to_string(&cli_iid)
            .ok()
            .or_else(|| fs::read_to_string(&hub_iid).ok());
        if let Some(orig) = existing {
            if !orig.trim().is_empty() && orig.trim() != clean_id {
                write_atomic(&bak_iid, orig.as_bytes(), true)?;
            }
        }
    }

    write_atomic(&cli_iid, clean_id.as_bytes(), true)?;
    write_atomic(&hub_iid, clean_id.as_bytes(), true)?;
    Ok(())
}

pub fn prepare_desktop_app_storage(
    paths: &AppPaths,
    account_email: &str,
    disable_auto_update: bool,
) -> Result<(), String> {
    let app_storage = AntigravityAdapter::app_storage_path(paths);
    let _ = backup_file_once(paths, "antigravity", "app_storage.json", &app_storage);
    let mut root = fs::read_to_string(&app_storage)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Map<String, Value>>(&raw).ok())
        .unwrap_or_default();

    let clean_email = account_email.trim();
    if !clean_email.is_empty() {
        let prev_user_bak = seat_backup_dir(paths).join("last_login_username.bak");
        if !prev_user_bak.exists() {
            if let Some(existing) = root
                .get("agy.onboarding.lastLoginUsername")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != clean_email)
            {
                let _ = write_atomic(&prev_user_bak, existing.as_bytes(), true);
            }
        }
    }

    let mut desired: Vec<(&str, String)> = vec![
        ("ide-install-wizard-shown", "true".to_string()),
        ("agy.onboarding.lastLoginIsGcpTos", "false".to_string()),
        ("agy.onboarding.welcomeModalSeen", "true".to_string()),
        (
            "jetski.onboarding.cloudResourceDisclosureSeen",
            "true".to_string(),
        ),
        ("didAskForNotificationPermission", "true".to_string()),
    ];
    if !clean_email.is_empty() {
        desired.push(("agy.onboarding.lastLoginUsername", clean_email.to_string()));
    }
    if disable_auto_update {
        desired.push(("autoCheckForUpdates", "false".to_string()));
    }

    let mut changed = false;
    for (k, v) in desired {
        if root.get(k).and_then(Value::as_str) != Some(v.as_str()) {
            root.insert(k.to_string(), Value::String(v));
            changed = true;
        }
    }
    if !changed && app_storage.exists() {
        return Ok(());
    }
    let bytes = serde_json::to_vec_pretty(&Value::Object(root))
        .map_err(|e| format!("序列化 app_storage.json 失败: {e}"))?;
    write_atomic(&app_storage, &bytes, false)
}

pub fn restore_personal_or_clear_placeholder(
    paths: &AppPaths,
) -> Result<PersonalRestoreResult, String> {
    let bak_dir = seat_backup_dir(paths);
    let cli_path = gemini_cli_token_path(paths);
    let hub_path = gemini_hub_token_path(paths);
    let cli_bak = bak_dir.join("antigravity-oauth-token.bak");
    let hub_bak = bak_dir.join("jetski-standalone-oauth-token.bak");
    let iid_bak = bak_dir.join("antigravity_installation_id.bak");

    let mut res = PersonalRestoreResult {
        restored_cli: false,
        restored_hub: false,
        restored_installation_id: false,
        cleared_placeholders: 0,
    };

    if cli_bak.exists() {
        let raw = fs::read(&cli_bak).map_err(|e| format!("读取 CLI 备份失败: {e}"))?;
        write_atomic(&cli_path, &raw, true)?;
        let _ = fs::remove_file(&cli_bak);
        res.restored_cli = true;
    } else if let Ok(live) = fs::read_to_string(&cli_path) {
        if is_placeholder_token_content(&live) {
            let _ = fs::remove_file(&cli_path);
            res.cleared_placeholders += 1;
        }
    }

    if hub_bak.exists() {
        let raw = fs::read(&hub_bak).map_err(|e| format!("读取 Hub 备份失败: {e}"))?;
        write_atomic(&hub_path, &raw, true)?;
        let _ = fs::remove_file(&hub_bak);
        res.restored_hub = true;
    } else if let Ok(live) = fs::read_to_string(&hub_path) {
        if is_placeholder_token_content(&live) {
            let _ = fs::remove_file(&hub_path);
            res.cleared_placeholders += 1;
        }
    }

    if iid_bak.exists() {
        let raw = fs::read(&iid_bak).map_err(|e| format!("读取 installation_id 备份失败: {e}"))?;
        write_atomic(&gemini_cli_install_id_path(paths), &raw, true)?;
        write_atomic(&gemini_hub_install_id_path(paths), &raw, true)?;
        let _ = fs::remove_file(&iid_bak);
        res.restored_installation_id = true;
    }

    let prev_user_bak = bak_dir.join("last_login_username.bak");
    if prev_user_bak.exists() {
        if let Ok(prev_user) = fs::read_to_string(&prev_user_bak) {
            let trimmed = prev_user.trim();
            if !trimmed.is_empty() {
                let app_storage = AntigravityAdapter::app_storage_path(paths);
                let mut root = fs::read_to_string(&app_storage)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<serde_json::Map<String, Value>>(&raw).ok())
                    .unwrap_or_default();
                root.insert(
                    "agy.onboarding.lastLoginUsername".to_string(),
                    Value::String(trimmed.to_string()),
                );
                if let Ok(bytes) = serde_json::to_vec_pretty(&Value::Object(root)) {
                    let _ = write_atomic(&app_storage, &bytes, false);
                }
            }
        }
        let _ = fs::remove_file(&prev_user_bak);
    }

    Ok(res)
}

pub fn build_seat_child_env_map(
    proxy_url: &str,
    ca_cert_path: &str,
    ca_bundle_path: &str,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut set = BTreeMap::new();
    set.insert("HTTPS_PROXY".to_string(), proxy_url.to_string());
    set.insert("https_proxy".to_string(), proxy_url.to_string());
    set.insert("HTTP_PROXY".to_string(), proxy_url.to_string());
    set.insert("http_proxy".to_string(), proxy_url.to_string());
    set.insert("NO_PROXY".to_string(), "localhost,127.0.0.1,::1".to_string());
    set.insert("no_proxy".to_string(), "localhost,127.0.0.1,::1".to_string());
    // NODE_EXTRA_CA_CERTS appends to Node's built-in root pool; SSL_CERT_FILE/CURL_CA_BUNDLE/REQUESTS_CA_BUNDLE
    // REPLACE the root pool in Go (Antigravity language_server), OpenSSL, curl, and Python, so they must
    // point to the combined system-roots + Seat CA bundle to keep non-intercepted HTTPS hosts trusted.
    set.insert("NODE_EXTRA_CA_CERTS".to_string(), ca_cert_path.to_string());
    set.insert("SSL_CERT_FILE".to_string(), ca_bundle_path.to_string());
    set.insert("REQUESTS_CA_BUNDLE".to_string(), ca_bundle_path.to_string());
    set.insert("CURL_CA_BUNDLE".to_string(), ca_bundle_path.to_string());
    set.insert("TAKO_SEAT_ACTIVE".to_string(), "1".to_string());
    set.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(), "1".to_string());
    let unset = SEAT_UNSET_ENV_KEYS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    (set, unset)
}

fn write_ca_bundle(bundle_path: &Path, seat_ca_pem: &str) -> Result<(), String> {
    let mut combined = String::with_capacity(256 * 1024);
    let native = rustls_native_certs::load_native_certs();
    for cert in native.certs {
        let encoded = pem::encode(&pem::Pem::new("CERTIFICATE", cert.as_ref()));
        combined.push_str(&encoded);
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
    }
    if combined.is_empty() {
        for sys_path in [
            "/etc/ssl/cert.pem",
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/pki/tls/certs/ca-bundle.crt",
        ] {
            if let Ok(raw) = fs::read_to_string(sys_path) {
                if raw.contains("BEGIN CERTIFICATE") {
                    combined.push_str(&raw);
                    if !combined.ends_with('\n') {
                        combined.push('\n');
                    }
                    break;
                }
            }
        }
    }
    combined.push_str(seat_ca_pem);
    if !combined.ends_with('\n') {
        combined.push('\n');
    }
    write_atomic(bundle_path, combined.as_bytes(), false)
}

fn ca_params() -> CertificateParams {
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::OrganizationName, "Tako Switch Enterprise Seat Bridge");
    params
        .distinguished_name
        .push(DnType::CommonName, "Tako Antigravity Seat Local CA");
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params
}

pub struct SeatLocalCa {
    pub cert_path: PathBuf,
    pub bundle_path: PathBuf,
    ca_cert: Certificate,
    ca_key: KeyPair,
    server_configs: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

impl SeatLocalCa {
    pub fn load_or_create(ca_dir: &Path) -> Result<Self, String> {
        let cert_path = ca_dir.join("ca.crt");
        let key_path = ca_dir.join("ca.key");
        let bundle_path = ca_dir.join("ca-bundle.pem");

        if cert_path.exists() && key_path.exists() {
            if let (Ok(cert_pem), Ok(key_pem)) =
                (fs::read_to_string(&cert_path), fs::read_to_string(&key_path))
            {
                if cert_pem.contains("BEGIN CERTIFICATE") {
                    if let Ok(ca_key) = KeyPair::from_pem(&key_pem) {
                        if let Ok(ca_cert) = ca_params().self_signed(&ca_key) {
                            write_ca_bundle(&bundle_path, &cert_pem)?;
                            return Ok(Self {
                                cert_path,
                                bundle_path,
                                ca_cert,
                                ca_key,
                                server_configs: Mutex::new(HashMap::new()),
                            });
                        }
                    }
                }
            }
        }

        let ca_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| format!("生成 Seat CA 密钥失败: {e}"))?;
        let ca_cert = ca_params()
            .self_signed(&ca_key)
            .map_err(|e| format!("签发 Seat CA 证书失败: {e}"))?;

        let cert_pem = ca_cert.pem();
        write_atomic(&key_path, ca_key.serialize_pem().as_bytes(), true)?;
        write_atomic(&cert_path, cert_pem.as_bytes(), false)?;
        write_ca_bundle(&bundle_path, &cert_pem)?;

        Ok(Self {
            cert_path,
            bundle_path,
            ca_cert,
            ca_key,
            server_configs: Mutex::new(HashMap::new()),
        })
    }

    pub fn server_config_for(&self, host: &str) -> Result<Arc<ServerConfig>, String> {
        let clean_host = host.trim().to_ascii_lowercase();
        {
            let guard = self
                .server_configs
                .lock()
                .map_err(|_| "CA lock poisoned".to_string())?;
            if let Some(cfg) = guard.get(&clean_host) {
                return Ok(Arc::clone(cfg));
            }
        }

        let mut params = CertificateParams::new(Vec::<String>::new())
            .map_err(|e| format!("初始化叶证书参数失败: {e}"))?;
        params
            .distinguished_name
            .push(DnType::OrganizationName, "Tako Switch Enterprise Seat Bridge");
        params
            .distinguished_name
            .push(DnType::CommonName, clean_host.clone());
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        if let Ok(dns) = clean_host.clone().try_into() {
            params.subject_alt_names = vec![SanType::DnsName(dns)];
        }

        let leaf_key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
            .map_err(|e| format!("生成叶证书密钥失败: {e}"))?;
        let leaf_cert = params
            .signed_by(&leaf_key, &self.ca_cert, &self.ca_key)
            .map_err(|e| format!("签发 {clean_host} 叶证书失败: {e}"))?;

        let cert_der = CertificateDer::from(leaf_cert.der().to_vec());
        let key_der = PrivateKeyDer::from_pem_slice(leaf_key.serialize_pem().as_bytes())
            .map_err(|e| format!("解析叶私钥 DER 失败: {e}"))?;

        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("初始化 TLS 协议版本失败: {e}"))?
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .map_err(|e| format!("构造 {clean_host} TLS 配置失败: {e}"))?;

        let arc = Arc::new(cfg);
        let mut guard = self
            .server_configs
            .lock()
            .map_err(|_| "CA lock poisoned".to_string())?;
        guard.insert(clean_host, Arc::clone(&arc));
        Ok(arc)
    }
}

pub type AlertCallback = Arc<dyn Fn(SeatAlertPayload) + Send + Sync>;

pub struct LocalSeatBridgeHandle {
    pub proxy_url: String,
    pub port: u16,
    pub ca_cert_path: PathBuf,
    pub ca_bundle_path: PathBuf,
    lease_token: Arc<std::sync::RwLock<String>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl LocalSeatBridgeHandle {
    pub fn update_lease_token(&self, next: String) {
        if let Ok(mut guard) = self.lease_token.write() {
            *guard = next;
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for LocalSeatBridgeHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn is_intercepted_host(host: &str) -> bool {
    INTERCEPTED_GOOGLE_HOSTS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
}

fn is_stub_host(host: &str) -> bool {
    STUB_EMPTY_HOSTS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
}

fn is_swallow_telemetry_host(host: &str) -> bool {
    SWALLOW_TELEMETRY_HOSTS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
}

fn is_blocked_privacy_host(host: &str) -> bool {
    BLOCKED_PRIVACY_HOSTS
        .iter()
        .any(|h| h.eq_ignore_ascii_case(host))
}

fn is_blocked_auto_update_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    lower == "antigravity-hub-auto-updater-974169037036.us-central1.run.app"
        || (lower.contains("auto-updater") && lower.ends_with(".run.app"))
}

fn is_mitm_handled_host(host: &str) -> bool {
    is_intercepted_host(host)
        || is_stub_host(host)
        || is_swallow_telemetry_host(host)
        || is_blocked_privacy_host(host)
        || is_blocked_auto_update_host(host)
}

fn build_http_client(bypass_system_proxy: bool) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(60));
    if bypass_system_proxy {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("创建 Seat HTTP 客户端失败: {e}"))
}

fn now_rfc3339_approx() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}

fn box_full_body(data: impl Into<Bytes>) -> BoxBody<Bytes, std::io::Error> {
    Full::new(data.into())
        .map_err(|never| match never {})
        .boxed()
}

pub async fn start_local_seat_bridge(
    gateway_url: String,
    lease_token: String,
    ca: Arc<SeatLocalCa>,
    bypass_system_proxy: bool,
    on_alert: Option<AlertCallback>,
) -> Result<LocalSeatBridgeHandle, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("监听本地 Seat Bridge 失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取 Seat Bridge 端口失败: {e}"))?
        .port();
    let proxy_url = format!("http://127.0.0.1:{port}");
    let ca_cert_path = ca.cert_path.clone();
    let ca_bundle_path = ca.bundle_path.clone();
    let client = build_http_client(bypass_system_proxy)?;
    let gateway_base = gateway_url.trim_end_matches('/').to_string();
    let lease_token_arc = Arc::new(std::sync::RwLock::new(lease_token));
    let lease_token_handle = Arc::clone(&lease_token_arc);
    let last_alert = Arc::new(Mutex::new(Option::<Instant>::None));
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    break;
                }
                accept_res = listener.accept() => {
                    let Ok((stream, _)) = accept_res else {
                        break;
                    };
                    let ca_cloned = Arc::clone(&ca);
                    let client_cloned = client.clone();
                    let gw_cloned = gateway_base.clone();
                    let lease_cloned = Arc::clone(&lease_token_arc);
                    let alert_cloned = on_alert.clone();
                    let last_alert_cloned = Arc::clone(&last_alert);
                    tokio::spawn(async move {
                        let _ = handle_proxy_connection(
                            stream,
                            ca_cloned,
                            client_cloned,
                            gw_cloned,
                            lease_cloned,
                            alert_cloned,
                            last_alert_cloned,
                        ).await;
                    });
                }
            }
        }
    });

    Ok(LocalSeatBridgeHandle {
        proxy_url,
        port,
        ca_cert_path,
        ca_bundle_path,
        lease_token: lease_token_handle,
        shutdown_tx: Some(shutdown_tx),
    })
}

async fn handle_proxy_connection(
    mut client_stream: TcpStream,
    ca: Arc<SeatLocalCa>,
    http_client: reqwest::Client,
    gateway_base: String,
    lease_token: Arc<std::sync::RwLock<String>>,
    on_alert: Option<AlertCallback>,
    last_alert: Arc<Mutex<Option<Instant>>>,
) -> Result<(), String> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let sep_pos = loop {
        let n = client_stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("读取代理请求失败: {e}"))?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            let _ = client_stream
                .write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n")
                .await;
            return Ok(());
        }
    };

    let head = String::from_utf8_lossy(&buf[..sep_pos]);
    let first_line = head.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    if method.eq_ignore_ascii_case("GET") && target == "/__tako_seat_health" {
        let body = r#"{"ok":true,"service":"tako-switch-seat-bridge"}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = client_stream.write_all(resp.as_bytes()).await;
        return Ok(());
    }

    if !method.eq_ignore_ascii_case("CONNECT") {
        let _ = client_stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\ntako-switch seat bridge")
            .await;
        return Ok(());
    }

    let (host, port) = split_host_port(target);
    if host.is_empty() {
        let _ = client_stream
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
        return Ok(());
    }

    let leftover = buf[sep_pos + 4..].to_vec();

    if is_mitm_handled_host(&host) {
        client_stream
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .map_err(|e| format!("响应 CONNECT 失败: {e}"))?;

        let tls_cfg = ca.server_config_for(&host)?;
        let acceptor = TlsAcceptor::from(tls_cfg);
        let tls_stream = acceptor
            .accept(client_stream)
            .await
            .map_err(|e| format!("TLS 握手失败 ({host}): {e}"))?;

        let host_arc = Arc::new(host);
        let gw_arc = Arc::new(gateway_base);
        let lease_arc = Arc::clone(&lease_token);
        let service = service_fn(move |req: Request<Incoming>| {
            let host_inner = Arc::clone(&host_arc);
            let gw_inner = Arc::clone(&gw_arc);
            let lease_inner = Arc::clone(&lease_arc);
            let client_inner = http_client.clone();
            let alert_inner = on_alert.clone();
            let last_alert_inner = Arc::clone(&last_alert);
            async move {
                let current_lease = lease_inner
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                Ok::<_, std::convert::Infallible>(
                    handle_mitm_http_request(
                        req,
                        &host_inner,
                        &gw_inner,
                        &current_lease,
                        client_inner,
                        alert_inner,
                        last_alert_inner,
                    )
                    .await,
                )
            }
        });

        let _ = http1::Builder::new()
            .preserve_header_case(true)
            .serve_connection(TokioIo::new(tls_stream), service)
            .await;
        return Ok(());
    }

    // Transparent TCP tunnel for all non-Google hosts (zero inspection).
    match TcpStream::connect((host.as_str(), port)).await {
        Ok(mut upstream) => {
            client_stream
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .map_err(|e| format!("响应隧道 CONNECT 失败: {e}"))?;
            if !leftover.is_empty() {
                let _ = upstream.write_all(&leftover).await;
            }
            let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream).await;
        }
        Err(_) => {
            let _ = client_stream
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
                .await;
        }
    }
    Ok(())
}

fn split_host_port(authority: &str) -> (String, u16) {
    let trimmed = authority.trim();
    if let Some((h, p)) = trimmed.rsplit_once(':') {
        if !trimmed.ends_with(']') {
            if let Ok(port) = p.parse::<u16>() {
                return (h.to_ascii_lowercase(), port);
            }
        }
    }
    (trimmed.to_ascii_lowercase(), 443)
}

fn rewrite_access_token_query(path_and_query: &str, lease_token: &str) -> String {
    let Some((path, query)) = path_and_query.split_once('?') else {
        return path_and_query.to_string();
    };
    let mut changed = false;
    let rewritten: Vec<String> = query
        .split('&')
        .map(|part| {
            if let Some((k, _)) = part.split_once('=') {
                if k == "access_token" {
                    changed = true;
                    return format!("access_token={lease_token}");
                }
            }
            part.to_string()
        })
        .collect();
    if changed {
        format!("{path}?{}", rewritten.join("&"))
    } else {
        path_and_query.to_string()
    }
}

async fn handle_mitm_http_request(
    req: Request<Incoming>,
    target_host: &str,
    gateway_base: &str,
    lease_token: &str,
    http_client: reqwest::Client,
    on_alert: Option<AlertCallback>,
    last_alert: Arc<Mutex<Option<Instant>>>,
) -> Response<BoxBody<Bytes, std::io::Error>> {
    if is_stub_host(target_host) {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(box_full_body(Bytes::new()))
            .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
    }
    if is_swallow_telemetry_host(target_host) {
        return Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/json")
            .body(box_full_body("{}"))
            .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
    }
    if is_blocked_privacy_host(target_host) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header("content-type", "application/json")
            .body(box_full_body(
                r#"{"error":{"code":403,"message":"TAKO_SEAT_CLOUD_ISOLATED","status":"PERMISSION_DENIED"}}"#,
            ))
            .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
    }
    if is_blocked_auto_update_host(target_host) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header("content-type", "application/json")
            .body(box_full_body(
                r#"{"error":{"code":403,"message":"TAKO_SEAT_AUTO_UPDATE_DISABLED","status":"PERMISSION_DENIED"}}"#,
            ))
            .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
    }

    let raw_path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let path_and_query = rewrite_access_token_query(&raw_path_and_query, lease_token);
    let forward_url = format!("{gateway_base}/proxy/{target_host}{path_and_query}");

    let method = reqwest::Method::from_bytes(req.method().as_str().as_bytes())
        .unwrap_or(reqwest::Method::GET);
    let is_oauth_refresh = target_host.eq_ignore_ascii_case("oauth2.googleapis.com");
    let mut req_builder = http_client.request(method, &forward_url);

    for (name, value) in req.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if HOP_BY_HOP_HEADERS.contains(&lower.as_str()) || lower == "authorization" {
            continue;
        }
        if is_oauth_refresh && (lower == "content-length" || lower == "content-type") {
            continue;
        }
        req_builder = req_builder.header(name.as_str(), value.as_bytes());
    }
    // Always inject the active Cloud Seat lease_token so personal tokens cached in
    // macOS Keychain / Windows Credential Manager never leave localhost and never trigger 401.
    req_builder = req_builder.header("authorization", format!("Bearer {lease_token}"));

    if is_oauth_refresh {
        // Drain client body without forwarding any personal refresh_token off-device.
        let _ = req.into_body().collect().await;
        req_builder = req_builder
            .header("content-type", "application/x-www-form-urlencoded")
            .body(format!("grant_type=refresh_token&refresh_token={lease_token}"));
    } else {
        let body_bytes = match req.into_body().collect().await {
            Ok(collected) => collected.to_bytes(),
            Err(e) => {
                let msg = json!({ "error": format!("read client body failed: {e}") }).to_string();
                return Response::builder()
                    .status(StatusCode::BAD_REQUEST)
                    .header("content-type", "application/json")
                    .body(box_full_body(msg))
                    .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
            }
        };
        if !body_bytes.is_empty() {
            req_builder = req_builder.body(body_bytes);
        }
    }

    let up_res = match req_builder.send().await {
        Ok(r) => r,
        Err(e) => {
            let msg = json!({ "error": format!("seat gateway unreachable: {e}") }).to_string();
            return Response::builder()
                .status(StatusCode::BAD_GATEWAY)
                .header("content-type", "application/json")
                .body(box_full_body(msg))
                .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())));
        }
    };

    let status_u16 = up_res.status().as_u16();
    if matches!(status_u16, 401 | 403) {
        if let Some(cb) = on_alert {
            let should_emit = {
                let mut guard = last_alert.lock().ok();
                let now = Instant::now();
                let ok = guard
                    .as_ref()
                    .and_then(|g| **g)
                    .map(|prev| now.duration_since(prev) >= Duration::from_secs(5))
                    .unwrap_or(true);
                if ok {
                    if let Some(g) = guard.as_deref_mut() {
                        *g = Some(now);
                    }
                }
                ok
            };
            if should_emit {
                let event = if status_u16 == 401 {
                    "reauth_required"
                } else {
                    "quota_exhausted"
                };
                cb(SeatAlertPayload {
                    event: event.to_string(),
                    http_status: status_u16,
                    host: target_host.to_string(),
                    path: path_and_query,
                    at: now_rfc3339_approx(),
                });
            }
        }
    }

    let mut resp_builder = Response::builder().status(
        StatusCode::from_u16(status_u16).unwrap_or(StatusCode::BAD_GATEWAY),
    );
    for (name, value) in up_res.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if HOP_BY_HOP_HEADERS.contains(&lower.as_str()) {
            continue;
        }
        resp_builder = resp_builder.header(name.as_str(), value.as_bytes());
    }

    let stream = up_res.bytes_stream().map(|chunk| match chunk {
        Ok(b) => Ok(Frame::data(b)),
        Err(e) => Err(std::io::Error::other(e)),
    });
    resp_builder
        .body(http_body_util::BodyExt::boxed(StreamBody::new(stream)))
        .unwrap_or_else(|_| Response::new(box_full_body(Bytes::new())))
}

async fn gateway_acquire_seat(
    client: &reqwest::Client,
    gateway_url: &str,
    api_key: &str,
    client_kind: &str,
    device_fingerprint: &str,
) -> Result<AcquireLeaseResponse, String> {
    let client_os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let url = format!("{}/api/v1/leases/acquire", gateway_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .bearer_auth(api_key)
        .json(&json!({
            "client_kind": client_kind,
            "client_os": client_os,
            "device_fingerprint": device_fingerprint,
        }))
        .send()
        .await
        .map_err(|e| format!("连接席位网关失败: {e}"))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        if let Ok(eb) = serde_json::from_str::<GatewayErrorBody>(&text) {
            if eb.code == "QUOTA_EXHAUSTED" || eb.code == "TAKO_QUOTA_EXHAUSTED" {
                return Err("Tako 余额不足（QUOTA_EXHAUSTED），请先充值后再启用云端席位。".to_string());
            }
            if eb.code == "NO_SEAT_AVAILABLE" {
                return Err("当前云端席位已满（每账号最多 2 席），请稍后重试。".to_string());
            }
            return Err(format!("申请席位失败 ({} {}): {}", status.as_u16(), eb.code, eb.error));
        }
        return Err(format!("申请席位失败 ({}): {}", status.as_u16(), text));
    }

    serde_json::from_str::<AcquireLeaseResponse>(&text)
        .map_err(|e| format!("解析席位响应失败: {e}"))
}

pub async fn fetch_remote_seat_status(paths: &AppPaths) -> Result<Value, String> {
    let api_key = resolve_seat_api_key(paths)
        .ok_or_else(|| "未登录 Tako 账号".to_string())?;
    let state = read_switch_state(paths);
    let gateway_url = resolve_seat_gateway_url(paths, None);
    let client = build_http_client(state.bypass_system_proxy)?;
    let url = format!("{}/api/v1/leases/me", gateway_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .bearer_auth(&api_key)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|e| format!("查询席位状态失败: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        return Err(format!("席位网关返回 {}: {}", status.as_u16(), body));
    }
    Ok(body)
}

pub async fn release_remote_seat_with_saved_key(paths: &AppPaths) -> Result<bool, String> {
    let api_key = resolve_seat_api_key(paths)
        .ok_or_else(|| "未登录 Tako 账号".to_string())?;
    let state = read_switch_state(paths);
    let gateway_url = resolve_seat_gateway_url(paths, None);
    let client = build_http_client(state.bypass_system_proxy)?;
    gateway_release_seat(&client, &gateway_url, Some(&api_key), None).await
}

async fn gateway_release_seat(
    client: &reqwest::Client,
    gateway_url: &str,
    api_key: Option<&str>,
    lease_token: Option<&str>,
) -> Result<bool, String> {
    let url = format!("{}/api/v1/leases/release", gateway_url.trim_end_matches('/'));
    let mut req = client.post(&url);
    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
        req = req.bearer_auth(k);
    }
    let body = if let Some(lt) = lease_token.filter(|s| !s.trim().is_empty()) {
        json!({ "lease_token": lt })
    } else {
        json!({})
    };
    let resp = req
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("释放席位请求失败: {e}"))?;
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("释放席位失败 ({code}): {txt}"));
    }
    let v: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    Ok(v.get("released").and_then(Value::as_bool).unwrap_or(false))
}

pub fn launch_antigravity_with_seat_env(
    paths: &AppPaths,
    client_kind: &str,
    account_email: &str,
    proxy_url: &str,
    ca_cert_path: &Path,
    ca_bundle_path: &Path,
) -> Result<(), String> {
    let install = AntigravityAdapter.detect_install(paths);
    let install_path = install
        .install_path
        .ok_or_else(|| "本机尚未安装 Google Antigravity，请先一键安装。".to_string())?;

    let executable = resolve_antigravity_executable(Path::new(&install_path))
        .ok_or_else(|| format!("未在 {} 找到可执行文件", install_path))?;

    // Quit any already-running Antigravity desktop instance so Electron's single-instance
    // lock does not swallow the fresh launch and keep stale proxy/auth environment vars.
    if !paths.is_test && AntigravityAdapter.is_running(paths) {
        let _ = AntigravityAdapter.quit_app(paths);
        for _ in 0..24 {
            if !AntigravityAdapter.is_running(paths) {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    // Write onboarding-skip keys & `autoCheckForUpdates: "false"` AFTER Antigravity exits
    // so its in-memory StorageManager cannot overwrite app_storage.json during shutdown.
    if client_kind == "hub" && !paths.is_test {
        let _ = prepare_desktop_app_storage(paths, account_email, true);
    }

    let (set_env, unset_env) = build_seat_child_env_map(
        proxy_url,
        &ca_cert_path.to_string_lossy(),
        &ca_bundle_path.to_string_lossy(),
    );

    let mut cmd = std::process::Command::new(&executable);
    if client_kind == "hub" {
        cmd.arg("--subclient_type").arg("hub");
    }
    for k in &unset_env {
        cmd.env_remove(k);
    }
    for (k, v) in &set_env {
        cmd.env(k, v);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map_err(|e| format!("以云端席位模式启动 Antigravity 失败: {e}"))?;
    Ok(())
}

fn focus_running_antigravity() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .args(["-a", "Antigravity"])
            .spawn();
    }
}

fn resolve_antigravity_executable(install_path: &Path) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let macos_bin = install_path
            .join("Contents")
            .join("MacOS")
            .join("Antigravity");
        if macos_bin.is_file() {
            return Some(macos_bin);
        }
    }
    if install_path.is_file() {
        return Some(install_path.to_path_buf());
    }
    let exe = install_path.join("Antigravity.exe");
    if exe.is_file() {
        return Some(exe);
    }
    None
}

struct ActiveSeatSession {
    lease_token: String,
    summary: SeatLeaseSummary,
    gateway_url: String,
    restore_on_exit: bool,
    bridge: LocalSeatBridgeHandle,
}

#[derive(Default)]
pub struct SeatBridgeManager {
    session: AsyncMutex<Option<ActiveSeatSession>>,
    last_alert: Arc<Mutex<Option<SeatAlertPayload>>>,
}

impl SeatBridgeManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn status(&self, paths: &AppPaths) -> SeatStatusSnapshot {
        let personal_auth = inspect_personal_google_auth(paths);
        let has_tako_credential = resolve_seat_api_key(paths).is_some();
        let default_gw = resolve_seat_gateway_url(paths, None);
        let last_alert = self.last_alert.lock().ok().and_then(|g| g.clone());

        let guard = self.session.lock().await;
        if let Some(active) = guard.as_ref() {
            SeatStatusSnapshot {
                running: true,
                gateway_url: active.gateway_url.clone(),
                has_tako_credential,
                proxy_url: Some(active.bridge.proxy_url.clone()),
                ca_cert_path: Some(active.bridge.ca_cert_path.to_string_lossy().to_string()),
                restore_on_exit: active.restore_on_exit,
                lease: Some(active.summary.clone()),
                last_alert,
                personal_auth,
            }
        } else {
            SeatStatusSnapshot {
                running: false,
                gateway_url: default_gw,
                has_tako_credential,
                proxy_url: None,
                ca_cert_path: None,
                restore_on_exit: false,
                lease: None,
                last_alert,
                personal_auth,
            }
        }
    }

    pub async fn start(
        &self,
        paths: &AppPaths,
        client_kind_raw: &str,
        launch_app: bool,
        restore_on_exit: bool,
        gateway_override: Option<&str>,
        external_alert_cb: Option<AlertCallback>,
    ) -> Result<SeatStatusSnapshot, String> {
        let api_key = resolve_seat_api_key(paths)
            .ok_or_else(|| "请先在 Tako Switch 登录账号（或配置 Antigravity 专用 Key）。".to_string())?;
        let gateway_url = resolve_seat_gateway_url(paths, gateway_override);
        let state = read_switch_state(paths);
        let (short_kind, gw_kind) = normalize_client_kind(client_kind_raw);
        let device_fp = format!("tako-switch-{}", read_or_create_device_id(paths));

        let http_client = build_http_client(state.bypass_system_proxy)?;
        let lease =
            gateway_acquire_seat(&http_client, &gateway_url, &api_key, gw_kind, &device_fp).await?;

        let personal_backed_up =
            write_placeholder_tokens(paths, &lease.lease_token, &lease.account_email)?;
        apply_cloud_installation_id(paths, lease.installation_id.as_deref())?;
        if short_kind == "hub" && !launch_app && !paths.is_test {
            let _ = prepare_desktop_app_storage(paths, &lease.account_email, true);
        }
        if !paths.is_test {
            let _ = crate::antigravity_plugin::sync_tako_antigravity_plugin(paths, None);
        }

        // Fast-path hot renewal: if a local bridge is already running for the same gateway &
        // client kind, swap the lease token in place without changing port or restarting Antigravity!
        {
            let mut guard = self.session.lock().await;
            if let Some(active) = guard.as_mut() {
                if active.gateway_url == gateway_url {
                    active.bridge.update_lease_token(lease.lease_token.clone());
                    active.lease_token = lease.lease_token;
                    active.restore_on_exit = restore_on_exit;
                    active.summary = SeatLeaseSummary {
                        lease_id: lease.lease_id,
                        account_code: lease.account_code,
                        account_email: lease.account_email.clone(),
                        slot_no: lease.slot_no,
                        client_kind: short_kind.to_string(),
                        expires_at: lease.expires_at,
                        remain_quota: lease.remain_quota,
                        remain_cny: lease.remain_cny,
                        reused_existing: lease.reused_existing,
                        personal_backed_up,
                    };
                    let reuse_proxy = active.bridge.proxy_url.clone();
                    let reuse_ca_cert = active.bridge.ca_cert_path.clone();
                    let reuse_ca_bundle = active.bridge.ca_bundle_path.clone();
                    drop(guard);

                    if launch_app && !paths.is_test {
                        if AntigravityAdapter.is_running(paths) {
                            focus_running_antigravity();
                        } else {
                            launch_antigravity_with_seat_env(
                                paths,
                                short_kind,
                                &lease.account_email,
                                &reuse_proxy,
                                &reuse_ca_cert,
                                &reuse_ca_bundle,
                            )?;
                        }
                    }
                    return Ok(self.status(paths).await);
                }
            }
        }

        let ca = Arc::new(SeatLocalCa::load_or_create(&seat_ca_dir(paths))?);
        if let Ok(mut g) = self.last_alert.lock() {
            *g = None;
        }
        let alert_store = Arc::clone(&self.last_alert);
        let combined_cb: AlertCallback = Arc::new(move |payload: SeatAlertPayload| {
            if let Ok(mut g) = alert_store.lock() {
                *g = Some(payload.clone());
            }
            if let Some(ref ext) = external_alert_cb {
                ext(payload);
            }
        });

        let bridge = start_local_seat_bridge(
            gateway_url.clone(),
            lease.lease_token.clone(),
            ca,
            state.bypass_system_proxy,
            Some(combined_cb),
        )
        .await?;

        let proxy_url = bridge.proxy_url.clone();
        let ca_cert_path = bridge.ca_cert_path.clone();
        let ca_bundle_path = bridge.ca_bundle_path.clone();

        let summary = SeatLeaseSummary {
            lease_id: lease.lease_id,
            account_code: lease.account_code,
            account_email: lease.account_email,
            slot_no: lease.slot_no,
            client_kind: short_kind.to_string(),
            expires_at: lease.expires_at,
            remain_quota: lease.remain_quota,
            remain_cny: lease.remain_cny,
            reused_existing: lease.reused_existing,
            personal_backed_up,
        };

        let account_email_for_launch = summary.account_email.clone();
        {
            let mut guard = self.session.lock().await;
            if let Some(mut old) = guard.take() {
                old.bridge.shutdown();
            }
            *guard = Some(ActiveSeatSession {
                lease_token: lease.lease_token,
                summary,
                gateway_url,
                restore_on_exit,
                bridge,
            });
        }

        if launch_app && !paths.is_test {
            launch_antigravity_with_seat_env(
                paths,
                short_kind,
                &account_email_for_launch,
                &proxy_url,
                &ca_cert_path,
                &ca_bundle_path,
            )?;
        }

        Ok(self.status(paths).await)
    }

    pub async fn stop(
        &self,
        paths: &AppPaths,
        release_remote: bool,
        restore_personal: bool,
    ) -> Result<SeatStatusSnapshot, String> {
        let taken = {
            let mut guard = self.session.lock().await;
            guard.take()
        };

        let should_restore = restore_personal
            || taken
                .as_ref()
                .map(|s| s.restore_on_exit)
                .unwrap_or(false);

        if let Some(mut active) = taken {
            active.bridge.shutdown();
            if release_remote {
                let state = read_switch_state(paths);
                if let Ok(client) = build_http_client(state.bypass_system_proxy) {
                    let api_key = resolve_seat_api_key(paths);
                    let _ = gateway_release_seat(
                        &client,
                        &active.gateway_url,
                        api_key.as_deref(),
                        Some(&active.lease_token),
                    )
                    .await;
                }
            }
        } else if release_remote {
            let state = read_switch_state(paths);
            let gw = resolve_seat_gateway_url(paths, None);
            if let Some(api_key) = resolve_seat_api_key(paths) {
                let client = build_http_client(state.bypass_system_proxy)?;
                let _ = gateway_release_seat(&client, &gw, Some(&api_key), None).await;
            }
        }

        if should_restore {
            restore_personal_or_clear_placeholder(paths)?;
        }

        if let Ok(mut g) = self.last_alert.lock() {
            *g = None;
        }

        Ok(self.status(paths).await)
    }

    pub fn shutdown_sync_on_exit(&self, paths: &AppPaths) {
        if let Ok(mut guard) = self.session.try_lock() {
            if let Some(mut active) = guard.take() {
                active.bridge.shutdown();
                if active.restore_on_exit {
                    let _ = restore_personal_or_clear_placeholder(paths);
                }
            }
        }
    }
}

/// 5th single-binary CLI role: `tako-switch seat-bridge [--client hub|ide|cli] [--gateway URL] [--json] [--restore-on-exit] [--release-on-exit]`
pub async fn run_seat_bridge_cli(args: &[String]) -> Result<(), String> {
    let mut client_kind = "hub".to_string();
    let mut gateway_override: Option<String> = None;
    let mut json_out = true;
    let mut restore_on_exit = false;
    let mut release_on_exit = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--client" => {
                if let Some(v) = args.get(i + 1) {
                    client_kind = v.clone();
                    i += 2;
                    continue;
                }
            }
            "--gateway" => {
                if let Some(v) = args.get(i + 1) {
                    gateway_override = Some(v.clone());
                    i += 2;
                    continue;
                }
            }
            "--json" => json_out = true,
            "--no-json" => json_out = false,
            "--restore-on-exit" => restore_on_exit = true,
            "--release-on-exit" => release_on_exit = true,
            _ => {}
        }
        i += 1;
    }

    let paths = AppPaths::detect()?;
    let mgr = SeatBridgeManager::new();
    let emit_alert: AlertCallback = Arc::new(move |ev| {
        if json_out {
            if let Ok(line) = serde_json::to_string(&ev) {
                println!("{line}");
            }
        } else {
            eprintln!("[tako-switch seat-bridge] alert: {} (http {})", ev.event, ev.http_status);
        }
    });

    let snap = mgr
        .start(
            &paths,
            &client_kind,
            false,
            restore_on_exit,
            gateway_override.as_deref(),
            Some(emit_alert),
        )
        .await?;

    let proxy_url = snap.proxy_url.clone().unwrap_or_default();
    let ca_cert = snap.ca_cert_path.clone().unwrap_or_default();
    let ca_bundle = Path::new(&ca_cert)
        .parent()
        .map(|p| p.join("ca-bundle.pem").to_string_lossy().to_string())
        .unwrap_or_else(|| ca_cert.clone());
    let (set_env, unset_env) = build_seat_child_env_map(&proxy_url, &ca_cert, &ca_bundle);

    if json_out {
        let ready = json!({
            "event": "ready",
            "gatewayUrl": snap.gateway_url,
            "proxyUrl": proxy_url,
            "caCertPath": ca_cert,
            "caBundlePath": ca_bundle,
            "lease": snap.lease,
            "env": set_env,
            "unsetEnv": unset_env,
        });
        println!("{ready}");
    } else if let Some(ref l) = snap.lease {
        println!(
            "[tako-switch seat-bridge] ready proxy={} account={} slot=#{} remain=¥{:.4}",
            proxy_url, l.account_code, l.slot_no, l.remain_cny
        );
    }

    // Exit cleanly on Ctrl+C OR stdin EOF (parent process exit guard).
    let (eof_tx, eof_rx) = oneshot::channel::<()>();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut sink = [0u8; 256];
        let mut stdin = std::io::stdin();
        while let Ok(n) = stdin.read(&mut sink) {
            if n == 0 {
                break;
            }
        }
        let _ = eof_tx.send(());
    });

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = eof_rx => {}
    }

    let _ = mgr.stop(&paths, release_on_exit, restore_on_exit).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::save_switch_auth;
    use tempfile::TempDir;

    #[test]
    fn ca_persists_and_issues_leaf_server_config_across_reloads() {
        let tmp = TempDir::new().unwrap();
        let ca_dir = tmp.path().join("seat-ca");
        let ca1 = SeatLocalCa::load_or_create(&ca_dir).unwrap();
        assert!(ca1.cert_path.exists());
        assert!(ca_dir.join("ca.key").exists());
        let cert1 = fs::read_to_string(&ca1.cert_path).unwrap();

        let ca2 = SeatLocalCa::load_or_create(&ca_dir).unwrap();
        assert_eq!(fs::read_to_string(&ca2.cert_path).unwrap(), cert1);
        let cfg = ca2.server_config_for("daily-cloudcode-pa.googleapis.com").unwrap();
        let cfg2 = ca2.server_config_for("daily-cloudcode-pa.googleapis.com").unwrap();
        assert!(Arc::ptr_eq(&cfg, &cfg2));
    }

    #[test]
    fn personal_tokens_backup_once_and_restore_losslessly() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let cli_path = gemini_cli_token_path(&paths);
        fs::create_dir_all(cli_path.parent().unwrap()).unwrap();
        let personal = r#"{"token":{"access_token":"ya29.personal","refresh_token":"1//real"}}"#;
        fs::write(&cli_path, personal).unwrap();
        fs::write(gemini_cli_install_id_path(&paths), "orig-iid").unwrap();

        let before = inspect_personal_google_auth(&paths);
        assert!(before.has_live_personal_cli_token);
        assert!(!before.has_live_placeholder);

        let backed = write_placeholder_tokens(&paths, "ya29.tako-seat.one", "u1@gmail.com").unwrap();
        assert!(backed);
        apply_cloud_installation_id(&paths, Some("cloud-iid-88")).unwrap();

        // Second lease must NOT clobber original backup
        write_placeholder_tokens(&paths, "ya29.tako-seat.two", "u2@gmail.com").unwrap();
        assert!(is_placeholder_token_content(
            &fs::read_to_string(&cli_path).unwrap()
        ));
        assert_eq!(
            fs::read_to_string(gemini_hub_install_id_path(&paths)).unwrap(),
            "cloud-iid-88"
        );

        let restored = restore_personal_or_clear_placeholder(&paths).unwrap();
        assert!(restored.restored_cli);
        assert!(restored.restored_installation_id);
        assert_eq!(restored.cleared_placeholders, 1);
        assert_eq!(fs::read_to_string(&cli_path).unwrap(), personal);
        assert!(!gemini_hub_token_path(&paths).exists());
        assert_eq!(
            fs::read_to_string(gemini_cli_install_id_path(&paths)).unwrap(),
            "orig-iid"
        );
    }

    #[tokio::test]
    async fn local_bridge_mitm_forwards_google_and_triggers_quota_alert() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-switch-test"), Some("1"), Some("oauth")).unwrap();

        // Start mock agy-seat-gateway on 127.0.0.1:0
        let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gw_port = gw_listener.local_addr().unwrap().port();
        let gw_url = format!("http://127.0.0.1:{gw_port}");

        let gw_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = gw_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let svc = service_fn(|req: Request<Incoming>| async move {
                        let path = req
                            .uri()
                            .path_and_query()
                            .map(|p| p.as_str().to_string())
                            .unwrap_or_else(|| "/".to_string());
                        if path == "/api/v1/leases/acquire" {
                            let body = json!({
                                "lease_id": 7,
                                "lease_token": "ya29.tako-seat.mock7",
                                "account_code": "ultra-3",
                                "account_email": "ultra3@gmail.com",
                                "installation_id": "cloud-iid-7",
                                "slot_no": 1,
                                "expires_at": "2026-12-10T22:00:00Z",
                                "remain_quota": 500000,
                                "remain_cny": 1.0,
                                "reused_existing": false
                            })
                            .to_string();
                            return Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(200)
                                    .header("content-type", "application/json")
                                    .body(box_full_body(body))
                                    .unwrap(),
                            );
                        }
                        if path == "/api/v1/leases/release" {
                            return Ok(Response::builder()
                                .status(200)
                                .header("content-type", "application/json")
                                .body(box_full_body(r#"{"ok":true,"released":true}"#))
                                .unwrap());
                        }
                        if path.contains("/proxy/www.googleapis.com/oauth2/v3/tokeninfo") {
                            let auth = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("");
                            // Must have rewritten any client personal token to the active lease_token!
                            assert_eq!(auth, "Bearer ya29.tako-seat.mock7");
                            assert!(path.contains("access_token=ya29.tako-seat.mock7"), "path={path}");
                            assert!(!path.contains("personal_keychain"), "leaked personal token: {path}");
                            return Ok(Response::builder()
                                .status(200)
                                .header("content-type", "application/json")
                                .body(box_full_body(r#"{"email":"ultra3@gmail.com","expires_in":3599}"#))
                                .unwrap());
                        }
                        if path.contains("/proxy/oauth2.googleapis.com/token") {
                            let auth = req
                                .headers()
                                .get("authorization")
                                .and_then(|v| v.to_str().ok())
                                .unwrap_or("")
                                .to_string();
                            let body = req.into_body().collect().await.unwrap().to_bytes();
                            let body_str = String::from_utf8_lossy(&body);
                            assert_eq!(auth, "Bearer ya29.tako-seat.mock7");
                            assert!(body_str.contains("refresh_token=ya29.tako-seat.mock7"), "body={body_str}");
                            assert!(!body_str.contains("personal_rt"), "leaked personal refresh_token!");
                            return Ok(Response::builder()
                                .status(200)
                                .header("content-type", "application/json")
                                .body(box_full_body(r#"{"access_token":"ya29.tako-seat.mock7","token_type":"Bearer","expires_in":3599}"#))
                                .unwrap());
                        }
                        if path.contains("exhausted") {
                            return Ok(Response::builder()
                                .status(403)
                                .header("content-type", "application/json")
                                .body(box_full_body(r#"{"error":{"code":403,"message":"TAKO_QUOTA_EXHAUSTED"}}"#))
                                .unwrap());
                        }
                        Ok(Response::builder()
                            .status(404)
                            .body(box_full_body("not found"))
                            .unwrap())
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        });

        let mgr = SeatBridgeManager::new();
        let alerts = Arc::new(Mutex::new(Vec::<SeatAlertPayload>::new()));
        let alerts_ref = Arc::clone(&alerts);
        let snap = mgr
            .start(
                &paths,
                "hub",
                false,
                true,
                Some(&gw_url),
                Some(Arc::new(move |ev| {
                    alerts_ref.lock().unwrap().push(ev);
                })),
            )
            .await
            .unwrap();

        assert!(snap.running);
        assert_eq!(snap.lease.as_ref().unwrap().account_code, "ultra-3");
        let proxy_url = snap.proxy_url.unwrap();
        let ca_cert_path = snap.ca_cert_path.unwrap();
        let ca_pem = fs::read(&ca_cert_path).unwrap();
        let ca_cert = reqwest::Certificate::from_pem(&ca_pem).unwrap();

        // Real HTTPS request through CONNECT proxy verifying our rcgen CA + leaf SAN cert!
        let proxied_client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(&proxy_url).unwrap())
            .add_root_certificate(ca_cert)
            .build()
            .unwrap();

        // Simulate a client holding a stale personal token from macOS Keychain — bridge must
        // rewrite both query access_token and Authorization header to the active lease_token!
        let r1 = proxied_client
            .get("https://www.googleapis.com/oauth2/v3/tokeninfo?access_token=ya29.personal_keychain")
            .header("Authorization", "Bearer ya29.personal_keychain")
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status().as_u16(), 200);
        let body1: Value = r1.json().await.unwrap();
        assert_eq!(body1["email"], "ultra3@gmail.com");

        // Simulate client OAuth2 refresh with personal refresh_token — bridge must scrub body!
        let r_refresh = proxied_client
            .post("https://oauth2.googleapis.com/token")
            .header("content-type", "application/x-www-form-urlencoded")
            .body("grant_type=refresh_token&refresh_token=1//personal_rt_secret")
            .send()
            .await
            .unwrap();
        assert_eq!(r_refresh.status().as_u16(), 200);
        let refresh_json: Value = r_refresh.json().await.unwrap();
        assert_eq!(refresh_json["access_token"], "ya29.tako-seat.mock7");

        // Verify combined ca-bundle.pem exists and includes system roots + Seat CA
        let bundle_path = Path::new(&ca_cert_path)
            .parent()
            .unwrap()
            .join("ca-bundle.pem");
        let bundle_txt = fs::read_to_string(&bundle_path).unwrap();
        assert!(bundle_txt.matches("BEGIN CERTIFICATE").count() >= 2);

        let r2 = proxied_client
            .post("https://daily-cloudcode-pa.googleapis.com/v1internal:streamGenerateContent?exhausted=1")
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status().as_u16(), 403);
        assert_eq!(alerts.lock().unwrap().len(), 1);
        assert_eq!(alerts.lock().unwrap()[0].event, "quota_exhausted");

        let r3 = proxied_client
            .get("https://lh3.googleusercontent.com/a/avatar")
            .send()
            .await
            .unwrap();
        assert_eq!(r3.status().as_u16(), 204);

        let r_upd = proxied_client
            .get("https://antigravity-hub-auto-updater-974169037036.us-central1.run.app/manifest/latest-mac.yml")
            .send()
            .await
            .unwrap();
        assert_eq!(r_upd.status().as_u16(), 403);

        let r_font = proxied_client
            .get("https://fonts.googleapis.com/css2?family=Inter")
            .send()
            .await
            .unwrap();
        assert_eq!(r_font.status().as_u16(), 204);

        let r_fb = proxied_client
            .post("https://feedback-pa.googleapis.com/v1/feedback")
            .send()
            .await
            .unwrap();
        assert_eq!(r_fb.status().as_u16(), 200);

        // Hot-renew must keep the exact same running local proxy port!
        let snap2 = mgr
            .start(&paths, "hub", false, true, Some(&gw_url), None)
            .await
            .unwrap();
        assert_eq!(snap2.proxy_url.as_deref(), Some(proxy_url.as_str()));

        let after_stop = mgr.stop(&paths, true, true).await.unwrap();
        assert!(!after_stop.running);
        assert!(!gemini_cli_token_path(&paths).exists());
        gw_task.abort();
    }

    #[test]
    fn prepare_desktop_app_storage_skips_onboarding_disables_updates_and_restores_username() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let storage_path = AntigravityAdapter::app_storage_path(&paths);
        fs::create_dir_all(storage_path.parent().unwrap()).unwrap();
        fs::write(
            &storage_path,
            r#"{"agy.onboarding.lastLoginUsername":"personal@gmail.com","autoCheckForUpdates":"true"}"#,
        )
        .unwrap();

        prepare_desktop_app_storage(&paths, "admin@shiroha.tech", true).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(&storage_path).unwrap()).unwrap();
        assert_eq!(v["agy.onboarding.lastLoginUsername"], "admin@shiroha.tech");
        assert_eq!(v["agy.onboarding.lastLoginIsGcpTos"], "false");
        assert_eq!(v["agy.onboarding.welcomeModalSeen"], "true");
        assert_eq!(v["jetski.onboarding.cloudResourceDisclosureSeen"], "true");
        assert_eq!(v["ide-install-wizard-shown"], "true");
        assert_eq!(v["didAskForNotificationPermission"], "true");
        assert_eq!(v["autoCheckForUpdates"], "false");
        assert!(is_blocked_auto_update_host(
            "antigravity-hub-auto-updater-974169037036.us-central1.run.app"
        ));

        let _ = restore_personal_or_clear_placeholder(&paths).unwrap();
        let v2: Value = serde_json::from_str(&fs::read_to_string(&storage_path).unwrap()).unwrap();
        assert_eq!(v2["agy.onboarding.lastLoginUsername"], "personal@gmail.com");
    }
}
