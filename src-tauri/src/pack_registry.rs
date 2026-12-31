use crate::config::{write_atomic, AppPaths};
use crate::module_host::{
    activate_module_version, module_pack_dir, module_versions_dir, read_active_module, sha256_hex,
    verify_sha256_hex,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const EMBEDDED_DOCTOR_MANIFEST: &[u8] =
    include_bytes!("../resources/modules/doctor-harness/manifest.json");
const DEFAULT_PACK_VERSION: &str = "1.0.0";

/// Unified identifier for the 6 external dynamic Packs (`L1 §3` & `L5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackId {
    CloudSeats,
    TakoCli,
    ClientHarness,
    DoctorHarness,
    WebDeploy,
    RemoteAndHub,
}

impl PackId {
    pub const ALL: [PackId; 6] = [
        PackId::CloudSeats,
        PackId::TakoCli,
        PackId::ClientHarness,
        PackId::DoctorHarness,
        PackId::WebDeploy,
        PackId::RemoteAndHub,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            PackId::CloudSeats => "cloud-seats",
            PackId::TakoCli => "tako-cli",
            PackId::ClientHarness => "client-harness",
            PackId::DoctorHarness => "doctor-harness",
            PackId::WebDeploy => "web-deploy",
            PackId::RemoteAndHub => "remote-and-hub",
        }
    }

    pub fn from_str_id(raw: &str) -> Option<Self> {
        match raw.trim() {
            "cloud-seats" => Some(PackId::CloudSeats),
            "tako-cli" => Some(PackId::TakoCli),
            "client-harness" => Some(PackId::ClientHarness),
            "doctor-harness" => Some(PackId::DoctorHarness),
            "web-deploy" => Some(PackId::WebDeploy),
            "remote-and-hub" => Some(PackId::RemoteAndHub),
            _ => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            PackId::CloudSeats => "云端坐席",
            PackId::TakoCli => "终端 CLI 托管",
            PackId::ClientHarness => "外部客户端 Harness 增强",
            PackId::DoctorHarness => "智能配号与排障微插件",
            PackId::WebDeploy => "EdgeOne 网站一键托管",
            PackId::RemoteAndHub => "手机远控桥与扩展市场",
        }
    }

    pub fn subtitle(&self) -> &'static str {
        match self {
            PackId::CloudSeats => "双轨独立计量 Antigravity IDE / Hub 零侵入云端坐席引擎",
            PackId::TakoCli => "按需私有沙盒安装 tako-cli 与受管运行时，零全局 PATH 污染",
            PackId::ClientHarness => {
                "客户端界面汉化、One-Go 全局准则、Stop Guard 护栏与 IDE 伴侣插件（按客户端精确版本熔断保护）"
            }
            PackId::DoctorHarness => {
                "受控 6 工具沙盒微智能体：粘贴文档自动配置第三方套餐 + 客户端配置损坏一键自愈与撤销"
            }
            PackId::WebDeploy => "本地静态站点与前端产物一键打包发布托管",
            PackId::RemoteAndHub => "手机远程协同 WSS 桥接守护与 MCP / Skills / Plugins / Prompts 市场",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackStatusSnapshot {
    pub id: PackId,
    pub title: String,
    pub subtitle: String,
    pub installed: bool,
    pub enabled: bool,
    pub active_version: Option<String>,
    pub sha256: Option<String>,
    pub disk_bytes: u64,
    pub circuit_broken_reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PacksPersistedState {
    #[serde(default)]
    enabled: BTreeMap<PackId, bool>,
    #[serde(default)]
    circuit_broken: BTreeMap<PackId, String>,
}

/// Version recipe gate with automatic circuit breaker for `ClientHarness`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientHarnessRecipeGate {
    #[serde(default)]
    pub dynamic_overrides: BTreeMap<String, Vec<String>>,
}

impl ClientHarnessRecipeGate {
    pub fn evaluate(
        &self,
        client_id: &str,
        detected_client_version: &str,
        supported_version_prefixes: &[&str],
    ) -> Result<(), String> {
        let client = client_id.trim();
        let detected = normalize_version(detected_client_version);
        if detected.is_empty() {
            return Err(format!(
                "ClientHarness 熔断: 无法识别客户端 {client} 版本号，已拒绝侵入式修改以防损坏"
            ));
        }
        let static_match = supported_version_prefixes
            .iter()
            .any(|prefix| version_matches_prefix(&detected, prefix));
        let dynamic_match = self
            .dynamic_overrides
            .get(client)
            .map(|prefixes| prefixes.iter().any(|p| version_matches_prefix(&detected, p)))
            .unwrap_or(false);
        if static_match || dynamic_match {
            Ok(())
        } else {
            Err(format!(
                "ClientHarness 熔断: 客户端 {client} 已升级至未适配版本 {detected}（受支持前缀: {}），已自动停止修改避免破坏客户端",
                supported_version_prefixes.join(", ")
            ))
        }
    }
}

fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

fn version_matches_prefix(detected: &str, raw_prefix: &str) -> bool {
    let prefix = normalize_version(raw_prefix);
    if prefix.is_empty() {
        return false;
    }
    detected == prefix
        || detected
            .strip_prefix(&prefix)
            .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
}

fn packs_state_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("packs_state.json")
}

