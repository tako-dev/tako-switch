//! Idempotent v2.4.x -> v3.0 smooth upgrade migration (`L6 §2`).

use crate::adapters::{inspect_antigravity_ui_patch, AppId, UiPatchStatus};
use crate::agy_proxy::read_gateway_endpoint_port;
use crate::config::{
    copy_file_atomic, read_main_api_key, read_switch_state, write_atomic, AppPaths, SwitchState,
};
use crate::edgeone::sites_ledger_path;
use crate::plan_types::{ComputePlan, PlanKind, ProtocolDialect, QuotaTrackerSpec};
use crate::plans::{
    load_plan_registry, mask_api_key, save_plan_registry, store_plan_secret, PLAN_ID_OFFICIAL,
    PLAN_ID_TAKO_DEFAULT,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const MIGRATION_V3_VERSION: u32 = 3;
pub const PLAN_ID_TAKO_AGY_DEDICATED: &str = "tako-agy-dedicated";

pub fn migration_v3_marker_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("migration_v3.json")
}

pub fn v2_state_backup_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("state.v2.bak.json")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub already_migrated: bool,
    pub backed_up_v2_state: bool,
    pub migrated_main_key_to_tako_plan: bool,
    pub migrated_dedicated_agy_key_plan_id: Option<String>,
    pub preserved_gateway_port: Option<u16>,
    pub detected_active_packs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrationMarker {
    version: u32,
    migrated_at_ms: u64,
    report: MigrationReport,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn read_existing_marker(paths: &AppPaths) -> Option<MigrationMarker> {
    let raw = fs::read_to_string(migration_v3_marker_path(paths)).ok()?;
    serde_json::from_str::<MigrationMarker>(&raw).ok()
}

fn has_ui_patch_evidence(paths: &AppPaths) -> bool {
    let backups_root = paths.switch_dir().join("backups");
    let has_backup = fs::read_dir(&backups_root)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            let p = entry.path();
            p.is_file() || fs::read_dir(&p).ok().and_then(|mut it| it.next()).is_some()
        });
    if has_backup {
        return true;
    }
    let has_marker = fs::read_dir(paths.switch_dir())
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.contains("ui-patch") || name.contains("i18n")
        });
    if has_marker {
        return true;
    }
    if !paths.is_test {
        let info = inspect_antigravity_ui_patch(paths);
        if info.has_valid_backup
            || matches!(
                info.status,
                UiPatchStatus::Patched | UiPatchStatus::OutdatedAfterUpgrade
            )
        {
            return true;
        }
    }
    false
}

fn detect_active_packs(paths: &AppPaths, state: &SwitchState, state_existed: bool) -> Vec<String> {
    let mut packs = Vec::new();
    let has_feedback_file = paths.home.join(".gemini").join("GEMINI.md").exists();
    if (state.prefer_chinese_ui && has_ui_patch_evidence(paths))
        || (state_existed && state.agy_feedback_preset)
        || has_feedback_file
    {
        packs.push("client-harness".to_string());
    }

    let has_remote_file = paths.switch_dir().join("remote-control.json").exists();
    let has_remote_hub = state
        .remote_hub_url
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if has_remote_file || has_remote_hub {
        packs.push("remote-and-hub".to_string());
    }

    if paths.tako_dir.join("agy-seat").join("lease.json").exists() {
        packs.push("cloud-seats".to_string());
    }

    if paths.switch_dir().join("edgeone-sites.json").exists() || sites_ledger_path(paths).exists() {
        packs.push("web-deploy".to_string());
    }
    packs
}

