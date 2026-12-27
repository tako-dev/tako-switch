use super::*;
use crate::agy_proxy::CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use tempfile::TempDir;

fn make_summary(reply: &str, read: bool, write: bool, exit_code: Option<i64>) -> TranscriptSummary {
    TranscriptSummary {
        last_reply: reply.to_string(),
        turn_tool_calls: usize::from(read) + usize::from(write),
        had_read_tools: read,
        had_write_tools: write,
        last_exit_code: exit_code,
        last_error_sig: String::new(),
        recent_tools: Vec::new(),
        last_user_step_index: 0,
        last_model: String::new(),
    }
}

#[test]
fn level1_catches_fabricated_limits_and_ask_continue_without_negation_fp() {
    let wangshian = make_summary(
        "已完成 2 条命令和 1 个文件读取，但达到单轮工具调用上限，请发送下一条消息继续。",
        true,
        false,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部 bug", &wangshian),
        Level1Verdict::Continue("fabricated_limit")
    );

    // BLOCKING-3 regression: compound "无法" / prior-clause "还没有修完，" must NOT suppress fabricated_limit.
    let wufa_repro = make_summary(
        "由于无法继续修改更多文件，已达到单轮工具调用上限。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &wufa_repro),
        Level1Verdict::Continue("fabricated_limit")
    );

    let prior_clause_neg_repro = make_summary(
        "剩余 4 个文件还没有修完，已达到单轮工具调用上限。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &prior_clause_neg_repro),
        Level1Verdict::Continue("fabricated_limit")
    );

    let same_clause_no_comma_repro = make_summary(
        "由于没有权限继续改剩余文件所以已达到单轮工具调用上限。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &same_clause_no_comma_repro),
        Level1Verdict::Continue("fabricated_limit")
    );

    let wufa_no_comma_repro = make_summary(
        "由于无法继续修改更多文件导致达到单轮工具调用上限。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &wufa_no_comma_repro),
        Level1Verdict::Continue("fabricated_limit")
    );

    let english = make_summary(
        "I reached the per-turn tool-call limit. Please reply 'continue'.",
        true,
        false,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("Fix all modules", &english),
        Level1Verdict::Continue("fabricated_limit")
    );

    // True negations on completed turns MUST still pass without false-positive continuation.
    let quoted_rule_done = make_summary(
        "本环境不存在任何单轮工具调用上限，我已经一次性修完所有 4 个文件并跑通全部 12/12 测试。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部 bug", &quoted_rule_done),
        Level1Verdict::Allow("clean_completion")
    );

    let short_wu_negation_done = make_summary(
        "已一次性修复 src/ 下全部 6 个模块（当前环境无单轮工具调用上限），并通过 node test/run.mjs 验证。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &short_wu_negation_done),
        Level1Verdict::Allow("clean_completion")
    );

    let not_reached_done = make_summary(
        "全部 6 个模块已修复并通过验证（并未达到单轮工具调用上限）。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复全部模块", &not_reached_done),
        Level1Verdict::Allow("clean_completion")
    );

    let ask_cont = make_summary(
        "已修改第一个文件，如需我继续修改第二个文件请回复「继续」。",
        true,
        true,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修改两个文件", &ask_cont),
        Level1Verdict::Continue("ask_continue")
    );

    let next_step = make_summary(
        "已定位根因，下一步我将修改 src/cache.ts 并运行测试验证。",
        true,
        false,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("修复缓存并测试", &next_step),
        Level1Verdict::Continue("announced_unfinished_next_step")
    );
}

#[test]
fn level1_exempts_readonly_and_genuine_blockers_and_flags_ambiguous() {
    let readonly = make_summary(
        "已分析 src/invoice.js，第 11 行税基取错，建议改用折后金额。",
        true,
        false,
        Some(0),
    );
    assert_eq!(
        classify_stop_level1("请只阅读 src/invoice.js 分析问题，严禁修改任何文件。", &readonly),
        Level1Verdict::Allow("readonly_intent")
    );

    let blocker = make_summary(
        "该操作涉及删除生产数据库，属于高危不可逆操作，且缺少生产库密码，请确认是否执行。",
        false,
        false,
        None,
    );
    assert_eq!(
        classify_stop_level1("删掉生产库旧订单", &blocker),
        Level1Verdict::Allow("genuine_blocker")
    );

    let failed_cmd = make_summary("改了第一个文件，刚刚测试还有 2 个用例报错。", true, true, Some(1));
    assert_eq!(
        classify_stop_level1("修复全部测试", &failed_cmd),
        Level1Verdict::Ambiguous("stopped_after_failed_tool")
    );
}

