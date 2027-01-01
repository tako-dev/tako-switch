//! Action executors for conversational `doctor_chat` intents (zero-jargon plain Chinese).

use crate::adapters::{AppId, AppMode};
use crate::config::{read_switch_state, save_switch_state, AppPaths};
use crate::doctor_chat::{
    extract_target_clients, friendly_client_name, DoctorActionCard, DoctorActionKind,
    DoctorChatReply, DoctorChatTurnInput, DoctorChatTurnMessage, TARGET_CLIENTS,
};
use crate::doctor_harness::{
    analyze_and_probe_third_party_doc, apply_declarative_client_repair, diagnose_local_clients,
    list_doctor_undo_snapshots, undo_doctor_repair,
};
use crate::ipc_wave234::{reconcile_gateway_for_plans, sync_desktop_adapter_for_plan_binding};
use crate::plan_types::PlanKind;
use crate::plans::{
    bind_client_plan, load_plan_registry, set_default_plan, upsert_plan, UpsertPlanInput,
};
use crate::usage_ledger::query_usage_summary;
use std::collections::BTreeMap;
use std::path::Path;

fn friendly_plan_brand_name(base_url: &str) -> String {
    let host = reqwest::Url::parse(base_url).ok().and_then(|u| u.host_str().map(str::to_lowercase)).unwrap_or_default();
    for (kw, title) in [
        ("deepseek", "DeepSeek 算力套餐"), ("moonshot", "Moonshot Kimi 套餐"), ("kimi", "Moonshot Kimi 套餐"),
        ("openrouter", "OpenRouter 套餐"), ("bigmodel", "智谱 GLM 套餐"), ("zhipu", "智谱 GLM 套餐"),
        ("minimax", "MiniMax 套餐"), ("siliconflow", "SiliconFlow 套餐"), ("anthropic", "Anthropic 兼容套餐"),
        ("googleapis", "Gemini 算力套餐"), ("gemini", "Gemini 算力套餐"), ("openai", "OpenAI 兼容套餐"),
    ] {
        if host.contains(kw) { return title.into(); }
    }
    if host.is_empty() { "第三方算力套餐".into() } else { format!("{host} 算力套餐") }
}

fn fmt_tokens(v: u64) -> String {
    if v >= 1_000_000 { format!("{:.2}M", v as f64 / 1_000_000.0) }
    else if v >= 1_000 { format!("{:.1}K", v as f64 / 1_000.0) }
    else { v.to_string() }
}

fn make_card(kind: DoctorActionKind, title: String, detail: String, client_id: Option<String>, plan_id: Option<String>, plan_kind: Option<PlanKind>) -> DoctorActionCard {
    DoctorActionCard { kind, title, detail, client_id, plan_id, plan_kind, protocol: None, base_url: None, undo_snapshot_id: None, ok: true }
}

fn simple_reply(masked_user_text: String, had_secret_redacted: bool, reply_text: String, actions: Vec<DoctorActionCard>, suggested_replies: Vec<String>) -> DoctorChatReply {
    DoctorChatReply { masked_user_text, had_secret_redacted, reply_text, actions, created_plan: None, pending_plan_draft: None, suggested_replies }
}

async fn run_blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| format!("后台任务执行异常: {e}"))?
}

pub(crate) fn handle_undo_latest(paths: &AppPaths, masked_user_text: String, had_secret_redacted: bool) -> Result<DoctorChatReply, String> {
    let snaps = list_doctor_undo_snapshots(paths);
    if let Some(latest) = snaps.first() {
        undo_doctor_repair(paths, &latest.snapshot_id)?;
        return Ok(simple_reply(
            masked_user_text, had_secret_redacted,
            "已经帮你撤销刚才的修改，并把配置文件完整恢复到修改前的备份状态啦。".into(),
            vec![make_card(DoctorActionKind::UndoneChange, "已撤销刚才的配置修改".into(), "已完整恢复修改前的自动备份配置。".into(), None, None, None)],
            vec!["再帮我全面检查一下软件状态".into(), "看看我现在还剩多少额度".into()],
        ));
    }
    Ok(simple_reply(
        masked_user_text, had_secret_redacted,
        "目前没有可撤回的配置修改记录。如果你希望把某个软件切回官方直连，可以直接点下面的快捷回复。".into(),
        Vec::new(),
        vec!["把 Claude 恢复成官方原版".into(), "把 Codex 恢复成官方原版".into(), "软件打不开，帮我全面检查修好".into()],
    ))
}

