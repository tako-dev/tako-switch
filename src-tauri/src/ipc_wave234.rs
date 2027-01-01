//! Tauri v2 IPC commands for Wave 2/3/4: Multi-Plan registry, Zero-Content SQLite Usage Ledger,
//! Doctor Harness micro-agent, 6 Dynamic Packs, and L3 Silent Microkernel Hot-Swap status.

use crate::adapters::{AppId, AppMode};
use crate::config::AppPaths;
use crate::doctor_chat::{run_doctor_chat_turn, DoctorChatReply, DoctorChatTurnInput};
use crate::doctor_harness::{
    analyze_and_probe_third_party_doc, apply_declarative_client_repair, diagnose_local_clients,
    list_doctor_undo_snapshots, undo_doctor_repair, ClientHealthFinding, DoctorUndoReceipt,
    ProposedPlanDraft,
};
use crate::kernel_hotswap::{read_kernel_slot_state, KernelSlotState};
use crate::pack_registry::{
    enable_pack, list_packs_status, uninstall_pack, PackId, PackStatusSnapshot,
};
use crate::plan_types::{ComputePlan, PlanKind, PlanRegistry, QuotaTrackerSpec, UsageEventRecord};
use crate::plans::{
    bind_client_plan, load_plan_registry, probe_http_plan_quota, remove_plan, set_default_plan,
    upsert_plan, PlanQuotaStatus, UpsertPlanInput,
};
use crate::rollout_telemetry::compute_local_rollback_rate;
use crate::usage_ledger::{
    clear_usage_ledger as clear_ledger_db, compute_local_budget_quota, query_recent_events,
    query_usage_summary, LedgerSummary,
};
use crate::window_lifecycle::SwitchTxGuard;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_epoch_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) async fn reconcile_gateway_for_plans(paths: AppPaths) {
    let _ = tokio::task::spawn_blocking(move || {
        if crate::agy_proxy::any_client_uses_local_gateway(&paths) {
            let _ = crate::agy_proxy::ensure_gateway_service(&paths);
        } else {
            let _ = crate::agy_proxy::stop_gateway_service_if_unused(&paths);
        }
    })
    .await;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelHotSwapStatus {
    pub active_version: String,
    pub stage: String,
    pub staged_version: Option<String>,
    pub last_verified_version: Option<String>,
    pub rollback_count: usize,
    pub total_swap_count: usize,
}

pub fn build_kernel_hotswap_status(paths: &AppPaths) -> KernelHotSwapStatus {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let (rollback_count, total_swap_count, _) = compute_local_rollback_rate(paths);
    match read_kernel_slot_state(paths) {
        Some(KernelSlotState::Idle {
            active_version,
            last_verified_version,
        }) => KernelHotSwapStatus {
            active_version: if active_version.is_empty() {
                current
            } else {
                active_version
            },
            stage: "idle".to_string(),
            staged_version: None,
            last_verified_version,
            rollback_count,
            total_swap_count,
        },
        Some(KernelSlotState::Staged { target_version, .. }) => KernelHotSwapStatus {
            active_version: current,
            stage: "staged".to_string(),
            staged_version: Some(target_version),
            last_verified_version: None,
            rollback_count,
            total_swap_count,
        },
        Some(KernelSlotState::PendingBootVerify { target_version, .. }) => KernelHotSwapStatus {
            active_version: current,
            stage: "pending_boot_verify".to_string(),
            staged_version: Some(target_version),
            last_verified_version: None,
            rollback_count,
            total_swap_count,
        },
        Some(KernelSlotState::RolledBack {
            restored_version, ..
        }) => KernelHotSwapStatus {
            active_version: if restored_version.is_empty() {
                current
            } else {
                restored_version
            },
            stage: "rolled_back".to_string(),
            staged_version: None,
            last_verified_version: None,
            rollback_count,
            total_swap_count,
        },
        None => KernelHotSwapStatus {
            active_version: current.clone(),
            stage: "idle".to_string(),
            staged_version: None,
            last_verified_version: Some(current),
            rollback_count,
            total_swap_count,
        },
    }
}

#[tauri::command]
pub fn get_plan_registry() -> Result<PlanRegistry, String> {
    let paths = AppPaths::detect()?;
    Ok(load_plan_registry(&paths))
}

fn refresh_workbuddy_models_if_managed(paths: &AppPaths) {
    if paths.is_test {
        return;
    }
    let snap = crate::adapters::snapshot_app(paths, AppId::WorkBuddy);
    if snap.install.installed && snap.mode != AppMode::Official {
        let _ = crate::adapters::get_adapter(AppId::WorkBuddy).apply_mode(paths, snap.mode);
    }
}

#[tauri::command]
pub async fn upsert_compute_plan(input: UpsertPlanInput) -> Result<ComputePlan, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let plan = upsert_plan(&paths, input)?;
    let paths_wb = paths.clone();
    let _ = tokio::task::spawn_blocking(move || refresh_workbuddy_models_if_managed(&paths_wb)).await;
    reconcile_gateway_for_plans(paths).await;
    Ok(plan)
}