fn read_packs_state(paths: &AppPaths) -> PacksPersistedState {
    fs::read_to_string(packs_state_path(paths))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_packs_state(paths: &AppPaths, state: &PacksPersistedState) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("序列化 Pack 状态失败: {e}"))?;
    write_atomic(&packs_state_path(paths), &bytes, false)
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return 0;
    }
    if meta.is_file() {
        return meta.len();
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        }
    }
    total
}

fn embedded_cloud_seats_runtime_path() -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(parent) = dir.parent() {
                cands.push(parent.join("Resources/modules/cloud-seats/agy-seat-runtime.mjs"));
                cands.push(parent.join("Resources/resources/modules/cloud-seats/agy-seat-runtime.mjs"));
            }
            cands.push(dir.join("resources/modules/cloud-seats/agy-seat-runtime.mjs"));
        }
    }
    cands.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/modules/cloud-seats/agy-seat-runtime.mjs"),
    );
    cands.into_iter().find(|p| p.is_file())
}

pub fn has_embedded_pack_resource(pack_id: PackId) -> bool {
    match pack_id {
        PackId::DoctorHarness => !EMBEDDED_DOCTOR_MANIFEST.is_empty(),
        PackId::CloudSeats => embedded_cloud_seats_runtime_path().is_some(),
        _ => false,
    }
}

fn build_pack_snapshot(paths: &AppPaths, state: &PacksPersistedState, id: PackId) -> PackStatusSnapshot {
    let pack_dir = module_pack_dir(paths, id.as_str());
    let disk_bytes = dir_size_bytes(&pack_dir);
    let active = read_active_module(paths, id.as_str());
    let installed = active.is_some() || disk_bytes > 0;
    let enabled = state.enabled.get(&id).copied().unwrap_or(false) && installed;
    PackStatusSnapshot {
        id,
        title: id.title().to_string(),
        subtitle: id.subtitle().to_string(),
        installed,
        enabled,
        active_version: active.as_ref().map(|a| a.current_version.clone()),
        sha256: active.and_then(|a| (!a.sha256.is_empty()).then_some(a.sha256)),
        disk_bytes,
        circuit_broken_reason: state.circuit_broken.get(&id).cloned(),
    }
}

pub fn list_packs_status(paths: &AppPaths) -> Vec<PackStatusSnapshot> {
    let state = read_packs_state(paths);
    PackId::ALL
        .iter()
        .map(|&id| build_pack_snapshot(paths, &state, id))
        .collect()
}

/// Returns `true` when `pack_id` is enabled in `packs_state.json`, or (for `ClientHarness`
/// when never explicitly toggled yet) when `prefer_chinese_ui` is on and a UI patch is
/// already active/migrated. Always returns `false` once uninstalled in `ModulesBoxPanel`.
pub fn is_pack_enabled(paths: &AppPaths, pack_id: PackId) -> bool {
    let state = read_packs_state(paths);
    if let Some(&explicit) = state.enabled.get(&pack_id) {
        if !explicit {
            return false;
        }
        let pack_dir = module_pack_dir(paths, pack_id.as_str());
        return read_active_module(paths, pack_id.as_str()).is_some()
            || dir_size_bytes(&pack_dir) > 0;
    }
    match pack_id {
        PackId::ClientHarness => {
            if !crate::config::read_switch_state(paths).prefer_chinese_ui {
                return false;
            }
            let agy_active = matches!(
                crate::adapters::inspect_antigravity_ui_patch(paths).status,
                crate::adapters::UiPatchStatus::Patched
                    | crate::adapters::UiPatchStatus::OutdatedAfterUpgrade
            );
            let claude_active = matches!(
                crate::adapters::inspect_claude_ui_patch(paths).status,
                crate::adapters::UiPatchStatus::Patched
                    | crate::adapters::UiPatchStatus::OutdatedAfterUpgrade
            );
            agy_active || claude_active || crate::migration::migration_v3_marker_path(paths).exists()
        }
        _ => false,
    }
}