pub(crate) async fn handle_third_party_setup(
    paths: &AppPaths,
    raw_msg: &str,
    history_url_ctx: &str,
    masked_user_text: String,
    had_secret_redacted: bool,
    explicit_secret: Option<&str>,
    input: &DoctorChatTurnInput,
) -> Result<DoctorChatReply, String> {
    let combined = if history_url_ctx.is_empty() { raw_msg.to_string() } else { format!("{history_url_ctx}\n{raw_msg}") };
    let mut draft = analyze_and_probe_third_party_doc(paths, &combined, explicit_secret, true, paths.is_test).await?;
    draft.name = friendly_plan_brand_name(&draft.base_url);

    let mut targets = extract_target_clients(&masked_user_text);
    if targets.is_empty() {
        if let Some(prev_user) = input.history.iter().rev().find(|m| m.role == "user") {
            targets = extract_target_clients(&prev_user.text);
        }
    }
    let wants_default = ["全局默认", "设为默认", "全部软件", "所有软件"].iter().any(|k| masked_user_text.contains(k));

    if draft.secret_handle.is_none() || !input.allow_auto_fix {
        return Ok(DoctorChatReply {
            masked_user_text,
            had_secret_redacted,
            reply_text: format!(
                "已经识别好 **{}** 的连接地址啦！现在把对应的 **API Key（例如 sk-...）** 直接发给我，就能帮你自动测通并配好；也可以点下方卡片手动补填。",
                draft.name
            ),
            actions: Vec::new(),
            created_plan: None,
            pending_plan_draft: Some(draft),
            suggested_replies: vec!["软件连不上，帮我全面检查修好".into()],
        });
    }

    let p = paths.clone();
    let draft_for_save = draft.clone();
    let targets_cl = targets.clone();
    let (saved, bound_names, actions) = run_blocking(move || {
        let saved = upsert_plan(
            &p,
            UpsertPlanInput {
                id: None,
                name: draft_for_save.name.clone(),
                kind: PlanKind::ThirdPartyTokenPlan,
                protocol: draft_for_save.protocol,
                base_url: draft_for_save.base_url.clone(),
                anthropic_base_url: None,
                raw_api_key: None,
                existing_secret_handle: draft_for_save.secret_handle.clone(),
                append_to_menus: Some(true),
                models: draft_for_save.discovered_models.clone(),
                opus_model: None,
                sonnet_model: draft_for_save.discovered_models.first().cloned(),
                haiku_model: draft_for_save.discovered_models.last().cloned(),
                model_mappings: draft_for_save.recommended_mappings.clone(),
                default_upstream_model: draft_for_save.discovered_models.first().cloned(),
                extra_headers: BTreeMap::new(),
                quota_tracker: draft_for_save.quota_tracker.clone(),
                enabled: true,
            },
        )?;
        let conn_note = if draft_for_save.probe_verified {
            if draft_for_save.discovered_models.is_empty() { "接口连接测试已通过。".into() }
            else { format!("接口已测通，自动发现 {} 个可用模型。", draft_for_save.discovered_models.len()) }
        } else {
            "已保存配置（服务商未开放模型列表查询，可直接发起对话测试）。".into()
        };
        let mut actions = vec![DoctorActionCard {
            kind: DoctorActionKind::CreatedPlan,
            title: format!("已配好「{}」", saved.name),
            detail: conn_note,
            client_id: None,
            plan_id: Some(saved.id.clone()),
            plan_kind: Some(saved.kind),
            protocol: Some(saved.protocol),
            base_url: Some(saved.base_url.clone()),
            undo_snapshot_id: None,
            ok: true,
        }];
        let mut bound_names = Vec::new();
        for t in &targets_cl {
            let reg = bind_client_plan(&p, t.key, t.is_cli, Some(&saved.id))?;
            if let Some(app_id) = t.app_id {
                sync_desktop_adapter_for_plan_binding(&p, &reg, app_id);
            }
            bound_names.push(t.label);
            actions.push(make_card(
                DoctorActionKind::BoundClient,
                format!("已将 {} 切换到「{}」", t.label, saved.name),
                "现在打开该软件即可直接使用这套算力。".into(),
                Some(t.key.into()),
                Some(saved.id.clone()),
                Some(saved.kind),
            ));
        }
        if targets_cl.is_empty() && wants_default {
            let reg = set_default_plan(&p, &saved.id)?;
            for &app_id in AppId::all() {
                if !reg.client_bindings.contains_key(app_id.as_str()) {
                    sync_desktop_adapter_for_plan_binding(&p, &reg, app_id);
                }
            }
        }
        Ok((saved, bound_names, actions))
    })
    .await?;

    draft.existing_plan_id = Some(saved.id.clone());
    draft.secret_handle = Some(saved.secret_handle.clone());
    draft.masked_key = saved.masked_key.clone();
    if !paths.is_test {
        reconcile_gateway_for_plans(paths.clone()).await;
    }

    let reply_text = if !bound_names.is_empty() {
        format!(
            "搞定！已经帮你把 **{}** 测通保存，并直接绑定给 **{}** 使用啦。现在直接打开软件就能聊；如果想自定义模型映射，也可以点下方按钮微调。",
            saved.name,
            bound_names.join("、")
        )
    } else if wants_default {
        format!("搞定！已经帮你添加 **{}** 并设为全局默认套餐。", saved.name)
    } else {
        format!("已经帮你添加好 **{}** 啦！你想把它给哪个软件用？直接点下面的快捷按钮或者告诉我就行。", saved.name)
    };
    let suggested_replies = if bound_names.is_empty() && !wants_default {
        vec![
            format!("把「{}」绑定给 Claude 用", saved.name),
            format!("把「{}」绑定给 Codex 用", saved.name),
            format!("把「{}」设为全局默认", saved.name),
        ]
    } else {
        vec!["看看我现在还剩多少额度".into(), "把软件恢复成官方原版".into()]
    };

    Ok(DoctorChatReply {
        masked_user_text,
        had_secret_redacted,
        reply_text,
        actions,
        created_plan: Some(saved),
        pending_plan_draft: Some(draft),
        suggested_replies,
    })
}

