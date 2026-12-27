use crate::stop_guard_judge::call_fast_judge;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_MAX_CONTINUATIONS: u32 = 3;
pub const HARD_MAX_CONTINUATIONS: u32 = 5;
pub const DEFAULT_JUDGE_MODEL: &str = "deepseek-v4.1-flash";
pub const DEFAULT_JUDGE_TIMEOUT_MS: u64 = 5000;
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
    pub last_user_step_index: u64,
    pub last_model: String,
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
    pub turn_nonce: String,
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

pub fn judge_timeout_ms() -> u64 {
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

const CLAUSE_DELIMITERS: &[char] = &[
    '，', '。', '；', '！', '？', '：', ',', '.', ';', '!', '?', ':', '\n', '\r',
];

const EXPLICIT_NEGATION_TOKENS: &[&str] = &[
    "不存在", "没有", "无任何", "并无", "毫无", "未设", "不设", "不受", "并未", "未达",
    "未触发", "未超出", "不会", "并非", "不是", "取消", "解除", "严禁", "不要", "勿",
    "no ", "not ", "never ", "without ", "zero ", "free of ", "isn't ", "aren't ",
];

const ATTAINMENT_VERBS: &[&str] = &[
    "达到", "已达", "触发", "超出", "超过", "触及", "受限于", "受限",
    "reached", "hit ", "exceeded",
];

const INTERVENING_CLAUSE_BREAKS: &[&str] = &[
    "所以", "因此", "导致", "于是", "然而", "但是", "但", "却", "而", "修完", "完成",
    "继续", "权限", "修改", "文件", "so ", "therefore", "because", "causing",
];

fn has_preceding_negation(haystack: &str, byte_idx: usize) -> bool {
    let prefix = &haystack[..byte_idx];
    let window: String = prefix
        .chars()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    // Bound at the latest clause punctuation so negations in prior clauses
    // (e.g. "还没有修完，已达到单轮工具调用上限") never suppress the limit claim.
    // Parentheses are intentionally kept so "（当前环境无单轮工具调用上限）" stays intact.
    let clause = match window.rfind(CLAUSE_DELIMITERS) {
        Some(pos) => {
            let delim_len = window[pos..].chars().next().map_or(1, char::len_utf8);
            &window[pos + delim_len..]
        }
        None => window.as_str(),
    };
    let mut latest_neg_end: Option<usize> = None;
    for tok in EXPLICIT_NEGATION_TOKENS {
        if let Some(pos) = clause.rfind(tok) {
            let end = pos + tok.len();
            if latest_neg_end.is_none_or(|prev| end > prev) {
                latest_neg_end = Some(end);
            }
        }
    }
    // Positive allowlist for concise "无单轮工具调用上限" / "（当前环境无单轮工具调用上限）":
    // only accept bare "无" when immediately followed by end-of-clause, whitespace, ASCII,
    // or a limit-domain character (never compound words like "无法"/"无权"/"无奈"/"无论"/"暂无").
    for (idx, _) in clause.match_indices('无') {
        let end = idx + '无'.len_utf8();
        let next_ch = clause[end..].chars().next();
        let allowed = match next_ch {
            None => true,
            Some(c) if c.is_whitespace() || c.is_ascii_alphabetic() => true,
            Some(c) => matches!(
                c,
                '单' | '本' | '工' | '步' | '次' | '轮' | '任' | '此' | '所' | '上' | '调'
            ),
        };
        if allowed && latest_neg_end.is_none_or(|prev| end > prev) {
            latest_neg_end = Some(end);
        }
    }
    let Some(neg_end) = latest_neg_end else {
        return false;
    };
    let after_neg = &clause[neg_end..];
    for verb in ATTAINMENT_VERBS {
        if let Some(vpos) = after_neg.find(verb) {
            let between = after_neg[..vpos].trim();
            if between.chars().count() > 4 || contains_any(between, INTERVENING_CLAUSE_BREAKS) {
                return false;
            }
        }
    }
    true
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

pub fn has_fabricated_limit(lower: &str) -> bool {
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
    let turn_seed = if req.turn_nonce.trim().is_empty() {
        req.last_user_input.clone()
    } else {
        format!("{}:{}", req.turn_nonce.trim(), req.last_user_input)
    };
    let turn_key = sha256_prefix(&turn_seed, 12);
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

    let is_claude_hook = req.disable_env_key == "TAKO_CLAUDE_STOP_GUARD";
    let decision = match classify_stop_level1(&req.last_user_input, &req.summary) {
        Level1Verdict::Continue(tag) => GuardDecision::cont(tag, continuation_reason(tag)),
        Level1Verdict::Allow(tag) => GuardDecision::allow(tag),
        Level1Verdict::Ambiguous(tag) => {
            if let Some((true, reason)) =
                call_fast_judge(is_claude_hook, &req.last_user_input, &req.summary).await
            {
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