#[tauri::command]
pub async fn remove_compute_plan(plan_id: String) -> Result<PlanRegistry, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let reg = remove_plan(&paths, &plan_id)?;
    let paths_wb = paths.clone();
    let _ = tokio::task::spawn_blocking(move || refresh_workbuddy_models_if_managed(&paths_wb)).await;
    reconcile_gateway_for_plans(paths).await;
    Ok(reg)
}

pub(crate) fn sync_desktop_adapter_for_plan_binding(paths: &AppPaths, reg: &PlanRegistry, app_id: AppId) {
    if app_id == AppId::DshTako {
        return;
    }
    let snap = crate::adapters::snapshot_app(paths, app_id);
    if !snap.install.installed {
        return;
    }
    let Some(plan) = reg.resolve_plan_for_app(app_id) else {
        return;
    };
    match plan.kind {
        PlanKind::ThirdPartyTokenPlan if snap.mode == AppMode::Official => {
            let mut state = crate::config::read_switch_state(paths);
            if state.explicit_official_apps.contains(&app_id) {
                state.set_explicit_official(app_id, false);
                let _ = crate::config::save_switch_state(paths, &state);
            }
            if !paths.is_test {
                let _ = crate::agy_proxy::ensure_gateway_service(paths);
            }
            let _ = crate::adapters::get_adapter(app_id).apply_mode(paths, AppMode::Tako);
        }
        PlanKind::Official if snap.mode != AppMode::Official => {
            let _ = crate::adapters::get_adapter(app_id).apply_mode(paths, AppMode::Official);
        }
        _ => {}
    }
}

#[tauri::command]
pub async fn set_default_compute_plan(plan_id: String) -> Result<PlanRegistry, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let reg = set_default_plan(&paths, &plan_id)?;
    let paths_sync = paths.clone();
    let reg_sync = reg.clone();
    let _ = tokio::task::spawn_blocking(move || {
        for &app_id in AppId::all() {
            if !reg_sync.client_bindings.contains_key(app_id.as_str()) {
                sync_desktop_adapter_for_plan_binding(&paths_sync, &reg_sync, app_id);
            }
        }
    })
    .await;
    reconcile_gateway_for_plans(paths).await;
    Ok(reg)
}

#[tauri::command]
pub async fn bind_client_compute_plan(
    client_key: String,
    is_cli: bool,
    plan_id: Option<String>,
) -> Result<PlanRegistry, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    let reg = bind_client_plan(&paths, &client_key, is_cli, plan_id.as_deref())?;
    let key = client_key.trim().to_string();
    if !is_cli {
        if let Some(app_id) = AppId::all().iter().copied().find(|a| a.as_str() == key) {
            let paths_sync = paths.clone();
            let reg_sync = reg.clone();
            let _ = tokio::task::spawn_blocking(move || {
                sync_desktop_adapter_for_plan_binding(&paths_sync, &reg_sync, app_id);
            })
            .await;
        }
    } else {
        let is_bound_3p = plan_id
            .as_deref()
            .and_then(|pid| reg.plans.iter().find(|p| p.id == pid && p.enabled))
            .is_some_and(|p| p.kind == PlanKind::ThirdPartyTokenPlan);
        if is_bound_3p {
            let paths_cli = paths.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if !paths_cli.is_test {
                    let _ = crate::agy_proxy::ensure_gateway_service(&paths_cli);
                }
                if let Some(&cli_id) = crate::cli_tools::CliToolId::all()
                    .iter()
                    .find(|t| t.as_str() == key)
                {
                    let _ = crate::cli_tools::set_cli_tool_mode_for_paths(
                        &paths_cli,
                        cli_id,
                        AppMode::Tako,
                    );
                }
            })
            .await;
        }
    }
    reconcile_gateway_for_plans(paths).await;
    Ok(reg)
}

#[tauri::command]
pub async fn probe_plan_quota(plan_id: String) -> Result<PlanQuotaStatus, String> {
    let paths = AppPaths::detect()?;
    let reg = load_plan_registry(&paths);
    let plan = reg
        .plans
        .into_iter()
        .find(|p| p.id == plan_id.trim())
        .ok_or_else(|| format!("未找到算力套餐: {plan_id}"))?;
    let now_u64 = now_epoch_ms_u64();
    match &plan.quota_tracker {
        QuotaTrackerSpec::HttpProbe { .. } => Ok(probe_http_plan_quota(&paths, &plan).await),
        QuotaTrackerSpec::LocalBudget {
            window,
            max_total_tokens,
            max_requests,
            anchor_epoch_secs,
        } => {
            let plan_id = plan.id.clone();
            let window = *window;
            let max_total_tokens = *max_total_tokens;
            let max_requests = *max_requests;
            let anchor_epoch_secs = *anchor_epoch_secs;
            tokio::task::spawn_blocking(move || {
                compute_local_budget_quota(
                    &paths,
                    &plan_id,
                    window,
                    max_total_tokens,
                    max_requests,
                    anchor_epoch_secs,
                    now_u64 as i64,
                )
            })
            .await
            .map_err(|e| format!("查询本地套餐配额任务失败: {e}"))?
        }
        QuotaTrackerSpec::None => Ok(PlanQuotaStatus {
            plan_id: plan.id,
            mode: "none".to_string(),
            remaining: None,
            total: None,
            used: None,
            remaining_pct: None,
            currency_label: String::new(),
            checked_at_ms: now_u64,
            error: None,
        }),
    }
}

