use crate::adapters::{get_adapter, AppId, AppSnapshot, InstallInfo};
use crate::config::{
    apply_proxy_policy, read_switch_state, write_atomic, AppPaths, ReleaseChannel, SwitchState,
    DEFAULT_CANARY_MANIFEST_URL, DEFAULT_FALLBACK_CANARY_MANIFEST_URL,
    DEFAULT_FALLBACK_MANIFEST_URL, DEFAULT_MANIFEST_URL,
};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformArtifact {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha512: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    pub install_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_bundle_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_family_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppManifestEntry {
    pub display_name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility_note: Option<String>,
    #[serde(default)]
    pub platforms: HashMap<String, PlatformArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema_version: u32,
    pub generated_at: String,
    #[serde(default)]
    pub apps: HashMap<String, AppManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub app_id: AppId,
    pub installed: bool,
    pub installed_version: Option<String>,
    pub remote_version: Option<String>,
    pub has_update: bool,
    pub platform_supported: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_platforms: Vec<String>,
    pub artifact: Option<PlatformArtifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatibility_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestCheckResult {
    pub source_url: String,
    pub manifest: Manifest,
    pub updates: Vec<AppUpdateStatus>,
}

const BUNDLED_MANIFEST_RAW: &str = include_str!("../../manifest/manifest.json");

pub fn bundled_manifest() -> Option<Manifest> {
    serde_json::from_str::<Manifest>(BUNDLED_MANIFEST_RAW).ok()
}

/// Fills in any apps or platform entries present in the binary's bundled manifest
/// that are missing from a remote/cached manifest (e.g., when a new client like
/// WorkBuddy is shipped before the remote CDN manifest is refreshed), without
/// ever downgrading or overwriting entries already provided by the remote feed.
pub fn merge_with_bundled_fallback(mut manifest: Manifest) -> Manifest {
    let Some(bundled) = bundled_manifest() else {
        return manifest;
    };
    for (app_id, bundled_entry) in bundled.apps {
        match manifest.apps.get_mut(&app_id) {
            None => {
                manifest.apps.insert(app_id, bundled_entry);
            }
            Some(existing) => {
                for (plat, art) in bundled_entry.platforms {
                    existing.platforms.entry(plat).or_insert(art);
                }
                if existing.changelog_url.is_none() {
                    existing.changelog_url = bundled_entry.changelog_url;
                }
                // Only backfill version-specific notes when remote matches the bundled version
                // so a newer remote release never displays stale bundled release notes.
                if compare_versions(&existing.version, &bundled_entry.version) == Ordering::Equal {
                    if existing.release_notes.is_none() {
                        existing.release_notes = bundled_entry.release_notes;
                    }
                    if existing.highlights.is_empty() {
                        existing.highlights = bundled_entry.highlights;
                    }
                    if existing.published_at.is_none() {
                        existing.published_at = bundled_entry.published_at;
                    }
                    if existing.compatibility_note.is_none() {
                        existing.compatibility_note = bundled_entry.compatibility_note;
                    }
                }
            }
        }
    }
    manifest
}

pub fn manifest_cache_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("manifest-cache.json")
}

pub fn manifest_etag_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("manifest-etag.txt")
}

pub fn manifest_bundle_etag_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("manifest-bundle-etag.txt")
}

pub fn load_cached_manifest(paths: &AppPaths) -> Option<Manifest> {
    let cached = fs::read_to_string(manifest_cache_path(paths))
        .ok()
        .and_then(|raw| serde_json::from_str::<Manifest>(&raw).ok());
    match cached {
        Some(m) => Some(merge_with_bundled_fallback(m)),
        None => bundled_manifest(),
    }
}

pub fn host_platform_keys() -> &'static [&'static str] {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        &["macos-arm64", "macos-universal"]
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        &["macos-x64", "macos-universal"]
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        &["windows-x64"]
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        &["windows-arm64", "windows-x64"]
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64")
    )))]
    {
        &[]
    }
}