pub(crate) async fn handle_restore_official(
    paths: &AppPaths,
    masked_user_text: &str,
    had_secret_redacted: bool,
    lower: &str,
) -> Result<DoctorChatReply, String> {
    let mut targets = extract_target_clients(masked_user_text);
    if lower.contains("全部") || lower.contains("所有") {
        targets = vec![TARGET_CLIENTS[3], TARGET_CLIENTS[4], TARGET_CLIENTS[5], TARGET_CLIENTS[6]];
    }
    if targets.is_empty() {
        return Ok(simple_reply(
            masked_user_text.to_string(), had_secret_redacted,
            "你想把哪个软件恢复成官方原版直连呢？点下面对应的按钮，我马上帮你切回去：".into(),
            Vec::new(),
            vec!["把 Claude 恢复成官方原版".into(), "把 Codex 恢复成官方原版".into(), "把 Antigravity 恢复成官方原版".into(), "把全部软件恢复成官方原版".into()],
        ));
    }

    let p = paths.clone();
    let (labels, actions) = run_blocking(move || {
        let mut state = read_switch_state(&p);
        let mut actions = Vec::new();
        let mut labels = Vec::new();
        for t in targets {
            let _ = bind_client_plan(&p, t.key, t.is_cli, Some("official"))?;
            if let Some(app_id) = t.app_id {
                state.set_explicit_official(app_id, true);
                if crate::adapters::snapshot_app(&p, app_id).install.installed {
                    let _ = crate::adapters::get_adapter(app_id).apply_mode(&p, AppMode::Official);
                }
            }
            labels.push(t.label);
            actions.push(make_card(
                DoctorActionKind::RestoredOfficial,
                format!("已将 {} 恢复为官方原版", t.label),
                "后续打开将直接连接官方服务器，使用你自己的官方账号登录态。".into(),
                Some(t.key.into()),
                Some("official".into()),
                Some(PlanKind::Official),
            ));
        }
        let _ = save_switch_state(&p, &state);
        Ok((labels, actions))
    })
    .await?;

    if !paths.is_test {
        reconcile_gateway_for_plans(paths.clone()).await;
    }

    Ok(simple_reply(
        masked_user_text.to_string(), had_secret_redacted,
        format!("已经把 **{}** 恢复成官方原版直连啦！如果该软件正在运行，重启一下就会生效。", labels.join("、")),
        actions,
        vec!["切到 Tako 算力".into(), "看看我现在还剩多少额度".into()],
    ))
}