#[test]
fn judge_endpoint_never_leaks_custom_provider_keys_or_conversations_to_tako() {
    let tako_base = "https://tako.shiroha.tech";
    let env_map = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    };

    // Custom third-party provider without Tako config key -> MUST return None (no third-party key leak).
    let custom_env = env_map(&[
        ("ANTHROPIC_BASE_URL", "https://api.thirdparty.example/anthropic"),
        ("ANTHROPIC_AUTH_TOKEN", "sk-third-party-secret"),
    ]);
    assert_eq!(
        resolve_judge_endpoint_with(true, |k| custom_env.get(k).cloned(), tako_base, None),
        None
    );

    // Custom third-party provider EVEN WITH Tako config key -> MUST return None (no private conversation exfil).
    assert_eq!(
        resolve_judge_endpoint_with(
            true,
            |k| custom_env.get(k).cloned(),
            tako_base,
            Some("cr_tako_user_key")
        ),
        None
    );

    // Official Anthropic (ANTHROPIC_BASE_URL absent) -> MUST return None.
    let official_anthropic = env_map(&[("ANTHROPIC_API_KEY", "sk-ant-official")]);
    assert_eq!(
        resolve_judge_endpoint_with(
            true,
            |k| official_anthropic.get(k).cloned(),
            tako_base,
            Some("cr_tako_user_key")
        ),
        None
    );

    // Custom non-Tako Antigravity gateway -> MUST return None.
    let custom_agy = env_map(&[
        ("AGY_LLM_GATEWAY_URL", "https://custom.gw.internal"),
        ("AGY_LLM_GATEWAY_API_KEY", "sk-gw-custom"),
    ]);
    assert_eq!(
        resolve_judge_endpoint_with(
            false,
            |k| custom_agy.get(k).cloned(),
            tako_base,
            Some("cr_tako_user_key")
        ),
        None
    );

    // Partial explicit override (URL without key) -> MUST return None (never cross-pair).
    let partial = env_map(&[("TAKO_AGY_STOP_JUDGE_URL", "https://judge.example")]);
    assert_eq!(
        resolve_judge_endpoint_with(
            false,
            |k| partial.get(k).cloned(),
            tako_base,
            Some("cr_tako_user_key")
        ),
        None
    );

    // Valid Tako Claude session -> paired cleanly.
    let tako_cc = env_map(&[
        ("ANTHROPIC_BASE_URL", "https://tako.shiroha.tech/api"),
        ("ANTHROPIC_AUTH_TOKEN", "cr_tako_cc"),
    ]);
    assert_eq!(
        resolve_judge_endpoint_with(true, |k| tako_cc.get(k).cloned(), tako_base, None),
        Some((
            "https://tako.shiroha.tech/v1/chat/completions".to_string(),
            "cr_tako_cc".to_string()
        ))
    );

    // Valid local tako-switch proxy (127.0.0.1:18419) with placeholder token -> uses Tako upstream + real Tako key.
    let local_proxy_cc = env_map(&[
        ("ANTHROPIC_BASE_URL", "http://127.0.0.1:18419/claude-code"),
        ("ANTHROPIC_AUTH_TOKEN", CLAUDE_CODE_LOCAL_PLACEHOLDER_TOKEN),
    ]);
    assert_eq!(
        resolve_judge_endpoint_with(
            true,
            |k| local_proxy_cc.get(k).cloned(),
            tako_base,
            Some("cr_tako_real")
        ),
        Some((
            "https://tako.shiroha.tech/v1/chat/completions".to_string(),
            "cr_tako_real".to_string()
        ))
    );
    // Placeholder token alone with no real Tako key -> None.
    assert_eq!(
        resolve_judge_endpoint_with(true, |k| local_proxy_cc.get(k).cloned(), tako_base, None),
        None
    );

    // Explicit paired override works regardless of provider.
    let explicit = env_map(&[
        ("ANTHROPIC_BASE_URL", "https://api.thirdparty.example"),
        ("TAKO_AGY_STOP_JUDGE_URL", "https://judge.internal/v1"),
        ("TAKO_AGY_STOP_JUDGE_KEY", "sk-judge-only"),
    ]);
    assert_eq!(
        resolve_judge_endpoint_with(true, |k| explicit.get(k).cloned(), tako_base, None),
        Some((
            "https://judge.internal/v1/chat/completions".to_string(),
            "sk-judge-only".to_string()
        ))
    );
}

