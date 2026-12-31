//! Conversational, zero-jargon natural-language troubleshooting & 1-sentence 3rd-party Plan setup.
//!
//! Types, target-client entity recognizer, top-level intent dispatcher, and unit tests live here;
//! individual action handlers live in `doctor_chat_handlers.rs`.

use crate::adapters::AppId;
use crate::config::AppPaths;
use crate::doctor_chat_handlers::{
    handle_quota_inquiry, handle_restore_official, handle_third_party_setup,
    handle_troubleshoot_and_repair, handle_undo_latest, try_handle_bind_existing_plan,
};
use crate::doctor_harness::{extract_urls, mask_secrets_for_display, ProposedPlanDraft};
use crate::plan_types::{ComputePlan, PlanKind, ProtocolDialect};
use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorChatTurnMessage {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorChatTurnInput {
    pub user_message: String,
    #[serde(default)]
    pub history: Vec<DoctorChatTurnMessage>,
    #[serde(default = "default_true")]
    pub allow_auto_fix: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorActionKind {
    RepairedConfig,
    RestartedGateway,
    HealthyCheck,
    CreatedPlan,
    BoundClient,
    RestoredOfficial,
    QuotaReport,
    UndoneChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorActionCard {
    pub kind: DoctorActionKind,
    pub title: String,
    pub detail: String,
    pub client_id: Option<String>,
    pub plan_id: Option<String>,
    pub plan_kind: Option<PlanKind>,
    pub protocol: Option<ProtocolDialect>,
    pub base_url: Option<String>,
    pub undo_snapshot_id: Option<String>,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorChatReply {
    pub masked_user_text: String,
    pub had_secret_redacted: bool,
    pub reply_text: String,
    pub actions: Vec<DoctorActionCard>,
    pub created_plan: Option<ComputePlan>,
    pub pending_plan_draft: Option<ProposedPlanDraft>,
    pub suggested_replies: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TargetClient {
    pub key: &'static str,
    pub label: &'static str,
    pub is_cli: bool,
    pub app_id: Option<AppId>,
}

pub(crate) const TARGET_CLIENTS: [TargetClient; 7] = [
    TargetClient { key: "claude-cli", label: "Claude Code CLI", is_cli: true, app_id: None },
    TargetClient { key: "codex-cli", label: "Codex CLI", is_cli: true, app_id: None },
    TargetClient { key: "agy-cli", label: "AGY CLI", is_cli: true, app_id: None },
    TargetClient { key: "claude", label: "Claude Desktop", is_cli: false, app_id: Some(AppId::Claude) },
    TargetClient { key: "codex", label: "Codex", is_cli: false, app_id: Some(AppId::Codex) },
    TargetClient { key: "antigravity", label: "Antigravity", is_cli: false, app_id: Some(AppId::Antigravity) },
    TargetClient { key: "workbuddy", label: "WorkBuddy", is_cli: false, app_id: Some(AppId::WorkBuddy) },
];

pub(crate) fn extract_target_clients(text: &str) -> Vec<TargetClient> {
    let l = text.to_lowercase();
    let mut out = Vec::new();
    if l.contains("claude cli") || l.contains("claude-cli") || l.contains("claude code") {
        out.push(TARGET_CLIENTS[0]);
    }
    if l.contains("codex cli") || l.contains("codex-cli") {
        out.push(TARGET_CLIENTS[1]);
    }
    if l.contains("agy cli") || l.contains("agy-cli") {
        out.push(TARGET_CLIENTS[2]);
    }
    let stripped = l
        .replace("claude cli", "")
        .replace("claude-cli", "")
        .replace("claude code", "")
        .replace("codex cli", "")
        .replace("codex-cli", "")
        .replace("agy cli", "")
        .replace("agy-cli", "");
    if stripped.contains("claude") {
        out.push(TARGET_CLIENTS[3]);
    }
    if stripped.contains("codex") {
        out.push(TARGET_CLIENTS[4]);
    }
    if stripped.contains("antigravity")
        || stripped.contains("反重力")
        || stripped
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "agy")
    {
        out.push(TARGET_CLIENTS[5]);
    }
    if stripped.contains("workbuddy") {
        out.push(TARGET_CLIENTS[6]);
    }
    out
}

pub(crate) fn friendly_client_name(client_id: &str) -> &'static str {
    TARGET_CLIENTS
        .iter()
        .find(|c| c.key == client_id)
        .map(|c| c.label)
        .unwrap_or("本地客户端")
}

pub async fn run_doctor_chat_turn(
    paths: &AppPaths,
    input: DoctorChatTurnInput,
) -> Result<DoctorChatReply, String> {
    let raw_msg = input.user_message.trim();
    if raw_msg.is_empty() {
        return Err("请输入你想处理的问题，或直接粘贴第三方地址与密钥".into());
    }
    let (masked_user_text, matched_secrets) = mask_secrets_for_display(raw_msg);
    let had_secret_redacted = !matched_secrets.is_empty();
    let lower = masked_user_text.to_lowercase();

    // 1. Undo / Rollback intent
    if ["撤销", "撤回", "回滚", "恢复刚才", "还原刚才"]
        .iter()
        .any(|k| lower.contains(k))
        && !lower.contains("官方")
    {
        return handle_undo_latest(paths, masked_user_text, had_secret_redacted);
    }

    // 2. 3rd-party URL / API Key one-sentence setup (including 2-turn URL -> Key)
    let mut urls = extract_urls(raw_msg, paths.is_test);
    let mut history_url_ctx = String::new();
    if urls.is_empty() && had_secret_redacted {
        for prev in input.history.iter().rev() {
            let prev_urls = extract_urls(&prev.text, paths.is_test);
            if !prev_urls.is_empty() {
                urls = prev_urls;
                history_url_ctx = prev.text.clone();
                break;
            }
        }
    }
    if !urls.is_empty() {
        return handle_third_party_setup(
            paths,
            raw_msg,
            &history_url_ctx,
            masked_user_text,
            had_secret_redacted,
            matched_secrets.first().map(String::as_str),
            &input,
        )
        .await;
    }
    if ["第三方", "配号", "导入 key", "导入key", "配置 key", "自己的 key", "自己的key"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return Ok(DoctorChatReply {
            masked_user_text,
            had_secret_redacted,
            reply_text: "没问题！直接把服务商给你的 **接口地址（https://...）** 和 **密钥（如 sk-...）** 一起发在对话框里就行，也可以顺带说一句「给 Claude 用」或「给 Codex 用」，我会自动测通并一步配好。".into(),
            actions: Vec::new(),
            created_plan: None,
            pending_plan_draft: None,
            suggested_replies: vec![
                "看看我现在还剩多少额度".into(),
                "软件连不上，帮我全面检查修好".into(),
            ],
        });
    }

    // 3. Restore software to Official mode
    if ["官方原版", "恢复成官方", "恢复官方", "切回官方", "直连官方", "还原成官方", "用回官方"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return handle_restore_official(paths, &masked_user_text, had_secret_redacted, &lower).await;
    }

    // 4. Quota / Balance / Today's usage
    if ["额度", "余额", "还剩", "用量", "用了多少", "账本", "花费", "积分"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return handle_quota_inquiry(paths, masked_user_text, had_secret_redacted).await;
    }

    // 5. Switch / Bind client to existing plan
    if ["切到", "切换到", "绑定给", "绑定到", "设为全局默认", "设为默认"]
        .iter()
        .any(|k| lower.contains(k))
    {
        if let Some(reply) = try_handle_bind_existing_plan(
            paths,
            &masked_user_text,
            had_secret_redacted,
            &lower,
            &input.history,
        )
        .await?
        {
            return Ok(reply);
        }
    }

    // 6. Default: Friendly Troubleshooting & Auto-Repair
    handle_troubleshoot_and_repair(paths, masked_user_text, had_secret_redacted, input.allow_auto_fix)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plans::load_plan_registry;
    use std::fs;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const FORBIDDEN_JARGON: [&str; 7] = [
        "InspectDocSnippet",
        "Rust 句柄",
        "SSRF",
        "同源只读",
        "corrupted_json",
        "corrupted_toml",
        "stale_gateway_port",
    ];

    fn assert_zero_jargon_and_no_secret(reply: &DoctorChatReply, secret: Option<&str>) {
        let json = serde_json::to_string(reply).unwrap();
        if let Some(s) = secret {
            assert!(!json.contains(s), "raw secret leaked in DoctorChatReply: {json}");
        }
        for bad in FORBIDDEN_JARGON {
            assert!(!reply.reply_text.contains(bad), "jargon {bad} in reply_text");
            for a in &reply.actions {
                assert!(
                    !a.title.contains(bad) && !a.detail.contains(bad),
                    "jargon {bad} in action"
                );
            }
        }
    }

    #[tokio::test]
    async fn natural_language_repair_and_conversational_undo() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.claude_3p_dir).unwrap();
        let cfg = paths.claude_3p_dir.join("settings.json");
        let broken = b"{ broken_json: [1, 2";
        fs::write(&cfg, broken).unwrap();

        let rep = run_doctor_chat_turn(
            &paths,
            DoctorChatTurnInput {
                user_message: "Claude 打不开帮我看看".into(),
                history: Vec::new(),
                allow_auto_fix: true,
            },
        )
        .await
        .unwrap();
        assert_zero_jargon_and_no_secret(&rep, None);
        assert_eq!(rep.actions.len(), 1);
        assert_eq!(rep.actions[0].kind, DoctorActionKind::RepairedConfig);
        assert!(rep.actions[0].undo_snapshot_id.is_some());
        assert!(serde_json::from_slice::<serde_json::Value>(&fs::read(&cfg).unwrap()).is_ok());

        let undo_rep = run_doctor_chat_turn(
            &paths,
            DoctorChatTurnInput {
                user_message: "撤销刚才的修改".into(),
                history: Vec::new(),
                allow_auto_fix: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(undo_rep.actions[0].kind, DoctorActionKind::UndoneChange);
        assert_eq!(fs::read(&cfg).unwrap(), broken);
    }

    #[tokio::test]
    async fn one_sentence_third_party_setup_masks_secret_and_binds_client() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"data":[{"id":"kimi-k2-turbo"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let raw_key = "sk-ms-1122334455664321";
        let rep = run_doctor_chat_turn(
            &paths,
            DoctorChatTurnInput {
                user_message: format!("帮我把这个配给 Claude 用 http://{addr}/v1 {raw_key}"),
                history: Vec::new(),
                allow_auto_fix: true,
            },
        )
        .await
        .unwrap();
        srv.await.unwrap();

        assert!(rep.had_secret_redacted);
        assert!(rep.masked_user_text.contains("sk-ms-•••4321"));
        assert_zero_jargon_and_no_secret(&rep, Some(raw_key));
        let created = rep.created_plan.expect("plan should be auto-created");
        assert_eq!(
            rep.pending_plan_draft
                .as_ref()
                .and_then(|d| d.existing_plan_id.as_deref()),
            Some(created.id.as_str())
        );
        let reg = load_plan_registry(&paths);
        assert_eq!(
            reg.client_bindings.get("claude").map(String::as_str),
            Some(created.id.as_str())
        );
    }

    #[tokio::test]
    async fn restore_official_and_quota_inquiry_speak_plain_chinese() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let off = run_doctor_chat_turn(
            &paths,
            DoctorChatTurnInput {
                user_message: "把 Claude 恢复成官方原版".into(),
                history: Vec::new(),
                allow_auto_fix: true,
            },
        )
        .await
        .unwrap();
        assert_zero_jargon_and_no_secret(&off, None);
        assert_eq!(off.actions[0].kind, DoctorActionKind::RestoredOfficial);
        assert_eq!(
            load_plan_registry(&paths).client_bindings.get("claude").map(String::as_str),
            Some("official")
        );

        let quota = run_doctor_chat_turn(
            &paths,
            DoctorChatTurnInput {
                user_message: "看看我现在还剩多少额度".into(),
                history: Vec::new(),
                allow_auto_fix: true,
            },
        )
        .await
        .unwrap();
        assert_zero_jargon_and_no_secret(&quota, None);
        assert_eq!(quota.actions[0].kind, DoctorActionKind::QuotaReport);
    }
}