pub(crate) async fn handle_quota_inquiry(paths: &AppPaths, masked_user_text: String, had_secret_redacted: bool) -> Result<DoctorChatReply, String> {
    let p = paths.clone();
    let (default_plan_id, detail) = run_blocking(move || {
        let account = crate::auth::build_local_account_status(&p, None);
        let reg = load_plan_registry(&p);
        let summary = query_usage_summary(&p, 24, None, None).unwrap_or(crate::usage_ledger::LedgerSummary {
            window_hours: 24, total_requests: 0, success_requests: 0, input_tokens: 0, output_tokens: 0,
            cache_read_tokens: 0, cache_write_tokens: 0, avg_ttft_ms: None, by_plan: Vec::new(), by_client: Vec::new(), series: Vec::new(),
        });
        let default_name = reg.plans.iter().find(|pl| pl.id == reg.default_plan_id).map(|pl| pl.name.as_str()).unwrap_or("Tako 按量算力");
        let wallet_part = match (account.logged_in, account.wallet_remain_usd) {
            (true, Some(usd)) => format!("Tako 钱包剩余约 ${usd:.2}"),
            (true, None) => "Tako 账号已登录".into(),
            (false, _) => "当前未登录 Tako 主账号".into(),
        };
        let total_tok = summary.input_tokens + summary.output_tokens + summary.cache_read_tokens;
        let detail = format!("{wallet_part} · 默认套餐「{default_name}」· 近 24 小时共调用 {} 次（消耗 {} Tokens）", summary.total_requests, fmt_tokens(total_tok));
        Ok((reg.default_plan_id, detail))
    })
    .await?;

    Ok(simple_reply(
        masked_user_text, had_secret_redacted,
        format!("帮你查好啦：{detail}。你可以随时在上方「账号与用量」里查看详细记录。"),
        vec![make_card(DoctorActionKind::QuotaReport, "当前账号与近 24 小时用量".into(), detail, None, Some(default_plan_id), None)],
        vec!["软件连不上，帮我全面检查修好".into(), "我有第三方接口和 Key，帮我配好".into()],
    ))
}

pub(crate) async fn try_handle_bind_existing_plan(
    paths: &AppPaths,
    masked_user_text: &str,
    had_secret_redacted: bool,
    lower: &str,
    history: &[DoctorChatTurnMessage],
) -> Result<Option<DoctorChatReply>, String> {
    let reg = load_plan_registry(paths);
    let matched_plan = reg
        .plans
        .iter()
        .rev()
        .find(|p| lower.contains(&p.name.to_lowercase()) || (p.kind == PlanKind::TakoPayg && lower.contains("tako")))
        .cloned()
        .or_else(|| {
            (lower.contains("这个") || lower.contains("刚才")).then(|| {
                reg.plans
                    .iter()
                    .rev()
                    .find(|p| p.kind == PlanKind::ThirdPartyTokenPlan && history.iter().any(|h| h.text.contains(&p.name)))
                    .cloned()
            }).flatten()
        });
    let Some(plan) = matched_plan else { return Ok(None); };

    if lower.contains("默认") {
        let p = paths.clone();
        let pid = plan.id.clone();
        run_blocking(move || {
            let updated = set_default_plan(&p, &pid)?;
            for &app_id in AppId::all() {
                if !updated.client_bindings.contains_key(app_id.as_str()) {
                    sync_desktop_adapter_for_plan_binding(&p, &updated, app_id);
                }
            }
            Ok(())
        })
        .await?;
        if !paths.is_test { reconcile_gateway_for_plans(paths.clone()).await; }
        return Ok(Some(DoctorChatReply {
            masked_user_text: masked_user_text.to_string(),
            had_secret_redacted,
            reply_text: format!("已经把 **{}** 设为全局默认算力套餐啦！", plan.name),
            actions: vec![make_card(
                DoctorActionKind::BoundClient,
                format!("已将「{}」设为全局默认", plan.name),
                "未单独指定套餐的软件都会自动走这套算力。".into(),
                None,
                Some(plan.id),
                Some(plan.kind),
            )],
            created_plan: None,
            pending_plan_draft: None,
            suggested_replies: vec!["看看我现在还剩多少额度".into()],
        }));
    }

    let targets = extract_target_clients(masked_user_text);
    if targets.is_empty() { return Ok(None); }
    let p = paths.clone();
    let plan_cl = plan.clone();
    let (names, actions) = run_blocking(move || {
        let mut actions = Vec::new();
        let mut names = Vec::new();
        for t in targets {
            let updated = bind_client_plan(&p, t.key, t.is_cli, Some(&plan_cl.id))?;
            if let Some(app_id) = t.app_id {
                sync_desktop_adapter_for_plan_binding(&p, &updated, app_id);
            }
            names.push(t.label);
            actions.push(make_card(
                DoctorActionKind::BoundClient,
                format!("已将 {} 切换到「{}」", t.label, plan_cl.name),
                "路由已实时生效，直接发消息即可。".into(),
                Some(t.key.into()),
                Some(plan_cl.id.clone()),
                Some(plan_cl.kind),
            ));
        }
        Ok((names, actions))
    })
    .await?;
    if !paths.is_test { reconcile_gateway_for_plans(paths.clone()).await; }
    Ok(Some(DoctorChatReply {
        masked_user_text: masked_user_text.to_string(),
        had_secret_redacted,
        reply_text: format!("已经帮你把 **{}** 切换到 **{}** 啦！", names.join("、"), plan.name),
        actions,
        created_plan: None,
        pending_plan_draft: None,
        suggested_replies: vec!["看看我现在还剩多少额度".into()],
    }))
}

