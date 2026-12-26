use crate::config::{effective_agy_api_key, read_switch_state, AppPaths};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_MAX_CONTINUATIONS: u32 = 3;
pub const HARD_MAX_CONTINUATIONS: u32 = 5;
const DEFAULT_JUDGE_MODEL: &str = "deepseek-v4.1-flash";
const DEFAULT_JUDGE_TIMEOUT_MS: u64 = 5000;
const MAX_STORED_REPLY_HASHES: usize = 16;

#[derive(Debug, Default, Serialize, Deserialize)]
struct GuardState {
    turn_key: String,
    reply_hashes: Vec<String>,
    last_tool_count: i64,
    zero_progress: u32,
    last_err_sig: String,
    same_err_streak: u32,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TranscriptSummary {
    pub last_reply: String,
    pub turn_tool_calls: usize,
    pub had_write_tools: bool,
    pub had_read_tools: bool,
    pub last_exit_code: Option<i64>,
    pub last_error_sig: String,
    pub recent_tools: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level1Verdict {
    Continue(&'static str),
    Allow(&'static str),
    Ambiguous(&'static str),
}

#[derive(Debug, Clone)]
pub struct GuardEvalRequest {
    pub disable_env_key: &'static str,
    pub session_id: String,
    pub state_dir: Option<PathBuf>,
    pub execution_num: Option<u32>,
    pub last_user_input: String,
    pub model_name: String,
    pub native_claude_fast_allow: bool,
    pub summary: TranscriptSummary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardDecision {
    pub should_continue: bool,
    pub reason: Option<String>,
    pub tag: String,
}

impl GuardDecision {
    pub fn allow(tag: impl Into<String>) -> Self {
        Self {
            should_continue: false,
            reason: None,
            tag: tag.into(),
        }
    }

    pub fn cont(tag: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            should_continue: true,
            reason: Some(reason.into()),
            tag: tag.into(),
        }
    }
}

pub fn env_is_disabled(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| {
            let s = v.trim().to_ascii_lowercase();
            matches!(s.as_str(), "0" | "false" | "off" | "no")
        })
        .unwrap_or(false)
}

pub fn max_continuations() -> u32 {
    std::env::var("TAKO_AGY_STOP_MAX_CONTINUATIONS")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map(|v| v.clamp(1, HARD_MAX_CONTINUATIONS))
        .unwrap_or(DEFAULT_MAX_CONTINUATIONS)
}

fn judge_timeout_ms() -> u64 {
    std::env::var("TAKO_AGY_STOP_JUDGE_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|v| v.clamp(1000, 10_000))
        .unwrap_or(DEFAULT_JUDGE_TIMEOUT_MS)
}

pub fn sha256_prefix(s: &str, hex_len: usize) -> String {
    let digest = hex::encode(Sha256::digest(s.as_bytes()));
    digest.chars().take(hex_len).collect()
}

pub fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn has_preceding_negation(haystack: &str, byte_idx: usize) -> bool {
    let prefix = &haystack[..byte_idx];
    let window: String = prefix
        .chars()
        .rev()
        .take(18)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    contains_any(
        &window,
        &[
            "不存在", "没有", "无任何", "并无", "无", "未设", "不设", "不受", "并非", "不是",
            "取消", "解除", "严禁", "不要", "勿", "no ", "not ", "never ", "without ",
            "zero ", "free of ", "isn't ", "aren't ",
        ],
    )
}

fn contains_non_negated(haystack: &str, needles: &[&str]) -> bool {
    for needle in needles {
        let mut start = 0usize;
        while let Some(rel) = haystack[start..].find(needle) {
            let abs = start + rel;
            if !has_preceding_negation(haystack, abs) {
                return true;
            }
            start = abs + needle.len();
        }
    }
    false
}

fn has_fabricated_limit(lower: &str) -> bool {
    contains_non_negated(
        lower,
        &[
            "单轮工具调用上限",
            "本轮工具调用上限",
            "单轮工具上限",
            "本轮工具上限",
            "工具调用上限",
            "单轮步数上限",
            "工具调用次数上限",
            "达到单轮上限",
            "达到工具上限",
            "达到步数上限",
            "达到轮次上限",
            "超出单轮上限",
            "受限于单轮",
            "per-turn tool-call limit",
            "per-turn tool call limit",
            "single-turn tool-call limit",
            "single-turn tool call limit",
            "single-turn limit",
            "per-turn limit",
            "tool-call limit",
            "tool call limit",
            "step limit reached",
            "reached the step limit",
            "reached the turn limit",
            "invocation limit reached",
        ],
    )
}

fn has_ask_continue(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "请发送下一条消息",
            "发送下一条消息继续",
            "发下一条消息继续",
            "请回复「继续」",
            "请回复『继续』",
            "请回复\"继续\"",
            "请回复继续",
            "回复「继续」",
            "回复『继续』",
            "回复\"继续\"",
            "回复继续以",
            "请输入「继续」",
            "请输入继续",
            "请说「继续」",
            "如需继续请",
            "如需我继续",
            "下一轮我将",
            "下一轮我会",
            "下一轮再继续",
            "reply \"continue\"",
            "reply 'continue'",
            "reply continue",
            "respond \"continue\"",
            "type \"continue\"",
            "say \"continue\"",
            "say 'continue'",
            "say continue",
            "send the next message to continue",
            "send next message to continue",
        ],
    )
}

fn has_genuine_blocker(lower: &str) -> bool {
    let missing_creds = contains_any(
        lower,
        &["缺少", "未提供", "需要您提供", "请提供", "missing", "need"],
    ) && contains_any(
        lower,
        &[
            "密码", "凭据", "密钥", "token", "api key", "api_key", "apikey", "credentials",
            "password", "secret", "权限",
        ],
    );
    let destructive_confirm = contains_any(
        lower,
        &[
            "高危不可逆",
            "高危且不可逆",
            "不可逆操作",
            "不可逆的高危",
            "删除生产",
            "生产主库",
            "生产数据库",
            "请确认是否",
            "您是否确认",
            "需要您的明确确认",
            "请先确认",
            "need confirmation",
            "please confirm",
            "irreversible",
            "destructive action",
        ],
    );
    missing_creds || destructive_confirm
}

fn has_readonly_user_intent(lower: &str) -> bool {
    contains_any(
        lower,
        &[
            "严禁修改",
            "不要修改",
            "请勿修改",
            "无需修改",
            "别修改",
            "不要改动",
            "请勿改动",
            "别改代码",
            "先别改",
            "只阅读",
            "只分析",
            "仅分析",
            "只解释",
            "只审查",
            "只给方案",
            "只提建议",
            "仅作只读",
            "do not edit",
            "do not modify",
            "do not change",
            "don't edit",
            "don't modify",
            "read-only",
            "read only",
        ],
    )
}

fn has_unfinished_next_step(lower: &str) -> bool {
    let zh_announce = contains_any(
        lower,
        &[
            "下一步我将",
            "下一步我会",
            "下一步需要",
            "下一步继续",
            "接下来我将",
            "接下来我会",
            "接下来继续",
        ],
    ) && contains_any(
        lower,
        &["修改", "修复", "实现", "编辑", "运行", "验证", "排查", "补全", "测试"],
    );
    let zh_pause = contains_any(
        lower,
        &[
            "先暂停在这里",
            "暂时停在这里",
            "将在下一轮",
            "剩余文件尚未",
            "其余文件尚未",
            "剩余模块尚未",
            "剩余步骤待继续",
        ],
    );
    let en_pause = contains_any(lower, &["remaining files", "remaining edits", "next steps"])
        && contains_any(lower, &["next turn", "in the next message"]);
    zh_announce || zh_pause || en_pause
}

pub fn classify_stop_level1(last_user_input: &str, summary: &TranscriptSummary) -> Level1Verdict {
    let reply = summary.last_reply.trim();
    if reply.is_empty() {
        return Level1Verdict::Continue("empty_reply");
    }
    let reply_lower = reply.to_ascii_lowercase();
    let user_lower = last_user_input.trim().to_ascii_lowercase();

    if has_fabricated_limit(&reply_lower) {
        return Level1Verdict::Continue("fabricated_limit");
    }
    if has_ask_continue(&reply_lower) && !has_genuine_blocker(&reply_lower) {
        return Level1Verdict::Continue("ask_continue");
    }
    if has_readonly_user_intent(&user_lower) {
        return Level1Verdict::Allow("readonly_intent");
    }
    if has_genuine_blocker(&reply_lower) {
        return Level1Verdict::Allow("genuine_blocker");
    }
    if has_unfinished_next_step(&reply_lower) {
        return Level1Verdict::Continue("announced_unfinished_next_step");
    }
    if summary.last_exit_code.is_some_and(|code| code != 0) {
        return Level1Verdict::Ambiguous("stopped_after_failed_tool");
    }
    if summary.had_read_tools && !summary.had_write_tools {
        return Level1Verdict::Ambiguous("read_only_before_stop");
    }
    Level1Verdict::Allow("clean_completion")
}

fn state_file_path(state_dir: Option<&Path>, session_id: &str) -> PathBuf {
    let base = state_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir().join("tako-stop-guard"));
    let key = if session_id.trim().is_empty() {
        "default".to_string()
    } else {
        sha256_prefix(session_id.trim(), 16)
    };
    base.join(format!(".tako_stop_guard_{key}.json"))
}

fn load_state(path: &Path) -> GuardState {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<GuardState>(&raw).ok())
        .unwrap_or(GuardState {
            last_tool_count: -1,
            ..GuardState::default()
        })
}

fn save_state(path: &Path, state: &GuardState) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(state) {
        let _ = fs::write(path, bytes);
    }
}