#[tauri::command]
pub async fn get_usage_ledger_summary(
    window_hours: u32,
    plan_filter: Option<String>,
    client_filter: Option<String>,
) -> Result<LedgerSummary, String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || {
        query_usage_summary(
            &paths,
            window_hours,
            plan_filter.as_deref(),
            client_filter.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("查询用量统计任务失败: {e}"))?
}

#[tauri::command]
pub async fn get_usage_recent_events(
    limit: usize,
    offset: Option<usize>,
    plan_filter: Option<String>,
    client_filter: Option<String>,
) -> Result<Vec<UsageEventRecord>, String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || {
        query_recent_events(
            &paths,
            limit,
            offset.unwrap_or(0),
            plan_filter.as_deref(),
            client_filter.as_deref(),
        )
    })
    .await
    .map_err(|e| format!("查询近期用量流水任务失败: {e}"))?
}

#[tauri::command]
pub async fn clear_usage_ledger() -> Result<(), String> {
    let paths = AppPaths::detect()?;
    tokio::task::spawn_blocking(move || clear_ledger_db(&paths))
        .await
        .map_err(|e| format!("清空用量账本任务失败: {e}"))?
}

#[tauri::command]
pub async fn doctor_analyze_plan_doc(
    raw_doc: String,
    explicit_api_key: Option<String>,
    run_live_probe: Option<bool>,
) -> Result<ProposedPlanDraft, String> {
    let paths = AppPaths::detect()?;
    analyze_and_probe_third_party_doc(
        &paths,
        &raw_doc,
        explicit_api_key.as_deref(),
        run_live_probe.unwrap_or(true),
        false,
    )
    .await
}

#[tauri::command]
pub fn doctor_diagnose_clients() -> Result<Vec<ClientHealthFinding>, String> {
    let paths = AppPaths::detect()?;
    Ok(diagnose_local_clients(&paths))
}

#[tauri::command]
pub fn doctor_repair_client_config(target_path: String) -> Result<DoctorUndoReceipt, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    apply_declarative_client_repair(&paths, &PathBuf::from(target_path))
}

#[tauri::command]
pub fn doctor_list_undo_snapshots() -> Result<Vec<DoctorUndoReceipt>, String> {
    let paths = AppPaths::detect()?;
    Ok(list_doctor_undo_snapshots(&paths))
}

#[tauri::command]
pub fn doctor_undo_repair(snapshot_id: String) -> Result<(), String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    undo_doctor_repair(&paths, &snapshot_id)
}

#[tauri::command]
pub async fn doctor_chat_turn(input: DoctorChatTurnInput) -> Result<DoctorChatReply, String> {
    let _tx_guard = input.allow_auto_fix.then(SwitchTxGuard::acquire);
    let paths = AppPaths::detect()?;
    run_doctor_chat_turn(&paths, input).await
}

#[tauri::command]
pub fn list_dynamic_packs() -> Result<Vec<PackStatusSnapshot>, String> {
    let paths = AppPaths::detect()?;
    Ok(list_packs_status(&paths))
}

#[tauri::command]
pub fn enable_dynamic_pack(pack_id: PackId) -> Result<PackStatusSnapshot, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    enable_pack(&paths, pack_id)
}

#[tauri::command]
pub fn uninstall_dynamic_pack(pack_id: PackId) -> Result<PackStatusSnapshot, String> {
    let _tx_guard = SwitchTxGuard::acquire();
    let paths = AppPaths::detect()?;
    uninstall_pack(&paths, pack_id)
}

#[tauri::command]
pub fn get_kernel_hotswap_status() -> Result<KernelHotSwapStatus, String> {
    let paths = AppPaths::detect()?;
    Ok(build_kernel_hotswap_status(&paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel_hotswap::{write_kernel_slot_state, KernelSlotState};
    use std::path::PathBuf;

    #[test]
    fn kernel_hotswap_status_reflects_idle_and_staged_states() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let init = build_kernel_hotswap_status(&paths);
        assert_eq!(init.stage, "idle");
        assert_eq!(init.active_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(init.rollback_count, 0);

        write_kernel_slot_state(
            &paths,
            &KernelSlotState::Staged {
                target_version: "2.5.0".into(),
                staged_path: PathBuf::from("/tmp/staged"),
                sha256: "a".repeat(64),
                staged_at_ms: 1234,
            },
        )
        .unwrap();
        let staged = build_kernel_hotswap_status(&paths);
        assert_eq!(staged.stage, "staged");
        assert_eq!(staged.staged_version.as_deref(), Some("2.5.0"));
    }
}