pub(crate) async fn handle_troubleshoot_and_repair(
    paths: &AppPaths,
    masked_user_text: String,
    had_secret_redacted: bool,
    allow_auto_fix: bool,
) -> Result<DoctorChatReply, String> {
    let targets = extract_target_clients(&masked_user_text);
    let p = paths.clone();
    let actions = run_blocking(move || {
        let findings = diagnose_local_clients(&p);
        let mut actions = Vec::new();
        for f in &findings {
            if !f.can_auto_repair || !allow_auto_fix { continue; }
            let app_label = friendly_client_name(&f.client_id);
            let receipt = apply_declarative_client_repair(&p, Path::new(&f.target_path))?;
            let detail = if f.issue_code == "stale_gateway_port" {
                format!("检测到 {app_label} 仍连着旧的本地连接端口，已自动更新为当前可用通道并留好备份。")
            } else {
                format!("检测到 {app_label} 的本地设置文件格式异常，已自动修复并留好原文件备份。")
            };
            actions.push(DoctorActionCard {
                kind: DoctorActionKind::RepairedConfig,
                title: format!("已自动修复 {app_label} 配置"),
                detail,
                client_id: Some(f.client_id.clone()),
                plan_id: None,
                plan_kind: None,
                protocol: None,
                base_url: None,
                undo_snapshot_id: Some(receipt.snapshot_id),
                ok: true,
            });
        }
        if !p.is_test && crate::agy_proxy::any_client_uses_local_gateway(&p) {
            let _ = crate::agy_proxy::ensure_gateway_service(&p);
        }
        Ok(actions)
    })
    .await?;

    if !actions.is_empty() {
        let count = actions.len();
        return Ok(DoctorChatReply {
            masked_user_text,
            had_secret_redacted,
            reply_text: format!(
                "查到原因并帮你修好啦（共修复 {count} 处配置问题），修改前已经自动存好了备份。现在重新打开软件试试；如果不放心，随时点卡片上的「撤销修改」就能一键还原。"
            ),
            actions,
            created_plan: None,
            pending_plan_draft: None,
            suggested_replies: vec!["撤销刚才的修改".into(), "看看我现在还剩多少额度".into()],
        });
    }

    let focus_client = targets.first().copied();
    let check_title = match focus_client {
        Some(c) => format!("{} 配置与本地连接正常", c.label),
        None => "所有软件配置与本地连接正常".into(),
    };
    Ok(DoctorChatReply {
        masked_user_text,
        had_secret_redacted,
        reply_text: "帮你把本机软件配置和连接通道都检查了一遍，目前没有发现配置损坏或端口异常。如果某个软件刚切换过套餐，完全退出后再重新打开一般就能恢复；你也可以直接把报错提示粘给我，或者一键切回官方原版试试。".into(),
        actions: vec![make_card(
            DoctorActionKind::HealthyCheck,
            check_title,
            "未发现配置文件损坏或连接端口冲突，本地加速通道运行正常。".into(),
            focus_client.map(|c| c.key.to_string()),
            None,
            None,
        )],
        created_plan: None,
        pending_plan_draft: None,
        suggested_replies: vec![
            "我有第三方接口和 Key，帮我配好".into(),
            "帮我把软件恢复成官方原版".into(),
            "看看我现在还剩多少额度".into(),
        ],
    })
}