pub fn resolve_platform_artifact_for_keys<'a>(
    manifest: &'a Manifest,
    app_id: AppId,
    keys: &[&str],
) -> Option<(String, &'a PlatformArtifact)> {
    let entry = manifest.apps.get(app_id.as_str())?;
    for key in keys {
        if let Some(art) = entry.platforms.get(*key) {
            let ver = art
                .version
                .as_deref()
                .filter(|v| !v.is_empty())
                .unwrap_or(&entry.version)
                .to_string();
            return Some((ver, art));
        }
    }
    None
}

pub fn resolve_platform_artifact(
    manifest: &Manifest,
    app_id: AppId,
) -> Option<(String, &PlatformArtifact)> {
    resolve_platform_artifact_for_keys(manifest, app_id, host_platform_keys())
}

pub fn supported_platform_keys(manifest: &Manifest, app_id: AppId) -> Vec<String> {
    let Some(entry) = manifest.apps.get(app_id.as_str()) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = entry.platforms.keys().cloned().collect();
    keys.sort();
    keys
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VerSeg {
    num: Option<u64>,
    text: String,
}

fn parse_version_segments(raw: &str) -> Vec<VerSeg> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    if cleaned.is_empty() {
        return Vec::new();
    }
    cleaned
        .split(['.', '-', '+'])
        .filter(|p| !p.is_empty())
        .map(|part| {
            let digit_prefix: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            let num = (!digit_prefix.is_empty())
                .then(|| digit_prefix.parse::<u64>().ok())
                .flatten();
            let rest = &part[digit_prefix.len()..];
            VerSeg {
                num,
                text: rest.to_ascii_lowercase(),
            }
        })
        .collect()
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let sa = parse_version_segments(a);
    let sb = parse_version_segments(b);
    let max_len = sa.len().max(sb.len());
    for idx in 0..max_len {
        let pa = sa.get(idx);
        let pb = sb.get(idx);
        let num_a = pa.and_then(|s| s.num).unwrap_or(0);
        let num_b = pb.and_then(|s| s.num).unwrap_or(0);
        match num_a.cmp(&num_b) {
            Ordering::Equal => {
                let ta = pa.map(|s| s.text.as_str()).unwrap_or("");
                let tb = pb.map(|s| s.text.as_str()).unwrap_or("");
                if ta != tb {
                    // Release beats prerelease suffix when same numeric segment
                    return match (ta.is_empty(), tb.is_empty()) {
                        (true, false) => Ordering::Greater,
                        (false, true) => Ordering::Less,
                        _ => ta.cmp(tb),
                    };
                }
            }
            other => return other,
        }
    }
    Ordering::Equal
}

fn build_app_update_status(
    app_id: AppId,
    install: InstallInfo,
    manifest: &Manifest,
    platform_keys: &[&str],
) -> AppUpdateStatus {
    let entry = manifest.apps.get(app_id.as_str());
    let supported_platforms = supported_platform_keys(manifest, app_id);
    let resolved = resolve_platform_artifact_for_keys(manifest, app_id, platform_keys);
    let (remote_version, platform_supported, artifact) = match resolved {
        Some((ver, art)) => (Some(ver), true, Some(art.clone())),
        None => {
            let top_ver = entry.map(|e| e.version.clone());
            (top_ver, false, None)
        }
    };
    let has_update = match (
        install.installed,
        &install.version,
        &remote_version,
        platform_supported,
    ) {
        (true, Some(local), Some(remote), true) => {
            compare_versions(remote, local) == Ordering::Greater
        }
        _ => false,
    };
    AppUpdateStatus {
        app_id,
        installed: install.installed,
        installed_version: install.version,
        remote_version,
        has_update,
        platform_supported,
        supported_platforms,
        artifact,
        release_notes: entry.and_then(|e| e.release_notes.clone()),
        highlights: entry.map(|e| e.highlights.clone()).unwrap_or_default(),
        published_at: entry.and_then(|e| e.published_at.clone()),
        changelog_url: entry.and_then(|e| e.changelog_url.clone()),
        compatibility_note: entry.and_then(|e| e.compatibility_note.clone()),
    }
}

pub fn compute_updates_from_snapshots(
    apps: &[AppSnapshot],
    manifest: &Manifest,
) -> Vec<AppUpdateStatus> {
    let platform_keys = host_platform_keys();
    apps.iter()
        .map(|snap| build_app_update_status(snap.id, snap.install.clone(), manifest, platform_keys))
        .collect()
}

