pub use crate::stop_guard::{
    classify_stop_level1, continuation_reason, evaluate_stop_guard, GuardEvalRequest,
    Level1Verdict, TranscriptSummary,
};
use crate::stop_guard::{contains_any, sha256_prefix};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const TRANSCRIPT_TAIL_MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StopHookInput {
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub execution_num: u32,
    #[serde(default)]
    pub termination_reason: String,
    #[serde(default = "default_true")]
    pub fully_idle: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub last_user_input: String,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub transcript_path: String,
    #[serde(default)]
    pub artifact_directory_path: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct ClaudeStopHookInput {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub transcript_path: String,
    #[serde(default)]
    pub prompt_id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub last_assistant_message: String,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StopHookOutput {
    pub decision: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl StopHookOutput {
    pub fn allow() -> Self {
        Self {
            decision: "allow",
            reason: None,
        }
    }

    pub fn cont(reason: impl Into<String>) -> Self {
        Self {
            decision: "continue",
            reason: Some(reason.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaudeStopHookOutput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ClaudeStopHookOutput {
    pub fn allow() -> Self {
        Self {
            decision: None,
            reason: None,
        }
    }

    pub fn block(reason: impl Into<String>) -> Self {
        Self {
            decision: Some("block"),
            reason: Some(reason.into()),
        }
    }
}

fn read_tail_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let truncated = len > max_bytes;
    if truncated {
        file.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    if truncated {
        text.find('\n')
            .map(|idx| text[idx + 1..].to_string())
            .or(Some(text))
    } else {
        Some(text)
    }
}

fn record_tool_name(summary: &mut TranscriptSummary, raw_name: &str) {
    let name = raw_name.to_ascii_lowercase();
    if contains_any(
        &name,
        &[
            "edit",
            "write",
            "replace",
            "patch",
            "delete",
            "create",
            "multi_replace",
            "notebookedit",
        ],
    ) {
        summary.had_write_tools = true;
    }
    if contains_any(
        &name,
        &["read", "view", "list", "grep", "find", "search", "glob"],
    ) {
        summary.had_read_tools = true;
    }
    if !name.is_empty() {
        summary.recent_tools.push(name);
    }
}

pub fn parse_transcript_text(raw: &str) -> TranscriptSummary {
    let steps: Vec<Value> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .collect();
    let last_user_idx = steps
        .iter()
        .rposition(|st| st.get("type").and_then(Value::as_str) == Some("USER_INPUT"))
        .unwrap_or(0);

    let mut summary = TranscriptSummary::default();
    for st in &steps[last_user_idx..] {
        let stype = st.get("type").and_then(Value::as_str).unwrap_or("");
        if stype == "PLANNER_RESPONSE" {
            if let Some(tcs) = st.get("tool_calls").and_then(Value::as_array) {
                if !tcs.is_empty() {
                    summary.turn_tool_calls += tcs.len();
                    for tc in tcs {
                        record_tool_name(
                            &mut summary,
                            tc.get("name").and_then(Value::as_str).unwrap_or(""),
                        );
                    }
                    continue;
                }
            }
            if let Some(content) = st.get("content").and_then(Value::as_str) {
                if !content.trim().is_empty() {
                    summary.last_reply = content.to_string();
                }
            }
        }
        if let Some(ec) = st.get("exit_code").and_then(Value::as_i64) {
            summary.last_exit_code = Some(ec);
            if ec != 0 {
                let content = st.get("content").and_then(Value::as_str).unwrap_or("");
                let tail: String = content
                    .chars()
                    .rev()
                    .take(160)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                summary.last_error_sig = sha256_prefix(&format!("{ec}:{tail}"), 12);
            } else {
                summary.last_error_sig.clear();
            }
        }
    }
    summary
}

pub fn parse_transcript_file(path: &str) -> TranscriptSummary {
    if path.trim().is_empty() {
        return TranscriptSummary::default();
    }
    read_tail_utf8(Path::new(path), TRANSCRIPT_TAIL_MAX_BYTES)
        .map(|raw| parse_transcript_text(&raw))
        .unwrap_or_default()
}

pub fn parse_claude_transcript_text(raw: &str, fallback_reply: &str) -> (String, TranscriptSummary) {
    let entries: Vec<Value> = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .collect();
    let mut last_user_idx = 0usize;
    let mut last_user_text = String::new();
    for (idx, item) in entries.iter().enumerate() {
        if item.get("type").and_then(Value::as_str) == Some("user") {
            if let Some(content) = item.pointer("/message/content") {
                if let Some(s) = content.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with("Stop hook feedback:") {
                        last_user_idx = idx;
                        last_user_text = s.to_string();
                    }
                } else if let Some(arr) = content.as_array() {
                    let has_tool_result = arr
                        .iter()
                        .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"));
                    if !has_tool_result {
                        let txt: Vec<&str> = arr
                            .iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                            .filter_map(|b| b.get("text").and_then(Value::as_str))
                            .collect();
                        let joined = txt.join("\n");
                        let trimmed = joined.trim();
                        if !trimmed.is_empty() && !trimmed.starts_with("Stop hook feedback:") {
                            last_user_idx = idx;
                            last_user_text = joined;
                        }
                    }
                }
            }
        }
    }

    let mut summary = TranscriptSummary {
        last_reply: fallback_reply.to_string(),
        ..TranscriptSummary::default()
    };
    for item in &entries[last_user_idx..] {
        let etype = item.get("type").and_then(Value::as_str).unwrap_or("");
        if etype == "assistant" {
            if let Some(arr) = item.pointer("/message/content").and_then(Value::as_array) {
                let mut text_parts = Vec::new();
                let mut had_tool_use = false;
                for block in arr {
                    match block.get("type").and_then(Value::as_str).unwrap_or("") {
                        "tool_use" => {
                            had_tool_use = true;
                            summary.turn_tool_calls += 1;
                            record_tool_name(
                                &mut summary,
                                block.get("name").and_then(Value::as_str).unwrap_or(""),
                            );
                        }
                        "text" => {
                            if let Some(t) = block.get("text").and_then(Value::as_str) {
                                if !t.trim().is_empty() {
                                    text_parts.push(t);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if !had_tool_use && !text_parts.is_empty() {
                    summary.last_reply = text_parts.join("\n");
                }
            }
        } else if etype == "user" {
            if let Some(arr) = item.pointer("/message/content").and_then(Value::as_array) {
                for block in arr {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                        let is_err = block
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if is_err {
                            summary.last_exit_code = Some(1);
                            let err_txt = block.get("content").map(Value::to_string).unwrap_or_default();
                            summary.last_error_sig = sha256_prefix(&err_txt, 12);
                        } else {
                            summary.last_exit_code = Some(0);
                            summary.last_error_sig.clear();
                        }
                    }
                }
            }
        }
    }
    (last_user_text, summary)
}

pub async fn evaluate_stop_hook_input(input: &StopHookInput) -> StopHookOutput {
    if input.termination_reason != "NO_TOOL_CALL"
        || !input.fully_idle
        || !input.error.trim().is_empty()
    {
        return StopHookOutput::allow();
    }
    let state_dir = if !input.artifact_directory_path.trim().is_empty() {
        Some(PathBuf::from(&input.artifact_directory_path).join("scratch"))
    } else {
        None
    };
    let req = GuardEvalRequest {
        disable_env_key: "TAKO_AGY_STOP_GUARD",
        session_id: input.conversation_id.clone(),
        state_dir,
        execution_num: Some(input.execution_num),
        last_user_input: input.last_user_input.clone(),
        model_name: input.model_name.clone(),
        native_claude_fast_allow: false,
        summary: parse_transcript_file(&input.transcript_path),
    };
    let decision = evaluate_stop_guard(&req).await;
    match (decision.should_continue, decision.reason) {
        (true, Some(reason)) => StopHookOutput::cont(reason),
        _ => StopHookOutput::allow(),
    }
}

pub async fn evaluate_claude_stop_hook_input(input: &ClaudeStopHookInput) -> ClaudeStopHookOutput {
    let raw = if input.transcript_path.trim().is_empty() {
        String::new()
    } else {
        read_tail_utf8(Path::new(&input.transcript_path), TRANSCRIPT_TAIL_MAX_BYTES)
            .unwrap_or_default()
    };
    let (user_text, summary) = parse_claude_transcript_text(&raw, &input.last_assistant_message);
    let turn_seed = if !input.prompt_id.trim().is_empty() {
        format!("{}:{user_text}", input.prompt_id)
    } else {
        user_text
    };
    let req = GuardEvalRequest {
        disable_env_key: "TAKO_CLAUDE_STOP_GUARD",
        session_id: format!("cc:{}", input.session_id),
        state_dir: None,
        execution_num: None,
        last_user_input: turn_seed,
        model_name: input.model.clone(),
        native_claude_fast_allow: true,
        summary,
    };
    let decision = evaluate_stop_guard(&req).await;
    match (decision.should_continue, decision.reason) {
        (true, Some(reason)) => ClaudeStopHookOutput::block(reason),
        _ => ClaudeStopHookOutput::allow(),
    }
}

pub async fn run_stop_hook_stdio() -> String {
    let mut raw = String::new();
    let _ = std::io::stdin().take(512 * 1024).read_to_string(&mut raw);
    let output = match serde_json::from_str::<StopHookInput>(&raw) {
        Ok(input) => evaluate_stop_hook_input(&input).await,
        Err(_) => StopHookOutput::allow(),
    };
    serde_json::to_string(&output).unwrap_or_else(|_| r#"{"decision":"allow"}"#.to_string())
}

pub async fn run_claude_stop_hook_stdio() -> String {
    let mut raw = String::new();
    let _ = std::io::stdin().take(512 * 1024).read_to_string(&mut raw);
    let output = match serde_json::from_str::<ClaudeStopHookInput>(&raw) {
        Ok(input) => evaluate_claude_stop_hook_input(&input).await,
        Err(_) => ClaudeStopHookOutput::allow(),
    };
    serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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

    #[tokio::test]
    async fn claude_stop_hook_blocks_gemini_premature_pause_and_fast_allows_native_claude() {
        let tmp = TempDir::new().unwrap();
        let tr = tmp.path().join("cc.jsonl");
        fs::write(
            &tr,
            concat!(
                r#"{"type":"user","message":{"role":"user","content":"修完所有模块"}}"#, "\n",
                r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","name":"Read","input":{}}]}}"#, "\n",
                r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"下一步我将修改剩余模块并运行测试。"}]}}"#, "\n"
            ),
        )
        .unwrap();

        let gemini_in = ClaudeStopHookInput {
            session_id: format!("cc-gem-{}", tmp.path().display()),
            transcript_path: tr.to_string_lossy().to_string(),
            prompt_id: "p1".to_string(),
            model: "gemini-helium".to_string(),
            last_assistant_message: "下一步我将修改剩余模块并运行测试。".to_string(),
        };
        let out_gem = evaluate_claude_stop_hook_input(&gemini_in).await;
        assert_eq!(out_gem.decision, Some("block"));

        let claude_in = ClaudeStopHookInput {
            session_id: "cc-native-1".to_string(),
            transcript_path: tr.to_string_lossy().to_string(),
            prompt_id: "p2".to_string(),
            model: "claude-sonnet-4-6".to_string(),
            last_assistant_message: "下一步我将修改剩余模块并运行测试。".to_string(),
        };
        let out_cc = evaluate_claude_stop_hook_input(&claude_in).await;
        assert_eq!(out_cc.decision, None);
    }

    #[tokio::test]
    async fn circuit_breakers_block_duplicate_reply_zero_progress_and_max_continuations() {
        let tmp = TempDir::new().unwrap();
        let transcript = tmp.path().join("transcript_full.jsonl");
        let write_tr = |reply: &str, tool_calls: usize| {
            let calls: Vec<Value> = (0..tool_calls)
                .map(|i| json!({"name": format!("read_{i}")}))
                .collect();
            let mut lines = vec![json!({"type":"USER_INPUT","content":"修完 8 个文件"}).to_string()];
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
}
