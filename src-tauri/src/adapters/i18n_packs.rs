use crate::adapters::antigravity_i18n::{
    sha256_hex, ANTIGRAVITY_UI_PATCH_ENGINE_REV, ANTIGRAVITY_ZH_DICT_JSON,
};
use crate::adapters::claude_i18n::{CLAUDE_UI_PATCH_ENGINE_REV, CLAUDE_ZH_DICT_RAW};
use crate::adapters::AppId;
use crate::config::{apply_proxy_policy, read_switch_state, write_atomic, AppPaths};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

// Frozen e1 content fingerprints that shipped identically in legacy App-versioned patches.
// If either built-in dict or engine revision changes in the future, `builtin_ui_patch_version`
// automatically diverges from these constants and legacy installs will be prompted to update.
const LEGACY_CLAUDE_E1_BASELINE: &str = "1.ec5921fe";
const LEGACY_ANTIGRAVITY_E1_BASELINE: &str = "1.bac77974";

static CLAUDE_BUILTIN_PATCH_VERSION: OnceLock<String> = OnceLock::new();
static ANTIGRAVITY_BUILTIN_PATCH_VERSION: OnceLock<String> = OnceLock::new();

pub const DEFAULT_I18N_MANIFEST_URL: &str =
    "https://dl.lven.asia/tako-switch/i18n/manifest.json";
pub const DEFAULT_OSS_I18N_MANIFEST_URL: &str =
    "https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/tako-switch/i18n/manifest.json";
pub const DEFAULT_FALLBACK_I18N_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/tako-dev/tako-switch/main/manifest/i18n-manifest.json";

