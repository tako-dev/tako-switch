//! L3 Hash-Bucketed Staged Rollout, Local Blacklist & Circuit-Breaker Telemetry.

use crate::config::{read_or_create_device_id, write_atomic, AppPaths};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_TELEMETRY_EVENTS: usize = 64;

fn default_rollout_pct() -> u8 { 100 }

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KernelReleaseManifest {
    pub version: String,
    pub download_url: String,
    #[serde(default)]
    pub fallback_urls: Vec<String>,
    pub sha256: String,
    pub minisign_signature: String,
    #[serde(default = "default_rollout_pct")]
    pub rollout_pct: u8,
    #[serde(default)]
    pub circuit_broken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_host_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlacklistEntry {
    pub reason: String,
    pub blacklisted_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct KernelBlacklistStore {
    #[serde(default)]
    entries: BTreeMap<String, BlacklistEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "decision", rename_all = "camelCase")]
pub enum RolloutAdmissionDecision {
    Eligible { bucket: u8 },
    SkippedUpToDate,
    BlockedServerCircuitBreaker,
    BlockedLocalBlacklist,
    DeferredGrayscaleBucket { bucket: u8, rollout_pct: u8 },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotSwapTelemetryEvent {
    pub event_kind: String,
    pub from_version: String,
    pub to_version: String,
    pub device_bucket: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub ts_ms: u64,
}

pub fn kernel_blacklist_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("kernel").join("blacklist.json")
}

pub fn hotswap_telemetry_path(paths: &AppPaths) -> PathBuf {
    paths.tako_dir.join("kernel").join("hotswap-events.jsonl")
}

/// Deterministic rollout bucket in `0..100`: `u64::from_be_bytes(SHA-256("{device_id}:{version}")[0..8]) % 100`.
pub fn compute_device_rollout_bucket(device_id: &str, version: &str) -> u8 {
    let digest = Sha256::digest(format!("{device_id}:{version}").as_bytes());
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest[..8]);
    (u64::from_be_bytes(head) % 100) as u8
}

fn parse_semver(raw: &str) -> Option<((u64, u64, u64), Option<String>)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    if s.is_empty() { return None; }
    let no_build = s.split('+').next().unwrap_or("");
    let (core, pre) = match no_build.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (no_build, None),
    };
    let mut it = core.split('.');
    let maj = it.next()?.parse::<u64>().ok()?;
    let min = it.next().unwrap_or("0").parse::<u64>().ok()?;
    let pat = it.next().unwrap_or("0").parse::<u64>().ok()?;
    if it.next().is_some() { return None; }
    Some(((maj, min, pat), pre))
}

pub fn is_newer_semver(current: &str, target: &str) -> bool {
    let (Some((cc, cp)), Some((tc, tp))) = (parse_semver(current), parse_semver(target)) else {
        return false;
    };
    if tc != cc { return tc > cc; }
    match (cp, tp) {
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (Some(c), Some(t)) => t > c,
        (None, None) => false,
    }
}

fn read_blacklist_store(paths: &AppPaths) -> KernelBlacklistStore {
    fs::read_to_string(kernel_blacklist_path(paths))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn is_version_blacklisted(paths: &AppPaths, version: &str) -> bool {
    let ver = version.trim();
    !ver.is_empty() && read_blacklist_store(paths).entries.contains_key(ver)
}

pub fn blacklist_bad_version(paths: &AppPaths, version: &str, reason: &str) -> Result<(), String> {
    let ver = version.trim();
    if ver.is_empty() {
        return Err("版本号不能为空，无法写入内核黑名单".to_string());
    }
    let mut store = read_blacklist_store(paths);
    store.entries.insert(ver.to_string(), BlacklistEntry {
        reason: reason.to_string(),
        blacklisted_at_ms: now_unix_ms(),
    });
    let bytes = serde_json::to_vec_pretty(&store).map_err(|e| format!("序列化内核黑名单失败: {e}"))?;
    write_atomic(&kernel_blacklist_path(paths), &bytes, false)
}

pub fn evaluate_rollout_admission(
    paths: &AppPaths,
    current_version: &str,
    manifest: &KernelReleaseManifest,
) -> RolloutAdmissionDecision {
    if !is_newer_semver(current_version, &manifest.version) {
        return RolloutAdmissionDecision::SkippedUpToDate;
    }
    if manifest.min_host_version.as_deref().is_some_and(|m| is_newer_semver(current_version, m)) {
        return RolloutAdmissionDecision::SkippedUpToDate;
    }
    if manifest.circuit_broken {
        return RolloutAdmissionDecision::BlockedServerCircuitBreaker;
    }
    if is_version_blacklisted(paths, &manifest.version) {
        return RolloutAdmissionDecision::BlockedLocalBlacklist;
    }
    let device_id = read_or_create_device_id(paths);
    let bucket = compute_device_rollout_bucket(&device_id, &manifest.version);
    let rollout_pct = manifest.rollout_pct.min(100);
    if rollout_pct == 0 || bucket >= rollout_pct {
        return RolloutAdmissionDecision::DeferredGrayscaleBucket { bucket, rollout_pct };
    }
    RolloutAdmissionDecision::Eligible { bucket }
}

pub fn read_hotswap_telemetry(paths: &AppPaths) -> Vec<HotSwapTelemetryEvent> {
    let Ok(raw) = fs::read_to_string(hotswap_telemetry_path(paths)) else { return Vec::new(); };
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<HotSwapTelemetryEvent>(l).ok())
        .collect()
}