pub fn compute_updates(paths: &AppPaths, manifest: &Manifest) -> Vec<AppUpdateStatus> {
    let platform_keys = host_platform_keys();
    AppId::all()
        .iter()
        .map(|&app_id| {
            let install = get_adapter(app_id).detect_install(paths);
            build_app_update_status(app_id, install, manifest, platform_keys)
        })
        .collect()
}

const LEGACY_DEFAULT_MANIFEST_URL: &str =
    "https://dsh-tako-dl.oss-cn-shanghai.aliyuncs.com/tako-switch/manifest.json";

/// Compute ordered manifest feed URLs for `state`.
/// - When using default feeds, always queries the remote Tako server (`{base_url}/api/desktop/client-manifest`)
///   FIRST so new managed client versions take effect dynamically without releasing a new Tako Switch binary,
///   then falls back seamlessly to China CDN (`dl.lven.asia`) and GitHub raw.
/// - When a custom `manifest_url` is explicitly configured, honors that custom primary URL first.
pub fn effective_manifest_urls(state: &SwitchState) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !urls.iter().any(|u| u == trimmed) {
            urls.push(trimmed.to_string());
        }
    };

    let primary = state.manifest_url.trim();
    let fallback = state.fallback_manifest_url.trim();
    let base_url = state.normalized_base_url();
    let remote_stable = format!("{base_url}/api/desktop/client-manifest");
    let remote_canary = format!("{base_url}/api/desktop/client-manifest?channel=canary");

    let is_default_primary = primary.is_empty()
        || primary == DEFAULT_MANIFEST_URL
        || primary == LEGACY_DEFAULT_MANIFEST_URL;
    let is_default_fallback = fallback.is_empty() || fallback == DEFAULT_FALLBACK_MANIFEST_URL;

    if state.release_channel == ReleaseChannel::Canary {
        if is_default_primary {
            push_unique(&remote_canary);
            push_unique(DEFAULT_CANARY_MANIFEST_URL);
        } else {
            push_unique(primary);
        }
        if is_default_fallback {
            push_unique(DEFAULT_FALLBACK_CANARY_MANIFEST_URL);
        } else {
            push_unique(fallback);
        }
        // Always fall back to stable manifest when no active canary feed exists.
        if is_default_primary {
            push_unique(&remote_stable);
            push_unique(DEFAULT_MANIFEST_URL);
        } else {
            push_unique(primary);
        }
        if is_default_fallback {
            push_unique(DEFAULT_FALLBACK_MANIFEST_URL);
        } else {
            push_unique(fallback);
        }
        return urls;
    }

    if is_default_primary {
        push_unique(&remote_stable);
        push_unique(DEFAULT_MANIFEST_URL);
    } else {
        push_unique(primary);
    }
    if is_default_fallback {
        push_unique(DEFAULT_FALLBACK_MANIFEST_URL);
    } else {
        push_unique(fallback);
    }
    urls
}

pub async fn fetch_manifest(paths: &AppPaths) -> Result<(String, Manifest), String> {
    if paths.is_test {
        if let Some(cached) = load_cached_manifest(paths) {
            return Ok(("test-cached".to_string(), cached));
        }
    }
    let state = read_switch_state(paths);
    let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
    let client = apply_proxy_policy(
        Client::builder().timeout(Duration::from_secs(12)),
        bypass,
    )
    .build()
    .map_err(|e| format!("初始化 HTTP 客户端失败: {e}"))?;

    let urls = effective_manifest_urls(&state);
    let cached_etag = fs::read_to_string(manifest_etag_path(paths))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let has_local_cache = manifest_cache_path(paths).exists();

    let mut errors = Vec::new();
    for url in urls {
        if url.is_empty() {
            continue;
        }
        let mut req = client.get(&url);
        if url.contains("/api/desktop/client-manifest") && has_local_cache {
            if let Some(ref etag) = cached_etag {
                req = req.header("If-None-Match", etag);
            }
        }
        match req.send().await {
            Ok(resp) if resp.status().as_u16() == 304 => {
                if let Some(cached) = load_cached_manifest(paths) {
                    return Ok((url, cached));
                }
            }
            Ok(resp) if resp.status().is_success() => {
                let resp_etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                match resp.json::<Manifest>().await {
                    Ok(manifest) => {
                        let merged = merge_with_bundled_fallback(manifest);
                        if let Ok(bytes) = serde_json::to_vec_pretty(&merged) {
                            let _ = write_atomic(&manifest_cache_path(paths), &bytes, false);
                        }
                        if let Some(etag) = resp_etag {
                            let _ = write_atomic(&manifest_etag_path(paths), etag.as_bytes(), false);
                        }
                        return Ok((url, merged));
                    }
                    Err(err) => errors.push(format!("{url}: JSON 解析失败 ({err})")),
                }
            }
            Ok(resp) => errors.push(format!("{url}: HTTP {}", resp.status().as_u16())),
            Err(err) => errors.push(format!("{url}: {err}")),
        }
    }

    if let Some(cached) = load_cached_manifest(paths) {
        return Ok(("cached".to_string(), cached));
    }

    Err(format!("拉取软件清单失败: {}", errors.join("; ")))
}