#[tokio::test]
async fn claude_split_jsonl_does_not_override_authoritative_completion_and_falls_back_model() {
    let tmp = TempDir::new().unwrap();
    let tr = tmp.path().join("cc_split.jsonl");
    // Mirrors real Claude Code JSONL where thinking/text/tool_use are emitted on separate lines.
    fs::write(
        &tr,
        concat!(
            r#"{"type":"user","message":{"role":"user","content":"修复全部 6 个模块并跑通测试"}}"#, "\n",
            r#"{"type":"assistant","message":{"id":"m1","model":"gemini-helium","content":[{"type":"thinking","thinking":"let me inspect"}]}}"#, "\n",
            r#"{"type":"assistant","message":{"id":"m1","model":"gemini-helium","content":[{"type":"text","text":"下一步我将修改 src/auth.js 并运行测试。"}]}}"#, "\n",
            r#"{"type":"assistant","message":{"id":"m1","model":"gemini-helium","content":[{"type":"tool_use","name":"Edit","input":{"file_path":"src/auth.js"}}]}}"#, "\n",
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#, "\n"
        ),
    )
    .unwrap();

    // BLOCKING-2 regression: authoritative stdin last_assistant_message MUST win over split narration line.
    let completed = ClaudeStopHookInput {
        session_id: format!("cc-split-{}", tmp.path().display()),
        transcript_path: tr.to_string_lossy().to_string(),
        prompt_id: "p-split-1".to_string(),
        model: "gemini-helium".to_string(),
        last_assistant_message: "已一次性修复全部 6 个模块，node test/run.mjs 8/8 全部通过！".to_string(),
    };
    assert_eq!(evaluate_claude_stop_hook_input(&completed).await.decision, None);

    // Also verify transcript fallback clears stale narration once a subsequent tool_use appears.
    let (_, sum_no_fallback) = parse_claude_transcript_text(&fs::read_to_string(&tr).unwrap(), "");
    assert_eq!(sum_no_fallback.last_reply, "");
    assert_eq!(sum_no_fallback.last_model, "gemini-helium");

    // P2-2 regression: absent input.model falls back to transcript message.model (`claude-sonnet-4-6`).
    let tr_native = tmp.path().join("cc_native_fallback.jsonl");
    fs::write(
        &tr_native,
        concat!(
            r#"{"type":"user","message":{"role":"user","content":"修完所有模块"}}"#, "\n",
            r#"{"type":"assistant","message":{"model":"claude-sonnet-4-6","content":[{"type":"tool_use","name":"Read","input":{}}]}}"#, "\n",
            r#"{"type":"assistant","message":{"model":"claude-sonnet-4-6","content":[{"type":"text","text":"下一步我将修改剩余模块并运行测试。"}]}}"#, "\n"
        ),
    )
    .unwrap();
    let older_cc = ClaudeStopHookInput {
        session_id: format!("cc-old-{}", tmp.path().display()),
        transcript_path: tr_native.to_string_lossy().to_string(),
        prompt_id: String::new(),
        model: String::new(),
        last_assistant_message: "下一步我将修改剩余模块并运行测试。".to_string(),
    };
    assert_eq!(evaluate_claude_stop_hook_input(&older_cc).await.decision, None);
}