pub fn record_hotswap_telemetry(paths: &AppPaths, ev: &HotSwapTelemetryEvent) -> Result<(), String> {
    let mut events = read_hotswap_telemetry(paths);
    events.push(ev.clone());
    if events.len() > MAX_TELEMETRY_EVENTS {
        events.drain(0..events.len() - MAX_TELEMETRY_EVENTS);
    }
    let mut out = String::new();
    for item in &events {
        out.push_str(&serde_json::to_string(item).map_err(|e| format!("序列化热替换遥测失败: {e}"))?);
        out.push('\n');
    }
    write_atomic(&hotswap_telemetry_path(paths), out.as_bytes(), false)
}

pub fn compute_local_rollback_rate(paths: &AppPaths) -> (usize, usize, f64) {
    let events = read_hotswap_telemetry(paths);
    let swaps = events.iter().filter(|e| e.event_kind == "swap_applied").count();
    let rollbacks = events.iter().filter(|e| e.event_kind == "boot_rollback_triggered").count();
    let passed = events.iter().filter(|e| e.event_kind == "boot_selfcheck_passed").count();
    let total = if swaps > 0 { swaps.max(rollbacks) } else { rollbacks + passed };
    let rate = if total == 0 { 0.0 } else { rollbacks as f64 / total as f64 };
    (rollbacks, total, rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn sample_manifest(version: &str, rollout_pct: u8, circuit_broken: bool) -> KernelReleaseManifest {
        KernelReleaseManifest {
            version: version.to_string(),
            download_url: "https://dl.example/kernel/tako-switch".to_string(),
            fallback_urls: vec![],
            sha256: "a".repeat(64),
            minisign_signature: "sig".to_string(),
            rollout_pct,
            circuit_broken,
            min_host_version: None,
        }
    }

    #[test]
    fn device_rollout_bucket_is_deterministic_and_spread() {
        let b1 = compute_device_rollout_bucket("dev-abc123", "2.5.0");
        assert_eq!(b1, compute_device_rollout_bucket("dev-abc123", "2.5.0"));
        assert!(b1 < 100);
        let seen: std::collections::HashSet<u8> = (0..200)
            .map(|i| compute_device_rollout_bucket(&format!("device-{i:04}"), "2.5.0"))
            .collect();
        assert!(seen.iter().all(|&b| b < 100) && seen.len() > 50);
    }

    #[test]
    fn rollout_admission_checks_semver_breaker_blacklist_and_grayscale() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let bucket = compute_device_rollout_bucket(&read_or_create_device_id(&paths), "2.5.0");

        assert_eq!(evaluate_rollout_admission(&paths, "2.5.0", &sample_manifest("2.5.0", 100, false)), RolloutAdmissionDecision::SkippedUpToDate);
        assert_eq!(evaluate_rollout_admission(&paths, "2.6.0", &sample_manifest("2.5.0", 100, false)), RolloutAdmissionDecision::SkippedUpToDate);
        assert_eq!(evaluate_rollout_admission(&paths, "2.4.38", &sample_manifest("2.5.0", 100, true)), RolloutAdmissionDecision::BlockedServerCircuitBreaker);
        assert_eq!(evaluate_rollout_admission(&paths, "2.4.38", &sample_manifest("2.5.0", 0, false)), RolloutAdmissionDecision::DeferredGrayscaleBucket { bucket, rollout_pct: 0 });
        assert_eq!(evaluate_rollout_admission(&paths, "2.4.38", &sample_manifest("2.5.0", bucket, false)), RolloutAdmissionDecision::DeferredGrayscaleBucket { bucket, rollout_pct: bucket });
        assert_eq!(evaluate_rollout_admission(&paths, "2.4.38", &sample_manifest("2.5.0", bucket.saturating_add(1).min(100), false)), RolloutAdmissionDecision::Eligible { bucket });

        blacklist_bad_version(&paths, "2.5.0", "boot timeout").unwrap();
        assert!(is_version_blacklisted(&paths, "2.5.0"));
        assert_eq!(evaluate_rollout_admission(&paths, "2.4.38", &sample_manifest("2.5.0", 100, false)), RolloutAdmissionDecision::BlockedLocalBlacklist);
    }

    #[test]
    fn telemetry_ring_caps_at_64_and_computes_rollback_rate() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        for i in 0..70u64 {
            let kind = if i % 2 == 0 { "swap_applied" } else { "boot_selfcheck_passed" };
            record_hotswap_telemetry(&paths, &HotSwapTelemetryEvent {
                event_kind: kind.to_string(), from_version: "2.4.38".to_string(),
                to_version: format!("2.5.{i}"), device_bucket: 12,
                startup_ms: Some(120), reason: None, ts_ms: 1000 + i,
            }).unwrap();
        }
        let all = read_hotswap_telemetry(&paths);
        assert_eq!(all.len(), MAX_TELEMETRY_EVENTS);
        assert_eq!(all[0].ts_ms, 1006);

        record_hotswap_telemetry(&paths, &HotSwapTelemetryEvent {
            event_kind: "boot_rollback_triggered".to_string(), from_version: "2.4.38".to_string(),
            to_version: "2.5.99".to_string(), device_bucket: 12,
            startup_ms: None, reason: Some("probe failed".to_string()), ts_ms: 2000,
        }).unwrap();
        let (rollbacks, total, rate) = compute_local_rollback_rate(&paths);
        assert_eq!(rollbacks, 1);
        assert!(total > 0 && (rate - (1.0 / total as f64)).abs() < 1e-9);
    }
}