pub fn run_v2_to_v3_migration(paths: &AppPaths) -> Result<MigrationReport, String> {
    if let Some(marker) = read_existing_marker(paths) {
        if marker.version >= MIGRATION_V3_VERSION {
            let mut report = marker.report;
            report.already_migrated = true;
            return Ok(report);
        }
    }

    let mut report = MigrationReport::default();
    let state_path = paths.state_path();
    let state_existed = state_path.exists();
    let backup_path = v2_state_backup_path(paths);
    if state_existed && !backup_path.exists() {
        copy_file_atomic(&state_path, &backup_path, true)?;
        report.backed_up_v2_state = true;
    }

    let state = read_switch_state(paths);
    let main_key = read_main_api_key(paths);
    let mut reg = load_plan_registry(paths);

    if let Some(ref mk) = main_key {
        if let Some(tako_plan) = reg.plans.iter_mut().find(|p| p.id == PLAN_ID_TAKO_DEFAULT) {
            tako_plan.base_url = state.normalized_base_url();
            tako_plan.masked_key = mask_api_key(mk);
            tako_plan.updated_at_ms = now_epoch_ms();
        }
        if reg.default_plan_id == PLAN_ID_OFFICIAL {
            reg.default_plan_id = PLAN_ID_TAKO_DEFAULT.to_string();
        }
        report.migrated_main_key_to_tako_plan = true;
    }

    let dedicated_agy_key = state
        .agy_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| main_key.as_deref() != Some(*s));

    if let Some(agy_key) = dedicated_agy_key {
        let (handle, masked) = store_plan_secret(paths, agy_key)?;
        let dedicated_plan = ComputePlan {
            id: PLAN_ID_TAKO_AGY_DEDICATED.to_string(),
            name: "Antigravity 专属密钥".to_string(),
            kind: PlanKind::TakoPayg,
            protocol: ProtocolDialect::GeminiNative,
            base_url: state.normalized_base_url(),
            anthropic_base_url: None,
            secret_handle: handle,
            masked_key: masked,
            append_to_menus: false,
            models: Vec::new(),
            opus_model: None,
            sonnet_model: None,
            haiku_model: None,
            model_mappings: BTreeMap::new(),
            default_upstream_model: None,
            extra_headers: BTreeMap::new(),
            quota_tracker: QuotaTrackerSpec::None,
            enabled: true,
            updated_at_ms: now_epoch_ms(),
        };
        if let Some(slot) = reg
            .plans
            .iter_mut()
            .find(|p| p.id == PLAN_ID_TAKO_AGY_DEDICATED)
        {
            *slot = dedicated_plan;
        } else {
            reg.plans.push(dedicated_plan);
        }
        reg.client_bindings.insert(
            AppId::Antigravity.as_str().to_string(),
            PLAN_ID_TAKO_AGY_DEDICATED.to_string(),
        );
        report.migrated_dedicated_agy_key_plan_id = Some(PLAN_ID_TAKO_AGY_DEDICATED.to_string());
    }

    for app in &state.explicit_official_apps {
        reg.client_bindings
            .insert(app.as_str().to_string(), PLAN_ID_OFFICIAL.to_string());
    }
    save_plan_registry(paths, &reg)?;

    report.preserved_gateway_port = read_gateway_endpoint_port(paths);
    report.detected_active_packs = detect_active_packs(paths, &state, state_existed);

    let marker = MigrationMarker {
        version: MIGRATION_V3_VERSION,
        migrated_at_ms: now_epoch_ms(),
        report: report.clone(),
    };
    let bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|e| format!("序列化迁移标记失败: {e}"))?;
    write_atomic(&migration_v3_marker_path(paths), &bytes, false)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{save_switch_auth, save_switch_state};
    use crate::plans::{plans_registry_path, resolve_plan_secret};

    #[test]
    fn clean_install_creates_marker_without_v2_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let report = run_v2_to_v3_migration(&paths).unwrap();
        assert!(!report.already_migrated);
        assert!(!report.backed_up_v2_state);
        assert!(!report.migrated_main_key_to_tako_plan);
        assert!(report.migrated_dedicated_agy_key_plan_id.is_none());
        assert!(report.preserved_gateway_port.is_none());
        assert!(report.detected_active_packs.is_empty());
        assert!(migration_v3_marker_path(&paths).exists());
        assert!(!v2_state_backup_path(&paths).exists());
    }

    #[test]
    fn v2_upgrade_migrates_keys_preserves_port_packs_and_is_idempotent() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("sk-main-v2-key-1111"), None, None).unwrap();

        let mut state = SwitchState::default_for(&paths);
        state.agy_api_key = Some("sk-agy-dedicated-9999".to_string());
        state.explicit_official_apps = vec![AppId::Codex];
        state.remote_hub_url = Some("https://hub.example.com".to_string());
        save_switch_state(&paths, &state).unwrap();

        let gw_path = paths.switch_dir().join("gateway-endpoint.json");
        write_atomic(&gw_path, br#"{"port":18419}"#, true).unwrap();
        write_atomic(
            &paths.tako_dir.join("agy-seat").join("lease.json"),
            br#"{"seatId":"s1"}"#,
            false,
        )
        .unwrap();
        write_atomic(
            &paths.switch_dir().join("edgeone-sites.json"),
            br#"[]"#,
            false,
        )
        .unwrap();

        let first = run_v2_to_v3_migration(&paths).unwrap();
        assert!(!first.already_migrated);
        assert!(first.backed_up_v2_state);
        assert!(first.migrated_main_key_to_tako_plan);
        assert_eq!(
            first.migrated_dedicated_agy_key_plan_id.as_deref(),
            Some(PLAN_ID_TAKO_AGY_DEDICATED)
        );
        assert_eq!(first.preserved_gateway_port, Some(18419));
        for pack in ["client-harness", "remote-and-hub", "cloud-seats", "web-deploy"] {
            assert!(first.detected_active_packs.iter().any(|p| p == pack));
        }

        let reg = load_plan_registry(&paths);
        assert_eq!(
            reg.client_bindings.get("antigravity").map(String::as_str),
            Some(PLAN_ID_TAKO_AGY_DEDICATED)
        );
        assert_eq!(
            reg.client_bindings.get("codex").map(String::as_str),
            Some(PLAN_ID_OFFICIAL)
        );
        let agy_plan = reg
            .plans
            .iter()
            .find(|p| p.id == PLAN_ID_TAKO_AGY_DEDICATED)
            .unwrap();
        assert_eq!(agy_plan.kind, PlanKind::TakoPayg);
        assert_eq!(agy_plan.protocol, ProtocolDialect::GeminiNative);
        assert!(!agy_plan.secret_handle.is_empty());
        assert_eq!(
            resolve_plan_secret(&paths, agy_plan).as_deref(),
            Some("sk-agy-dedicated-9999")
        );
        let default_plan = reg.plans.iter().find(|p| p.id == PLAN_ID_TAKO_DEFAULT).unwrap();
        assert_eq!(
            resolve_plan_secret(&paths, default_plan).as_deref(),
            Some("sk-main-v2-key-1111")
        );

        let backup_before = fs::read_to_string(v2_state_backup_path(&paths)).unwrap();
        let mut edited = load_plan_registry(&paths);
        edited.plans[0].name = "User Edited Official".to_string();
        save_plan_registry(&paths, &edited).unwrap();
        let plans_before = fs::read_to_string(plans_registry_path(&paths)).unwrap();

        let second = run_v2_to_v3_migration(&paths).unwrap();
        assert!(second.already_migrated);
        assert_eq!(fs::read_to_string(v2_state_backup_path(&paths)).unwrap(), backup_before);
        assert_eq!(fs::read_to_string(plans_registry_path(&paths)).unwrap(), plans_before);
    }
}