const MAX_REMOTE_DICT_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct I18nPackManifestEntry {
    pub revision: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct I18nPackManifest {
    pub schema_version: u32,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub apps: HashMap<String, I18nPackManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalI18nPackMeta {
    pub schema: u32,
    pub revision: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app_version: Option<String>,
}

pub fn i18n_pack_dir(paths: &AppPaths, app_id: AppId) -> PathBuf {
    paths.switch_dir().join("i18n-packs").join(app_id.as_str())
}

fn parse_semver3(v: &str) -> Option<(u64, u64, u64)> {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

fn app_meets_min_version(min_app_version: Option<&str>) -> bool {
    let Some(min_ver) = min_app_version.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    match (parse_semver3(APP_VERSION), parse_semver3(min_ver)) {
        (Some(cur), Some(req)) => cur >= req,
        _ => true,
    }
}

fn normalized_sha256_prefix8(raw: &str) -> String {
    let mut hasher = Sha256::new();
    for chunk in raw.as_bytes().split(|&b| b == b'\r') {
        hasher.update(chunk);
    }
    let digest = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    )
}

/// Returns the built-in UI patch version for `app_id`, decoupled from Tako Switch's
/// `CARGO_PKG_VERSION`. It changes only when that app's patch engine revision or
/// embedded Chinese dictionary content actually changes.
pub fn builtin_ui_patch_version(app_id: AppId) -> &'static str {
    match app_id {
        AppId::Claude => CLAUDE_BUILTIN_PATCH_VERSION
            .get_or_init(|| {
                format!(
                    "{CLAUDE_UI_PATCH_ENGINE_REV}.{}",
                    normalized_sha256_prefix8(CLAUDE_ZH_DICT_RAW)
                )
            })
            .as_str(),
        AppId::Antigravity => ANTIGRAVITY_BUILTIN_PATCH_VERSION
            .get_or_init(|| {
                format!(
                    "{ANTIGRAVITY_UI_PATCH_ENGINE_REV}.{}",
                    normalized_sha256_prefix8(ANTIGRAVITY_ZH_DICT_JSON)
                )
            })
            .as_str(),
        _ => "0",
    }
}

fn split_pack_suffix(version: &str) -> (&str, Option<&str>) {
    match version.split_once("+pack.") {
        Some((base, pack)) => (base.trim(), Some(pack.trim())),
        None => (version.trim(), None),
    }
}

fn is_legacy_equivalent_base(app_id: AppId, installed_base: &str, target_base: &str) -> bool {
    let Some((major, minor, patch)) = parse_semver3(installed_base) else {
        return false;
    };
    if major != 2 || minor != 3 {
        return false;
    }
    match app_id {
        // Claude's built-in dict + patch engine has been identical from v2.3.7 through v2.3.10.
        AppId::Claude => target_base == LEGACY_CLAUDE_E1_BASELINE && (7..=10).contains(&patch),
        // Antigravity's built-in dict + patch engine has been identical from v2.3.5 through v2.3.10.
        AppId::Antigravity => {
            target_base == LEGACY_ANTIGRAVITY_E1_BASELINE && (5..=10).contains(&patch)
        }
        _ => false,
    }
}

/// Checks whether an installed UI patch marker version already matches `target`.
/// Accepts exact match, plus legacy App-versioned patches (`2.3.5..=2.3.10` for Antigravity,
/// `2.3.7..=2.3.10` for Claude) ONLY while the current built-in fingerprint still matches the
/// frozen e1 baseline and the cloud pack revision matches.
pub fn is_ui_patch_version_current(app_id: AppId, installed: Option<&str>, target: &str) -> bool {
    let Some(installed) = installed.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let target = target.trim();
    if installed == target {
        return true;
    }
    let (inst_base, inst_pack) = split_pack_suffix(installed);
    let (tgt_base, tgt_pack) = split_pack_suffix(target);
    if inst_pack != tgt_pack {
        return false;
    }
    is_legacy_equivalent_base(app_id, inst_base, tgt_base)
}

fn read_verified_local_pack(
    paths: &AppPaths,
    app_id: AppId,
) -> Option<(LocalI18nPackMeta, Vec<u8>)> {
    if !matches!(app_id, AppId::Claude | AppId::Antigravity) {
        return None;
    }
    let dir = i18n_pack_dir(paths, app_id);
    let meta_bytes = fs::read(dir.join("meta.json")).ok()?;
    let meta: LocalI18nPackMeta = serde_json::from_slice(&meta_bytes).ok()?;
    if meta.revision.trim().is_empty() || !app_meets_min_version(meta.min_app_version.as_deref()) {
        return None;
    }
    let dict_bytes = fs::read(dir.join("dict.json")).ok()?;
    if dict_bytes.len() > MAX_REMOTE_DICT_BYTES {
        return None;
    }
    if sha256_hex(&dict_bytes) != meta.sha256 {
        return None;
    }
    Some((meta, dict_bytes))
}

/// Returns the target UI patch version string for `app_id`, incorporating any verified
/// local cloud-synced i18n overlay pack revision.
pub fn effective_ui_patch_version(paths: &AppPaths, app_id: AppId) -> String {
    let base = builtin_ui_patch_version(app_id);
    if let Some((meta, _)) = read_verified_local_pack(paths, app_id) {
        format!("{base}+pack.{}", meta.revision.trim())
    } else {
        base.to_string()
    }
}

/// Loads a verified local cloud-synced dictionary overlay for `app_id`, if present.
pub fn load_i18n_overlay_dict(paths: &AppPaths, app_id: AppId) -> Option<HashMap<String, String>> {
    let (_, dict_bytes) = read_verified_local_pack(paths, app_id)?;
    parse_dict_json_bytes(&dict_bytes)
}

pub fn parse_dict_json_bytes(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let raw: HashMap<String, String> = serde_json::from_slice(bytes).ok()?;
    let mut cleaned = HashMap::with_capacity(raw.len());
    for (k, v) in raw {
        if !k.is_empty() && !v.trim().is_empty() {
            cleaned.insert(k, v);
        }
    }
    if cleaned.is_empty() {
        return None;
    }
    Some(cleaned)
}

/// Merge built-in JSON dictionary with verified cloud overlay (if any) and serialize as JSON.
pub fn merge_json_dict_with_overlay(
    builtin_raw: &str,
    overlay: Option<HashMap<String, String>>,
) -> String {
    let Some(extra) = overlay else {
        return builtin_raw.to_string();
    };
    let mut merged: BTreeMap<String, String> =
        serde_json::from_str(builtin_raw).unwrap_or_default();
    for (k, v) in extra {
        merged.insert(k, v);
    }
    serde_json::to_string(&merged).unwrap_or_else(|_| builtin_raw.to_string())
}

/// Persist a downloaded dictionary pack atomically after validating JSON and optional SHA-256.
pub fn install_i18n_pack_bytes(
    paths: &AppPaths,
    app_id: AppId,
    revision: &str,
    dict_bytes: &[u8],
    expected_sha256: Option<&str>,
    min_app_version: Option<&str>,
) -> Result<bool, String> {
    let rev = revision.trim();
    if rev.is_empty() {
        return Err("词典版本号为空".to_string());
    }
    if dict_bytes.len() > MAX_REMOTE_DICT_BYTES {
        return Err("远端词典包超过大小上限".to_string());
    }
    if !app_meets_min_version(min_app_version) {
        return Ok(false);
    }
    let actual_sha = sha256_hex(dict_bytes);
    if let Some(exp) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        if !actual_sha.eq_ignore_ascii_case(exp) {
            return Err(format!("词典包 SHA-256 校验失败: expected {exp}, got {actual_sha}"));
        }
    }
    if parse_dict_json_bytes(dict_bytes).is_none() {
        return Err("词典包不是有效的键值对 JSON 词典".to_string());
    }

    if let Some((existing_meta, _)) = read_verified_local_pack(paths, app_id) {
        if existing_meta.revision == rev && existing_meta.sha256 == actual_sha {
            return Ok(false);
        }
    }

    let dir = i18n_pack_dir(paths, app_id);
    let meta = LocalI18nPackMeta {
        schema: 1,
        revision: rev.to_string(),
        sha256: actual_sha,
        min_app_version: min_app_version
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };
    let meta_bytes =
        serde_json::to_vec_pretty(&meta).map_err(|e| format!("序列化词典元信息失败: {e}"))?;
    write_atomic(&dir.join("dict.json"), dict_bytes, false)?;
    write_atomic(&dir.join("meta.json"), &meta_bytes, false)?;
    Ok(true)
}