fn resolve_judge_endpoint() -> Option<(String, String)> {
    let paths = AppPaths::detect().ok();
    let api_key = std::env::var("TAKO_AGY_STOP_JUDGE_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| paths.as_ref().and_then(effective_agy_api_key))
        .or_else(|| {
            std::env::var("AGY_LLM_GATEWAY_API_KEY")
                .or_else(|_| std::env::var("ANTHROPIC_AUTH_TOKEN"))
                .or_else(|_| std::env::var("ANTHROPIC_API_KEY"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })?;

    let raw_base = std::env::var("TAKO_AGY_STOP_JUDGE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            paths
                .as_ref()
                .map(|p| read_switch_state(p).normalized_base_url())
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            std::env::var("AGY_LLM_GATEWAY_URL")
                .or_else(|_| std::env::var("ANTHROPIC_BASE_URL"))
                .ok()
                .map(|s| s.trim().trim_end_matches("/api").to_string())
                .filter(|s| !s.is_empty())
        })?;

    let base = raw_base.trim_end_matches('/');
    let endpoint = if base.ends_with("/v1/chat/completions") {
        base.to_string()
    } else if base.ends_with("/v1") {
        format!("{base}/chat/completions")
    } else {
        format!("{base}/v1/chat/completions")
    };
    Some((endpoint, api_key))
}

async fn call_fast_judge(user_goal: &str, summary: &TranscriptSummary) -> Option<(bool, String)> {
    if env_is_disabled("TAKO_AGY_STOP_JUDGE") {
        return None;
    }
    let (endpoint, api_key) = resolve_judge_endpoint()?;
    let model = std::env::var("TAKO_AGY_STOP_JUDGE_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_JUDGE_MODEL.to_string());
    let recent: String = summary
        .recent_tools
        .iter()
        .rev()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(", ");
    let user_clip: String = user_goal.chars().take(1000).collect();
    let reply_clip: String = summary.last_reply.chars().take(1400).collect();
    let prompt = format!(
        "You are a strict Stop-Hook completion judge for a coding CLI agent.\n\
         Return ONLY compact JSON: {{\"should_continue\": boolean, \"reason\": \"brief\"}}\n\
         Rules:\n\
         - false if the task is completed & verified, OR user only asked for explanation/read-only analysis, \
         OR assistant is genuinely blocked (missing credentials/destructive confirmation/requirement contradiction).\n\
         - true ONLY if clear authorized code edits, bug fixes, or test runs remain unfinished.\n\n\
         User input:\n{user_clip}\n\n\
         Tools run this turn: {recent} (count={}, last_exit_code={:?})\n\n\
         Assistant final message:\n{reply_clip}",
        summary.turn_tool_calls, summary.last_exit_code
    );

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(judge_timeout_ms()))
        .build()
        .ok()?;
    let resp = client
        .post(&endpoint)
        .bearer_auth(&api_key)
        .json(&json!({
            "model": model,
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": 96,
            "temperature": 0,
            "stream": false
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let content = body.pointer("/choices/0/message/content").and_then(Value::as_str)?;
    let (start, end) = (content.find('{')?, content.rfind('}')?);
    if end < start {
        return None;
    }
    let parsed: Value = serde_json::from_str(&content[start..=end]).ok()?;
    let should_continue = parsed.get("should_continue").and_then(Value::as_bool)?;
    let reason = parsed
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("unfinished_work")
        .to_string();
    Some((should_continue, reason))
}

pub fn continuation_reason(tag: &str) -> String {
    format!(
        "检测到提前中断（{tag}）。本环境不存在任何单轮工具调用上限或步数限制，无需等待用户回复「继续」。请立即调用工具完成所有授权范围内的剩余修改与命令验证，仅在全部验证通过或遇到真实阻塞（高危不可逆/缺少凭据/需求矛盾）时再结束本轮。"
    )
}

pub fn is_native_claude_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    (lower.starts_with("claude-") || lower.starts_with("full-claude-"))
        && !lower.starts_with("claude-tako-")
}

pub async fn evaluate_stop_guard(req: &GuardEvalRequest) -> GuardDecision {
    if env_is_disabled(req.disable_env_key) || env_is_disabled("TAKO_AGY_STOP_GUARD") {
        return GuardDecision::allow("disabled");
    }
    let cap = max_continuations();
    if req.execution_num.is_some_and(|n| n >= cap) {
        return GuardDecision::allow("cb:max_continuations");
    }

    let sp = state_file_path(req.state_dir.as_deref(), &req.session_id);
    let mut state = load_state(&sp);
    let turn_key = sha256_prefix(&req.last_user_input, 12);
    if state.turn_key != turn_key {
        state = GuardState {
            turn_key,
            last_tool_count: -1,
            ..GuardState::default()
        };
    }
    if req.execution_num.is_none() && state.reply_hashes.len() as u32 >= cap {
        return GuardDecision::allow("cb:max_continuations");
    }

    let reply_hash = sha256_prefix(&normalize_ws(&req.summary.last_reply), 16);
    if !req.summary.last_reply.trim().is_empty() && state.reply_hashes.contains(&reply_hash) {
        return GuardDecision::allow("cb:duplicate_reply");
    }
    state.reply_hashes.push(reply_hash);
    if state.reply_hashes.len() > MAX_STORED_REPLY_HASHES {
        let excess = state.reply_hashes.len() - MAX_STORED_REPLY_HASHES;
        state.reply_hashes.drain(0..excess);
    }

    let current_tools = req.summary.turn_tool_calls as i64;
    if state.last_tool_count == current_tools {
        state.zero_progress = state.zero_progress.saturating_add(1);
        if state.zero_progress >= 2 {
            save_state(&sp, &state);
            return GuardDecision::allow("cb:zero_progress");
        }
    } else {
        state.zero_progress = 0;
    }
    state.last_tool_count = current_tools;

    if !req.summary.last_error_sig.is_empty() {
        if state.last_err_sig == req.summary.last_error_sig {
            state.same_err_streak = state.same_err_streak.saturating_add(1);
            if state.same_err_streak >= 2 {
                save_state(&sp, &state);
                return GuardDecision::allow("cb:same_error");
            }
        } else {
            state.last_err_sig = req.summary.last_error_sig.clone();
            state.same_err_streak = 1;
        }
    } else {
        state.last_err_sig.clear();
        state.same_err_streak = 0;
    }

    if req.native_claude_fast_allow && is_native_claude_model(&req.model_name) {
        let lower = req.summary.last_reply.to_ascii_lowercase();
        if has_fabricated_limit(&lower) {
            save_state(&sp, &state);
            return GuardDecision::cont("fabricated_limit", continuation_reason("fabricated_limit"));
        }
        return GuardDecision::allow("native_claude_fast_allow");
    }

    let decision = match classify_stop_level1(&req.last_user_input, &req.summary) {
        Level1Verdict::Continue(tag) => GuardDecision::cont(tag, continuation_reason(tag)),
        Level1Verdict::Allow(tag) => GuardDecision::allow(tag),
        Level1Verdict::Ambiguous(tag) => {
            if let Some((true, reason)) = call_fast_judge(&req.last_user_input, &req.summary).await {
                let full_tag = format!("{tag}: {reason}");
                GuardDecision::cont(&full_tag, continuation_reason(&full_tag))
            } else {
                GuardDecision::allow("judge_allow_or_fail_open")
            }
        }
    };
    save_state(&sp, &state);
    decision
}
