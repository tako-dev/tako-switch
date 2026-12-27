pub use crate::stop_guard::{
    classify_stop_level1, continuation_reason, evaluate_stop_guard, has_fabricated_limit,
    is_native_claude_model, GuardDecision, GuardEvalRequest, Level1Verdict, TranscriptSummary,
};
pub use crate::stop_guard_judge::resolve_judge_endpoint_with;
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
    let last_user_step_index = steps
        .get(last_user_idx)
        .and_then(|st| st.get("step_index").and_then(Value::as_u64))
        .unwrap_or(last_user_idx as u64);

    let mut summary = TranscriptSummary {
        last_user_step_index,
        ..TranscriptSummary::default()
    };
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
                    summary.last_reply.clear();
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

pub fn parse_claude_transcript_text(
    raw: &str,
    authoritative_reply: &str,
) -> (String, TranscriptSummary) {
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
        last_user_step_index: last_user_idx as u64,
        ..TranscriptSummary::default()
    };
    let mut transcript_last_reply = String::new();

    for item in &entries[last_user_idx..] {
        let etype = item.get("type").and_then(Value::as_str).unwrap_or("");
        if etype == "assistant" {
            if let Some(m) = item.pointer("/message/model").and_then(Value::as_str) {
                if !m.trim().is_empty() {
                    summary.last_model = m.trim().to_string();
                }
            }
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
                if had_tool_use {
                    // Split JSONL emits ['text'] and ['tool_use'] on separate lines;
                    // a subsequent tool_use invalidates earlier narration as a stop reply.
                    transcript_last_reply.clear();
                } else if !text_parts.is_empty() {
                    transcript_last_reply = text_parts.join("\n");
                }
            }
        } else if etype == "user" {
            if let Some(arr) = item.pointer("/message/content").and_then(Value::as_array) {
                for block in arr {
                    if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                        transcript_last_reply.clear();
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

    // Authoritative stdin `last_assistant_message` always wins when non-empty.
    summary.last_reply = if !authoritative_reply.trim().is_empty() {
        authoritative_reply.to_string()
    } else {
        transcript_last_reply
    };
    (last_user_text, summary)
}

pub async fn evaluate_stop_hook_input(input: &StopHookInput) -> StopHookOutput {
    if input.termination_reason != "NO_TOOL_CALL"
        || !input.fully_idle
        || !input.error.trim().is_empty()
    {
        return StopHookOutput::allow();
    }
    let summary = parse_transcript_file(&input.transcript_path);
    let state_dir = if !input.artifact_directory_path.trim().is_empty() {
        Some(PathBuf::from(&input.artifact_directory_path).join("scratch"))
    } else {
        None
    };
    let turn_nonce = format!("agy-step:{}", summary.last_user_step_index);
    let req = GuardEvalRequest {
        disable_env_key: "TAKO_AGY_STOP_GUARD",
        session_id: input.conversation_id.clone(),
        state_dir,
        execution_num: Some(input.execution_num),
        turn_nonce,
        last_user_input: input.last_user_input.clone(),
        model_name: input.model_name.clone(),
        native_claude_fast_allow: false,
        summary,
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
    let turn_nonce = if !input.prompt_id.trim().is_empty() {
        input.prompt_id.trim().to_string()
    } else {
        format!("cc-user:{}", summary.last_user_step_index)
    };
    let resolved_model = if !input.model.trim().is_empty() {
        input.model.trim().to_string()
    } else if !summary.last_model.is_empty() {
        summary.last_model.clone()
    } else {
        std::env::var("ANTHROPIC_MODEL").unwrap_or_default()
    };
    let req = GuardEvalRequest {
        disable_env_key: "TAKO_CLAUDE_STOP_GUARD",
        session_id: format!("cc:{}", input.session_id),
        state_dir: None,
        execution_num: None,
        turn_nonce,
        last_user_input: user_text,
        model_name: resolved_model,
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
#[path = "agy_stop_hook_tests.rs"]
mod tests;