async fn fetch_bytes_with_fallback(client: &Client, primary: &str, fallback: Option<&str>) -> Option<Vec<u8>> {
    let mut candidates = vec![primary];
    if let Some(fb) = fallback.filter(|s| !s.trim().is_empty() && *s != primary) {
        candidates.push(fb);
    }
    for url in candidates {
        let Ok(resp) = client.get(url).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        if let Some(len) = resp.content_length() {
            if len as usize > MAX_REMOTE_DICT_BYTES {
                continue;
            }
        }
        if let Ok(bytes) = resp.bytes().await {
            if !bytes.is_empty() && bytes.len() <= MAX_REMOTE_DICT_BYTES {
                return Some(bytes.to_vec());
            }
        }
    }
    None
}

/// Silently checks remote OSS/GitHub i18n manifest and downloads any newer dictionary packs.
/// Returns the list of apps whose local overlay dictionary was updated.
/// Never returns an error to callers so offline/404 setups seamlessly fall back to built-in dicts.
pub async fn refresh_remote_i18n_packs(paths: &AppPaths) -> Vec<AppId> {
    if paths.is_test {
        return Vec::new();
    }
    let switch_state = read_switch_state(paths);
    let remote_server_i18n_url = format!(
        "{}/api/desktop/i18n-manifest",
        switch_state.normalized_base_url()
    );
    let bypass = crate::network::resolve_bypass_for_state(paths, &switch_state).await;
    let Ok(client) = apply_proxy_policy(
        Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .user_agent(format!("TakoSwitch/{APP_VERSION}")),
        bypass,
    )
    .build()
    else {
        return Vec::new();
    };

    let manifest_bytes = match fetch_bytes_with_fallback(
        &client,
        &remote_server_i18n_url,
        Some(DEFAULT_I18N_MANIFEST_URL),
    )
    .await
    {
        Some(bytes) => Some(bytes),
        None => {
            fetch_bytes_with_fallback(
                &client,
                DEFAULT_OSS_I18N_MANIFEST_URL,
                Some(DEFAULT_FALLBACK_I18N_MANIFEST_URL),
            )
            .await
        }
    };
    let Some(manifest_bytes) = manifest_bytes
    else {
        return Vec::new();
    };

    let Ok(manifest) = serde_json::from_slice::<I18nPackManifest>(&manifest_bytes) else {
        return Vec::new();
    };

    let mut updated = Vec::new();
    for &app_id in &[AppId::Claude, AppId::Antigravity] {
        let Some(entry) = manifest.apps.get(app_id.as_str()) else {
            continue;
        };
        let rev = entry.revision.trim();
        if rev.is_empty() || !app_meets_min_version(entry.min_app_version.as_deref()) {
            continue;
        }
        if let Some((local_meta, _)) = read_verified_local_pack(paths, app_id) {
            if local_meta.revision == rev {
                if let Some(exp_sha) = entry.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if local_meta.sha256.eq_ignore_ascii_case(exp_sha) {
                        continue;
                    }
                } else {
                    continue;
                }
            }
        }

        let Some(dict_bytes) =
            fetch_bytes_with_fallback(&client, &entry.url, entry.fallback_url.as_deref()).await
        else {
            continue;
        };

        if let Ok(true) = install_i18n_pack_bytes(
            paths,
            app_id,
            rev,
            &dict_bytes,
            entry.sha256.as_deref(),
            entry.min_app_version.as_deref(),
        ) {
            updated.push(app_id);
        }
    }

    updated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_and_load_verified_overlay_updates_effective_patch_version() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let claude_base = builtin_ui_patch_version(AppId::Claude);
        assert_eq!(
            effective_ui_patch_version(&paths, AppId::Claude),
            claude_base
        );
        assert!(load_i18n_overlay_dict(&paths, AppId::Claude).is_none());

        let dict_bytes = r#"{"Hello World":"你好世界","Scheduled tasks":"定时任务"}"#.as_bytes();
        let sha = sha256_hex(dict_bytes);

        // Wrong checksum must be rejected
        assert!(install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.1",
            dict_bytes,
            Some("0000deadbeef"),
            None,
        )
        .is_err());
        assert!(load_i18n_overlay_dict(&paths, AppId::Claude).is_none());

        // Valid checksum installs cleanly and changes effective patch version
        assert!(install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.1",
            dict_bytes,
            Some(&sha),
            None,
        )
        .unwrap());
        assert_eq!(
            effective_ui_patch_version(&paths, AppId::Claude),
            format!("{claude_base}+pack.20261123.1")
        );
        let loaded = load_i18n_overlay_dict(&paths, AppId::Claude).unwrap();
        assert_eq!(loaded.get("Hello World").map(String::as_str), Some("你好世界"));

        // Re-installing identical revision+sha is a no-op (returns false)
        assert!(!install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.1",
            dict_bytes,
            Some(&sha),
            None,
        )
        .unwrap());

        // Corrupting dict.json causes automatic fallback to built-in version
        fs::write(i18n_pack_dir(&paths, AppId::Claude).join("dict.json"), b"{}").unwrap();
        assert_eq!(
            effective_ui_patch_version(&paths, AppId::Claude),
            claude_base
        );
        assert!(load_i18n_overlay_dict(&paths, AppId::Claude).is_none());
    }

    #[test]
    fn ui_patch_version_is_decoupled_from_app_version_with_legacy_compat() {
        let claude_ver = builtin_ui_patch_version(AppId::Claude);
        let agy_ver = builtin_ui_patch_version(AppId::Antigravity);

        assert_ne!(claude_ver, APP_VERSION);
        assert_ne!(agy_ver, APP_VERSION);
        assert_ne!(claude_ver, agy_ver);
        assert!(claude_ver.starts_with(&format!("{CLAUDE_UI_PATCH_ENGINE_REV}.")));
        assert_ne!(claude_ver, LEGACY_CLAUDE_E1_BASELINE);
        assert!(agy_ver.starts_with(&format!("{ANTIGRAVITY_UI_PATCH_ENGINE_REV}.")));
        assert_ne!(agy_ver, LEGACY_ANTIGRAVITY_E1_BASELINE);

        // CRLF normalization must yield identical fingerprint across OS line endings
        assert_eq!(
            normalized_sha256_prefix8("{\n  \"a\": \"b\"\n}"),
            normalized_sha256_prefix8("{\r\n  \"a\": \"b\"\r\n}")
        );

        // Legacy installs that already shipped the identical e1 dict/engine need no repatch
        // against the frozen e1 baseline, but DO require an update once engine rev bumps to 2.
        assert!(is_ui_patch_version_current(
            AppId::Claude,
            Some("2.3.7"),
            LEGACY_CLAUDE_E1_BASELINE
        ));
        assert!(is_ui_patch_version_current(
            AppId::Claude,
            Some("2.3.10"),
            LEGACY_CLAUDE_E1_BASELINE
        ));
        assert!(!is_ui_patch_version_current(
            AppId::Claude,
            Some("2.3.6"),
            LEGACY_CLAUDE_E1_BASELINE
        ));
        assert!(!is_ui_patch_version_current(AppId::Claude, Some("2.3.10"), claude_ver));

        assert!(is_ui_patch_version_current(
            AppId::Antigravity,
            Some("2.3.5"),
            LEGACY_ANTIGRAVITY_E1_BASELINE
        ));
        assert!(is_ui_patch_version_current(
            AppId::Antigravity,
            Some("2.3.10"),
            LEGACY_ANTIGRAVITY_E1_BASELINE
        ));
        assert!(!is_ui_patch_version_current(
            AppId::Antigravity,
            Some("2.3.4"),
            LEGACY_ANTIGRAVITY_E1_BASELINE
        ));
        assert!(!is_ui_patch_version_current(
            AppId::Antigravity,
            Some("2.3.10"),
            agy_ver
        ));
        assert!(!is_ui_patch_version_current(
            AppId::Antigravity,
            Some(LEGACY_ANTIGRAVITY_E1_BASELINE),
            agy_ver
        ));

        // Cloud pack update must invalidate legacy install without matching pack suffix
        let claude_with_pack = format!("{LEGACY_CLAUDE_E1_BASELINE}+pack.20261128.1");
        assert!(!is_ui_patch_version_current(AppId::Claude, Some("2.3.10"), &claude_with_pack));
        assert!(is_ui_patch_version_current(
            AppId::Claude,
            Some("2.3.10+pack.20261128.1"),
            &claude_with_pack
        ));

        // Any future dict hash or engine rev bump must invalidate both legacy and old hashes
        assert!(!is_ui_patch_version_current(AppId::Claude, Some("2.3.10"), "1.deadbeef"));
        assert!(!is_ui_patch_version_current(AppId::Claude, Some(claude_ver), "3.deadbeef"));
    }

    #[test]
    fn merge_json_dict_overrides_and_preserves_builtin_entries() {
        let builtin = r#"{"A":"甲","B":"乙"}"#;
        let mut overlay = HashMap::new();
        overlay.insert("B".to_string(), "新乙".to_string());
        overlay.insert("C".to_string(), "丙".to_string());
        let merged_str = merge_json_dict_with_overlay(builtin, Some(overlay));
        let parsed: HashMap<String, String> = serde_json::from_str(&merged_str).unwrap();
        assert_eq!(parsed.get("A").map(String::as_str), Some("甲"));
        assert_eq!(parsed.get("B").map(String::as_str), Some("新乙"));
        assert_eq!(parsed.get("C").map(String::as_str), Some("丙"));
    }
}