/// Returns `true` if the user explicitly disabled or uninstalled `pack_id` in `packs_state.json`.
pub fn is_pack_explicitly_disabled(paths: &AppPaths, pack_id: PackId) -> bool {
    read_packs_state(paths).enabled.get(&pack_id) == Some(&false)
}

/// Enforces `ClientHarness` recipe matrix compatibility when an explicit `recipes.json`
/// entry exists for `client_id` under `modules/client-harness/recipes.json`.
pub fn check_client_harness_if_recipes_configured(
    paths: &AppPaths,
    client_id: &str,
    detected_client_version: Option<&str>,
) -> Result<(), String> {
    let gate = load_client_harness_gate(paths);
    if !gate.dynamic_overrides.contains_key(client_id.trim()) {
        return Ok(());
    }
    check_client_harness_compatibility(
        paths,
        client_id,
        detected_client_version.unwrap_or(""),
        &[],
    )
}

fn materialize_pack_metadata(paths: &AppPaths, pack_id: PackId) -> Result<(String, String), String> {
    if let Some(active) = read_active_module(paths, pack_id.as_str()) {
        if dir_size_bytes(&module_pack_dir(paths, pack_id.as_str())) > 0 {
            return Ok((active.current_version, active.sha256));
        }
    }
    let (file_name, payload, version): (&str, Vec<u8>, String) = match pack_id {
        PackId::DoctorHarness => {
            let ver = serde_json::from_slice::<serde_json::Value>(EMBEDDED_DOCTOR_MANIFEST)
                .ok()
                .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(String::from))
                .unwrap_or_else(|| DEFAULT_PACK_VERSION.to_string());
            ("manifest.json", EMBEDDED_DOCTOR_MANIFEST.to_vec(), ver)
        }
        PackId::CloudSeats => {
            if let Some(src) = embedded_cloud_seats_runtime_path() {
                let bytes = fs::read(&src).map_err(|e| format!("读取内置云端坐席模块失败: {e}"))?;
                ("agy-seat-runtime.mjs", bytes, DEFAULT_PACK_VERSION.to_string())
            } else {
                let stub = serde_json::json!({
                    "packId": "cloud-seats",
                    "version": DEFAULT_PACK_VERSION,
                    "embeddedAvailable": false
                });
                ("manifest.json", serde_json::to_vec_pretty(&stub).unwrap(), DEFAULT_PACK_VERSION.to_string())
            }
        }
        _ => {
            let meta = serde_json::json!({
                "packId": pack_id.as_str(),
                "title": pack_id.title(),
                "version": DEFAULT_PACK_VERSION,
                "embedded": has_embedded_pack_resource(pack_id),
            });
            ("manifest.json", serde_json::to_vec_pretty(&meta).unwrap(), DEFAULT_PACK_VERSION.to_string())
        }
    };

    let expected_sha = sha256_hex(&payload);
    let verified_sha = verify_sha256_hex(&payload, &expected_sha)?;
    let dst = module_versions_dir(paths, pack_id.as_str()).join(&version).join(file_name);
    write_atomic(&dst, &payload, false)?;
    activate_module_version(paths, pack_id.as_str(), &version, &verified_sha)?;
    Ok((version, verified_sha))
}

pub fn enable_pack(paths: &AppPaths, pack_id: PackId) -> Result<PackStatusSnapshot, String> {
    let _ = materialize_pack_metadata(paths, pack_id)?;
    let mut state = read_packs_state(paths);
    state.enabled.insert(pack_id, true);
    save_packs_state(paths, &state)?;
    Ok(build_pack_snapshot(paths, &state, pack_id))
}

pub fn uninstall_pack(paths: &AppPaths, pack_id: PackId) -> Result<PackStatusSnapshot, String> {
    let pack_dir = module_pack_dir(paths, pack_id.as_str());
    if pack_dir.exists() {
        fs::remove_dir_all(&pack_dir)
            .map_err(|e| format!("卸载模块包 {} 清理目录失败: {e}", pack_id.as_str()))?;
    }
    if pack_id == PackId::TakoCli {
        let cli_dir = paths.tako_dir.join("modules").join("tako-cli");
        if cli_dir.exists() {
            let _ = fs::remove_dir_all(&cli_dir);
        }
    }
    let mut state = read_packs_state(paths);
    state.enabled.insert(pack_id, false);
    state.circuit_broken.remove(&pack_id);
    save_packs_state(paths, &state)?;
    Ok(build_pack_snapshot(paths, &state, pack_id))
}