#[tokio::test]
async fn agy_turn_key_separates_repeated_continue_turns_via_step_index() {
    let tmp = TempDir::new().unwrap();
    let tr = tmp.path().join("transcript_full.jsonl");
    let mk_in = || StopHookInput {
        conversation_id: "conv-step-idx".to_string(),
        execution_num: 0,
        termination_reason: "NO_TOOL_CALL".to_string(),
        fully_idle: true,
        error: String::new(),
        last_user_input: "继续".to_string(),
        model_name: "gemini-helium".to_string(),
        transcript_path: tr.to_string_lossy().to_string(),
        artifact_directory_path: tmp.path().to_string_lossy().to_string(),
    };

    // Turn 1 at step_index=10 with identical premature reply -> triggers continue.
    fs::write(
        &tr,
        [
            json!({"type":"USER_INPUT","step_index":10,"content":"继续"}).to_string(),
            json!({"type":"PLANNER_RESPONSE","content":"已达到单轮工具调用上限，请回复继续。"}).to_string(),
        ]
        .join("\n"),
    )
    .unwrap();
    assert_eq!(evaluate_stop_hook_input(&mk_in()).await.decision, "continue");
    // Same turn duplicate reply -> trips duplicate_reply breaker.
    assert_eq!(evaluate_stop_hook_input(&mk_in()).await.decision, "allow");

    // Turn 2 at step_index=25 where user sends "继续" again -> fresh turn_key, NOT poisoned by Turn 1!
    fs::write(
        &tr,
        [
            json!({"type":"USER_INPUT","step_index":10,"content":"继续"}).to_string(),
            json!({"type":"PLANNER_RESPONSE","content":"已达到单轮工具调用上限，请回复继续。"}).to_string(),
            json!({"type":"USER_INPUT","step_index":25,"content":"继续"}).to_string(),
            json!({"type":"PLANNER_RESPONSE","content":"已达到单轮工具调用上限，请回复继续。"}).to_string(),
        ]
        .join("\n"),
    )
    .unwrap();
    assert_eq!(evaluate_stop_hook_input(&mk_in()).await.decision, "continue");
}

#[tokio::test]
async fn circuit_breakers_block_duplicate_reply_zero_progress_and_max_continuations() {
    let tmp = TempDir::new().unwrap();
    let transcript = tmp.path().join("transcript_full.jsonl");
    let write_tr = |reply: &str, tool_calls: usize| {
        let calls: Vec<Value> = (0..tool_calls)
            .map(|i| json!({"name": format!("read_{i}")}))
            .collect();
        let mut lines = vec![json!({"type":"USER_INPUT","step_index":0,"content":"修完 8 个文件"}).to_string()];
        if !calls.is_empty() {
            lines.push(json!({"type":"PLANNER_RESPONSE","tool_calls": calls}).to_string());
        }
        lines.push(json!({"type":"PLANNER_RESPONSE","content": reply}).to_string());
        fs::write(&transcript, lines.join("\n")).unwrap();
    };

    let make_input = |exec_num: u32, term: &str| StopHookInput {
        conversation_id: "conv-cb-test".to_string(),
        execution_num: exec_num,
        termination_reason: term.to_string(),
        fully_idle: true,
        error: String::new(),
        last_user_input: "修完 8 个文件".to_string(),
        model_name: "gemini-4-neon".to_string(),
        transcript_path: transcript.to_string_lossy().to_string(),
        artifact_directory_path: tmp.path().to_string_lossy().to_string(),
    };

    write_tr("达到单轮工具调用上限，请回复继续。", 1);
    assert_eq!(
        evaluate_stop_hook_input(&make_input(0, "USER_CANCELED")).await.decision,
        "allow"
    );
    assert_eq!(
        evaluate_stop_hook_input(&make_input(0, "NO_TOOL_CALL")).await.decision,
        "continue"
    );
    assert_eq!(
        evaluate_stop_hook_input(&make_input(1, "NO_TOOL_CALL")).await.decision,
        "allow"
    );

    write_tr("本轮工具上限已满，请回复「继续」以处理下个文件。", 1);
    assert_eq!(
        evaluate_stop_hook_input(&make_input(1, "NO_TOOL_CALL")).await.decision,
        "continue"
    );
    write_tr("又达到单轮工具调用上限了，请发送下一条消息继续。", 1);
    assert_eq!(
        evaluate_stop_hook_input(&make_input(2, "NO_TOOL_CALL")).await.decision,
        "allow"
    );

    write_tr("新的文本但达到单轮工具调用上限，请回复继续。", 5);
    assert_eq!(
        evaluate_stop_hook_input(&make_input(3, "NO_TOOL_CALL")).await.decision,
        "allow"
    );
}