/// Triggered by `/api/desktop/me` 60-second heartbeat whenever `client_manifest_etag` rotates
/// on the remote server so new managed client versions and hot-update i18n packs sync automatically.
pub async fn notify_heartbeat_client_manifest_etag(paths: &AppPaths, server_bundle_etag: &str) {
    if paths.is_test {
        return;
    }
    let trimmed = server_bundle_etag.trim();
    if trimmed.is_empty() {
        return;
    }
    let current = fs::read_to_string(manifest_bundle_etag_path(paths))
        .ok()
        .map(|s| s.trim().to_string());
    if current.as_deref() == Some(trimmed) && manifest_cache_path(paths).exists() {
        return;
    }
    // Clear per-endpoint ETag before refreshing so the new version is fetched immediately.
    let _ = fs::remove_file(manifest_etag_path(paths));
    if fetch_manifest(paths).await.is_ok() {
        let _ = write_atomic(&manifest_bundle_etag_path(paths), trimmed.as_bytes(), false);
    }
    let _ = crate::adapters::refresh_remote_i18n_packs(paths).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fallback_fills_missing_workbuddy_without_overwriting_remote_versions() {
        let mut remote = Manifest {
            schema_version: 1,
            generated_at: "2026-11-25T00:00:00Z".to_string(),
            apps: HashMap::new(),
        };
        remote.apps.insert(
            "claude".to_string(),
            AppManifestEntry {
                display_name: "Claude Desktop".to_string(),
                version: "9.9.9".to_string(),
                release_notes: None,
                highlights: Vec::new(),
                published_at: None,
                changelog_url: None,
                compatibility_note: None,
                platforms: HashMap::from([(
                    "macos-universal".to_string(),
                    PlatformArtifact {
                        url: "https://example.com/claude-9.9.9.zip".to_string(),
                        fallback_url: None,
                        version: Some("9.9.9".to_string()),
                        sha256: None,
                        sha512: None,
                        size: Some(123),
                        install_type: "zip".to_string(),
                        app_bundle_name: Some("Claude.app".to_string()),
                        silent_args: None,
                        package_family_name: None,
                    },
                )]),
            },
        );

        let merged = merge_with_bundled_fallback(remote);
        assert!(merged.apps.contains_key("workbuddy"));
        let wb_platforms = &merged.apps["workbuddy"].platforms;
        assert!(wb_platforms.contains_key("macos-arm64"));
        assert!(wb_platforms.contains_key("macos-x64"));
        assert!(wb_platforms.contains_key("windows-x64"));
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        assert!(resolve_platform_artifact(&merged, AppId::WorkBuddy).is_some());
        assert_eq!(merged.apps["claude"].version, "9.9.9");
        // Newer remote version must NOT inherit stale bundled release notes
        assert!(merged.apps["claude"].release_notes.is_none());
        assert!(merged.apps["claude"].highlights.is_empty());
        assert_eq!(
            merged.apps["claude"].platforms["macos-universal"].url,
            "https://example.com/claude-9.9.9.zip"
        );
    }

    #[test]
    fn bundled_fallback_backfills_release_notes_only_when_version_matches() {
        let bundled = bundled_manifest().expect("bundled manifest must parse");
        let agy = &bundled.apps["antigravity"];
        let mut remote = Manifest {
            schema_version: 1,
            generated_at: "2026-12-01T00:00:00Z".to_string(),
            apps: HashMap::new(),
        };
        remote.apps.insert(
            "antigravity".to_string(),
            AppManifestEntry {
                display_name: agy.display_name.clone(),
                version: agy.version.clone(),
                release_notes: None,
                highlights: Vec::new(),
                published_at: None,
                changelog_url: None,
                compatibility_note: None,
                platforms: agy.platforms.clone(),
            },
        );
        let merged = merge_with_bundled_fallback(remote);
        assert!(
            merged.apps["antigravity"].release_notes.is_some()
                || !merged.apps["antigravity"].highlights.is_empty()
        );
    }

    #[test]
    fn compares_semver_and_calver_formats() {
        assert_eq!(compare_versions("1.20.2", "1.20.1"), Ordering::Greater);
        assert_eq!(compare_versions("v1.20.2", "1.20.2"), Ordering::Equal);
        assert_eq!(
            compare_versions("26.1112.1", "26.1111.71704"),
            Ordering::Greater
        );
        assert_eq!(
            compare_versions("26.1111.71704.0", "26.1111.71704"),
            Ordering::Equal
        );
        assert_eq!(compare_versions("1.20.0", "1.20.0-beta.1"), Ordering::Greater);
        assert_eq!(compare_versions("1.3.0", "1.12.0"), Ordering::Less);
        // DSH product versions may ship as RC. A release beats the same numeric
        // RC, and a higher RC is still an upgrade. The prerelease tag is not dropped.
        assert_eq!(compare_versions("0.1.61", "0.1.61-rc.2"), Ordering::Greater);
        assert_eq!(compare_versions("0.1.61-rc.2", "0.1.61-rc.1"), Ordering::Greater);
        assert_eq!(compare_versions("0.1.61-rc.2", "0.1.60"), Ordering::Greater);
        assert_eq!(compare_versions("0.1.61-rc.2", "0.1.61-rc.2"), Ordering::Equal);
    }

    #[test]
    fn canary_channel_prefers_canary_feed_with_stable_fallback() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut state = SwitchState::default_for(&paths);
        let base = state.normalized_base_url();
        assert_eq!(
            effective_manifest_urls(&state),
            vec![
                format!("{base}/api/desktop/client-manifest"),
                DEFAULT_MANIFEST_URL.to_string(),
                DEFAULT_FALLBACK_MANIFEST_URL.to_string(),
            ]
        );

        state.release_channel = ReleaseChannel::Canary;
        assert_eq!(
            effective_manifest_urls(&state),
            vec![
                format!("{base}/api/desktop/client-manifest?channel=canary"),
                DEFAULT_CANARY_MANIFEST_URL.to_string(),
                DEFAULT_FALLBACK_CANARY_MANIFEST_URL.to_string(),
                format!("{base}/api/desktop/client-manifest"),
                DEFAULT_MANIFEST_URL.to_string(),
                DEFAULT_FALLBACK_MANIFEST_URL.to_string(),
            ]
        );

        state.manifest_url = "https://custom.example.com/manifest.json".to_string();
        assert_eq!(
            effective_manifest_urls(&state),
            vec![
                "https://custom.example.com/manifest.json".to_string(),
                DEFAULT_FALLBACK_CANARY_MANIFEST_URL.to_string(),
                DEFAULT_FALLBACK_MANIFEST_URL.to_string(),
            ]
        );
    }

    #[test]
    fn bundled_manifest_user_copy_has_no_internal_engineering_jargon() {
        let bundled = bundled_manifest().expect("bundled manifest must parse");
        let banned_tokens = [
            "TestBench",
            "run-20",
            "PASS",
            "cleaned=",
            concat!("app", ".asar"),
            "product.json",
            "CustomModelsJSON",
            "锚点",
            "anomalyAudit",
            "基线档案",
            "COS",
            "三门禁",
            "门禁",
            "沙盒",
            "沙箱",
            "解包差分",
            "realPatch",
            "patchVersion",
            "codesign",
            "mirror-pinned",
            "Hyper-V",
            "母盘",
            "MSIX Identity",
            "AppVersion",
            "localeOverride",
            "owlAppIni",
            "异常审计",
            "不阻塞放行",
            "清理回执",
        ];

        for expected_app in ["dsh-tako", "codex", "claude", "antigravity", "workbuddy"] {
            let entry = bundled
                .apps
                .get(expected_app)
                .unwrap_or_else(|| panic!("bundled manifest missing app {expected_app}"));
            let compat = entry
                .compatibility_note
                .as_deref()
                .unwrap_or_else(|| panic!("{expected_app} missing compatibilityNote"));
            assert!(
                !compat.trim().is_empty() && compat.chars().count() <= 160,
                "{expected_app} compatibilityNote must be 1-2 concise sentences (got {} chars)",
                compat.chars().count()
            );

            let mut user_texts: Vec<(&str, &str)> = vec![("compatibilityNote", compat)];
            if let Some(rn) = entry.release_notes.as_deref() {
                user_texts.push(("releaseNotes", rn));
            }
            for hl in &entry.highlights {
                user_texts.push(("highlights", hl.as_str()));
            }
            for (field, text) in user_texts {
                for token in banned_tokens {
                    assert!(
                        !text.contains(token),
                        "{expected_app}.{field} leaked internal jargon {token:?}: {text}"
                    );
                }
            }
        }
    }

    #[test]
    fn manifest_deserialization_excludes_internal_audit_fields() {
        let raw = r#"{
            "schemaVersion": 1,
            "generatedAt": "2026-12-23T02:45:00Z",
            "apps": {
                "workbuddy": {
                    "displayName": "WorkBuddy",
                    "version": "5.13.2",
                    "releaseNotes": "WorkBuddy 5.13.2 稳定更新。",
                    "highlights": ["原生简体中文界面，通过官方高速直链下载"],
                    "compatibilityNote": "已通过 macOS 与 Windows 双端兼容性及官方签名验证，原生简体中文并采用官方高速直链下载，安装后可直接使用 Tako 模型。",
                    "verificationAudit": "TestBench run-20261222-026 6/6 PASS cleaned=true CustomModelsJSON=true anomalyAudit",
                    "changelogSummary": "internal changelog summary with bundle archive",
                    "gates": { "anomalyAudit": "warn" },
                    "platforms": {
                        "macos-arm64": {
                            "url": "https://example.com/wb.dmg",
                            "installType": "dmg"
                        }
                    }
                }
            }
        }"#;
        let parsed: Manifest = serde_json::from_str(raw).expect("manifest must deserialize");
        let serialized = serde_json::to_string(&parsed).expect("manifest must re-serialize");
        assert!(!serialized.contains("verificationAudit"));
        assert!(!serialized.contains("changelogSummary"));
        assert!(!serialized.contains("TestBench"));
        assert!(!serialized.contains("CustomModelsJSON"));
        assert!(!serialized.contains("anomalyAudit"));
        assert!(serialized.contains("官方高速直链下载"));
    }

    #[test]
    fn intel_mac_reports_dsh_tako_platform_unsupported_with_supported_platforms_list() {
        let bundled = bundled_manifest().expect("bundled manifest must parse");
        let uninstalled = InstallInfo {
            installed: false,
            version: None,
            install_path: None,
            install_kind: None,
        };

        let intel_status = build_app_update_status(
            AppId::DshTako,
            uninstalled.clone(),
            &bundled,
            &["macos-x64", "macos-universal"],
        );
        assert!(!intel_status.platform_supported);
        assert!(intel_status.artifact.is_none());
        assert!(!intel_status.has_update);
        assert_eq!(
            intel_status.supported_platforms,
            vec!["macos-arm64".to_string(), "windows-x64".to_string()]
        );

        let arm_status = build_app_update_status(
            AppId::DshTako,
            uninstalled,
            &bundled,
            &["macos-arm64", "macos-universal"],
        );
        assert!(arm_status.platform_supported);
        assert!(arm_status.artifact.is_some());
    }
}