fn load_client_harness_gate(paths: &AppPaths) -> ClientHarnessRecipeGate {
    let recipe_path = module_pack_dir(paths, PackId::ClientHarness.as_str()).join("recipes.json");
    fs::read_to_string(recipe_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Checks exact version recipe match for `ClientHarness`; auto-trips circuit breaker on mismatch.
pub fn check_client_harness_compatibility(
    paths: &AppPaths,
    client_id: &str,
    detected_client_version: &str,
    supported_version_prefixes: &[&str],
) -> Result<(), String> {
    let gate = load_client_harness_gate(paths);
    let mut state = read_packs_state(paths);
    match gate.evaluate(client_id, detected_client_version, supported_version_prefixes) {
        Ok(()) => {
            if state.circuit_broken.remove(&PackId::ClientHarness).is_some() {
                let _ = save_packs_state(paths, &state);
            }
            Ok(())
        }
        Err(reason) => {
            state.circuit_broken.insert(PackId::ClientHarness, reason.clone());
            let _ = save_packs_state(paths, &state);
            Err(reason)
        }
    }
}

/// Seamlessly re-activates already-used capabilities after v2.4.x -> v3 migration.
pub fn activate_migrated_packs(paths: &AppPaths, pack_ids: &[String]) -> Result<(), String> {
    for raw in pack_ids {
        if let Some(id) = PackId::from_str_id(raw) {
            enable_pack(paths, id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_and_uninstall_all_six_packs_cleans_disk_to_zero() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let initial = list_packs_status(&paths);
        assert_eq!(initial.len(), 6);
        assert!(initial.iter().all(|p| !p.installed && !p.enabled && p.disk_bytes == 0));
        assert!(has_embedded_pack_resource(PackId::DoctorHarness));

        for pack in PackId::ALL {
            let st = enable_pack(&paths, pack).unwrap();
            assert!(st.installed && st.enabled);
            assert!(st.disk_bytes > 0);
            assert!(st.active_version.is_some());
            assert!(st.sha256.is_some());
        }
        assert!(list_packs_status(&paths).iter().all(|p| p.installed && p.enabled && p.disk_bytes > 0));

        for pack in PackId::ALL {
            let st = uninstall_pack(&paths, pack).unwrap();
            assert!(!st.installed && !st.enabled);
            assert_eq!(st.disk_bytes, 0);
            assert!(st.active_version.is_none());
            assert!(!module_pack_dir(&paths, pack.as_str()).exists());
        }
        assert!(list_packs_status(&paths).iter().all(|p| !p.installed && !p.enabled && p.disk_bytes == 0));
    }

    #[test]
    fn client_harness_version_mismatch_trips_circuit_breaker() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        enable_pack(&paths, PackId::ClientHarness).unwrap();

        let err = check_client_harness_compatibility(&paths, "antigravity", "2.0.0-beta.1", &["1.10", "1.11"])
            .unwrap_err();
        assert!(err.contains("熔断"));
        let snapped = list_packs_status(&paths)
            .into_iter()
            .find(|p| p.id == PackId::ClientHarness)
            .unwrap();
        assert_eq!(snapped.circuit_broken_reason.as_deref(), Some(err.as_str()));

        // Prefix boundary check: "1.11" must NOT match "1.110.0"
        assert!(check_client_harness_compatibility(&paths, "antigravity", "1.110.0", &["1.11"]).is_err());

        // Verified matching version clears circuit breaker
        check_client_harness_compatibility(&paths, "antigravity", "v1.11.4", &["1.10", "1.11"]).unwrap();
        let cleared = list_packs_status(&paths)
            .into_iter()
            .find(|p| p.id == PackId::ClientHarness)
            .unwrap();
        assert!(cleared.circuit_broken_reason.is_none());

        // Dynamic override file allows newly released version without binary update
        let override_gate = ClientHarnessRecipeGate {
            dynamic_overrides: BTreeMap::from([("antigravity".to_string(), vec!["2.0".to_string()])]),
        };
        let recipe_path = module_pack_dir(&paths, "client-harness").join("recipes.json");
        write_atomic(&recipe_path, &serde_json::to_vec(&override_gate).unwrap(), false).unwrap();
        check_client_harness_compatibility(&paths, "antigravity", "2.0.3", &["1.11"]).unwrap();
    }

    #[test]
    fn activate_migrated_packs_enables_only_requested_packs() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        activate_migrated_packs(
            &paths,
            &["cloud-seats".into(), "doctor-harness".into(), "unknown-pack".into()],
        )
        .unwrap();
        let statuses = list_packs_status(&paths);
        for st in statuses {
            let expected = matches!(st.id, PackId::CloudSeats | PackId::DoctorHarness);
            assert_eq!(st.enabled, expected);
            assert_eq!(st.installed, expected);
        }
    }
}
