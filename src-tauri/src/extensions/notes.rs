//! 扩展中心中文备注库（`~/.tako/switch/extensions/notes.json`）。
//!
//! 只写入 Tako 自己的备注库，绝不修改任何客户端原文件，因此不需要 `backup_file_once`。
//! AI 整理只接收名称与英文描述，不上传 SKILL.md 正文；测试路径走确定性桩，不发外网。

use super::{extension_store_path, store_lock, write_json_store};
use super::skills::{get_skills_hub_snapshot_for_paths, ReadonlySkill, SkillOrigin};
use crate::config::{read_main_api_key, read_switch_state, AppPaths};
use crate::mcp_server::build_proxy_aware_client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const NOTE_MAX_CHARS: usize = 40;
const ORGANIZE_TIMEOUT_SECS: u64 = 90;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteSource {
    #[default]
    Manual,
    Ai,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRecord {
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub category: String,
    /// 手动保存默认锁定；锁定项永远不被 AI 覆盖。
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub source: NoteSource,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotesFile {
    #[serde(default)]
    entries: BTreeMap<String, NoteRecord>,
    /// 最近一次 AI 整理应用前的整库快照，供「撤销本次整理」回滚。
    #[serde(default)]
    undo: Option<BTreeMap<String, NoteRecord>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotesSnapshot {
    #[serde(default)]
    pub entries: BTreeMap<String, NoteRecord>,
    #[serde(default)]
    pub can_undo: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteTarget {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub origin: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeRequest {
    #[serde(default)]
    pub targets: Vec<NoteTarget>,
    /// 默认不改写过去 AI 生成的备注；手动锁定无论此开关如何都跳过。
    #[serde(default)]
    pub rewrite_ai: bool,
    #[serde(default)]
    pub include_system_skills: bool,
    #[serde(default)]
    pub include_mcp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OrganizeAction {
    Add,
    Rewrite,
    SkipLocked,
    Unchanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeProposal {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub origin: String,
    pub action: OrganizeAction,
    #[serde(default)]
    pub current_note: String,
    #[serde(default)]
    pub suggested_note: String,
    #[serde(default)]
    pub current_category: String,
    #[serde(default)]
    pub suggested_category: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizePreview {
    #[serde(default)]
    pub proposals: Vec<OrganizeProposal>,
    #[serde(default)]
    pub added: usize,
    #[serde(default)]
    pub rewritten: usize,
    #[serde(default)]
    pub skipped_locked: usize,
    #[serde(default)]
    pub unchanged: usize,
    #[serde(default)]
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeApplyRequest {
    #[serde(default)]
    pub proposals: Vec<OrganizeProposal>,
    /// 应用后把这些备注同时锁定（默认不锁定 AI 结果）。
    #[serde(default)]
    pub lock: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrganizeFailure {
    pub code: String,
    pub message: String,
    pub diagnostic: String,
    /// 失败前已经生成、仅留在内存里的提案；确认前绝不落盘。
    #[serde(default)]
    pub partial: Vec<OrganizeProposal>,
}

fn notes_path(paths: &AppPaths) -> std::path::PathBuf {
    extension_store_path(paths, "notes.json")
}

fn now_stamp() -> String {
    chrono_like_stamp()
}

fn chrono_like_stamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

/// 损坏或空文件降级为空库，不崩溃。
fn read_notes(paths: &AppPaths) -> NotesFile {
    let path = notes_path(paths);
    match std::fs::read(&path) {
        Ok(bytes) if bytes.iter().all(|byte| byte.is_ascii_whitespace()) => NotesFile::default(),
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => NotesFile::default(),
    }
}

fn save_notes(paths: &AppPaths, file: &NotesFile) -> Result<(), String> {
    write_json_store(&notes_path(paths), file)
}

fn snapshot_of(file: &NotesFile) -> NotesSnapshot {
    NotesSnapshot {
        entries: file.entries.clone(),
        can_undo: file.undo.is_some(),
    }
}

fn normalize_note(raw: &str) -> Result<String, String> {
    let note = raw.trim().chars().take(NOTE_MAX_CHARS).collect::<String>();
    if note.is_empty() {
        return Err("中文备注不能为空".to_string());
    }
    if note.chars().any(char::is_control) {
        return Err("中文备注不能包含控制字符".to_string());
    }
    Ok(note)
}

fn normalize_category(raw: &str) -> String {
    raw.trim().chars().take(24).collect()
}

fn validate_key(key: &str) -> Result<(), String> {
    let rest = key
        .strip_prefix("skill:")
        .or_else(|| key.strip_prefix("mcp:"))
        .ok_or_else(|| "备注键必须以 skill: 或 mcp: 开头".to_string())?;
    if rest.trim().is_empty() || rest.chars().any(char::is_control) || rest.len() > 256 {
        return Err("备注键无效".to_string());
    }
    Ok(())
}

pub fn get_extension_notes_for_paths(paths: &AppPaths) -> Result<NotesSnapshot, String> {
    let _guard = store_lock()?;
    Ok(snapshot_of(&read_notes(paths)))
}

pub fn save_extension_note_for_paths(
    paths: &AppPaths,
    key: &str,
    note: &str,
    category: &str,
    locked: bool,
    source: NoteSource,
) -> Result<NotesSnapshot, String> {
    let _guard = store_lock()?;
    validate_key(key)?;
    let note = normalize_note(note)?;
    let mut file = read_notes(paths);
    let source = if locked && source == NoteSource::Ai {
        NoteSource::Manual
    } else {
        source
    };
    file.entries.insert(
        key.to_string(),
        NoteRecord {
            note,
            category: normalize_category(category),
            locked: locked || source == NoteSource::Manual,
            source: if locked { NoteSource::Manual } else { source },
            updated_at: now_stamp(),
        },
    );
    save_notes(paths, &file)?;
    Ok(snapshot_of(&file))
}

pub fn delete_extension_note_for_paths(paths: &AppPaths, key: &str) -> Result<NotesSnapshot, String> {
    let _guard = store_lock()?;
    validate_key(key)?;
    let mut file = read_notes(paths);
    file.entries.remove(key);
    save_notes(paths, &file)?;
    Ok(snapshot_of(&file))
}

fn catalog_targets(paths: &AppPaths, request: &OrganizeRequest) -> Result<Vec<NoteTarget>, String> {
    if !request.targets.is_empty() {
        return Ok(request.targets.clone());
    }
    let mut targets = Vec::new();
    let skills = get_skills_hub_snapshot_for_paths(paths)?;
    for item in &skills.skills {
        targets.push(skill_target(&item.skill.id, &item.skill.name, &item.skill.description, "user"));
    }
    if request.include_system_skills {
        for item in skills.system_skills.iter().chain(skills.shared_skills.iter()) {
            targets.push(readonly_target(item));
        }
    }
    if request.include_mcp {
        let mcp = super::mcp::get_mcp_hub_snapshot_for_paths(paths)?;
        for entry in mcp.entries {
            if super::mcp::is_reserved_mcp_id(&entry.id) {
                continue;
            }
            targets.push(NoteTarget {
                key: format!("mcp:{}", entry.id),
                kind: "mcp".to_string(),
                name: if entry.name.trim().is_empty() {
                    entry.id
                } else {
                    entry.name
                },
                description: mcp_description(&entry.spec),
                origin: "user".to_string(),
            });
        }
    }
    Ok(targets)
}

fn skill_target(id: &str, name: &str, description: &str, origin: &str) -> NoteTarget {
    NoteTarget {
        key: format!("skill:{id}"),
        kind: "skill".to_string(),
        name: if name.trim().is_empty() { id.to_string() } else { name.to_string() },
        description: description.to_string(),
        origin: origin.to_string(),
    }
}

fn readonly_target(item: &ReadonlySkill) -> NoteTarget {
    let origin = if item.skill.origin == SkillOrigin::System {
        "system"
    } else {
        "shared"
    };
    skill_target(&item.skill.id, &item.skill.name, &item.skill.description, origin)
}

fn mcp_description(spec: &super::mcp::McpSpec) -> String {
    if spec.transport == "http" {
        spec.url.clone().unwrap_or_default()
    } else {
        std::iter::once(spec.command.clone().unwrap_or_default())
            .chain(spec.args.clone())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn classify(existing: Option<&NoteRecord>, rewrite_ai: bool) -> OrganizeAction {
    match existing {
        Some(record) if record.locked || record.source == NoteSource::Manual => {
            OrganizeAction::SkipLocked
        }
        Some(record) if record.source == NoteSource::Ai && !rewrite_ai => OrganizeAction::Unchanged,
        Some(_) => OrganizeAction::Rewrite,
        None => OrganizeAction::Add,
    }
}

fn stub_suggestion(target: &NoteTarget) -> (String, String) {
    let basis = if target.description.trim().is_empty() {
        target.name.as_str()
    } else {
        target.description.trim()
    };
    let mut note: String = basis.chars().take(NOTE_MAX_CHARS).collect();
    note = note.trim().to_string();
    if note.is_empty() {
        note = target.name.chars().take(NOTE_MAX_CHARS).collect();
    }
    let category = if target.kind == "mcp" {
        "开发工具"
    } else if basis.to_lowercase().contains("pdf") || basis.contains("文档") {
        "文档办公"
    } else {
        "开发工具"
    };
    (note, category.to_string())
}

fn build_preview(
    file: &NotesFile,
    targets: &[NoteTarget],
    rewrite_ai: bool,
    generated: &BTreeMap<String, (String, String)>,
) -> OrganizePreview {
    let mut proposals = Vec::new();
    for target in targets {
        let existing = file.entries.get(&target.key);
        let action = classify(existing, rewrite_ai);
        let (suggested_note, suggested_category) = match action {
            OrganizeAction::Add | OrganizeAction::Rewrite => generated
                .get(&target.key)
                .cloned()
                .unwrap_or_else(|| stub_suggestion(target)),
            _ => (
                existing.map(|record| record.note.clone()).unwrap_or_default(),
                existing.map(|record| record.category.clone()).unwrap_or_default(),
            ),
        };
        proposals.push(OrganizeProposal {
            key: target.key.clone(),
            kind: target.kind.clone(),
            name: target.name.clone(),
            origin: target.origin.clone(),
            action,
            current_note: existing.map(|record| record.note.clone()).unwrap_or_default(),
            suggested_note,
            current_category: existing.map(|record| record.category.clone()).unwrap_or_default(),
            suggested_category,
            reason: match action {
                OrganizeAction::SkipLocked => "手动锁定 · 保持不变".to_string(),
                OrganizeAction::Unchanged => "已有 AI 备注，默认不改写".to_string(),
                OrganizeAction::Rewrite => "改写已有备注".to_string(),
                OrganizeAction::Add => "新增中文备注".to_string(),
            },
        });
    }
    let categories = proposals
        .iter()
        .filter(|item| matches!(item.action, OrganizeAction::Add | OrganizeAction::Rewrite))
        .map(|item| item.suggested_category.clone())
        .filter(|category| !category.is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    OrganizePreview {
        added: proposals.iter().filter(|item| item.action == OrganizeAction::Add).count(),
        rewritten: proposals
            .iter()
            .filter(|item| item.action == OrganizeAction::Rewrite)
            .count(),
        skipped_locked: proposals
            .iter()
            .filter(|item| item.action == OrganizeAction::SkipLocked)
            .count(),
        unchanged: proposals
            .iter()
            .filter(|item| item.action == OrganizeAction::Unchanged)
            .count(),
        categories,
        proposals,
    }
}

pub async fn preview_extension_notes_for_paths(
    paths: &AppPaths,
    request: OrganizeRequest,
) -> Result<OrganizePreview, OrganizeFailure> {
    let targets = catalog_targets(paths, &request).map_err(|err| OrganizeFailure {
        code: "CATALOG_FAILED".to_string(),
        message: "读取技能或 MCP 目录失败，未写入任何备注".to_string(),
        diagnostic: err,
        partial: Vec::new(),
    })?;
    let file = read_notes(paths);
    let pending: Vec<NoteTarget> = targets
        .iter()
        .filter(|target| {
            matches!(
                classify(file.entries.get(&target.key), request.rewrite_ai),
                OrganizeAction::Add | OrganizeAction::Rewrite
            )
        })
        .cloned()
        .collect();
    let generated = if paths.is_test {
        pending
            .iter()
            .map(|target| (target.key.clone(), stub_suggestion(target)))
            .collect()
    } else {
        match generate_with_gateway(paths, &pending).await {
            Ok(generated) => generated,
            Err(failure) => return Err(failure),
        }
    };
    Ok(build_preview(&file, &targets, request.rewrite_ai, &generated))
}

async fn generate_with_gateway(
    paths: &AppPaths,
    pending: &[NoteTarget],
) -> Result<BTreeMap<String, (String, String)>, OrganizeFailure> {
    if pending.is_empty() {
        return Ok(BTreeMap::new());
    }
    let Some(api_key) = read_main_api_key(paths) else {
        return Err(OrganizeFailure {
            code: "NOT_LOGGED_IN".to_string(),
            message: "尚未登录 Tako 账号，无法使用 AI 整理".to_string(),
            diagnostic: "auth.json 中没有可用的 API Key".to_string(),
            partial: Vec::new(),
        });
    };
    let state = read_switch_state(paths);
    let model = state.mcp.consult_model.trim();
    let model = if model.is_empty() { "gpt-6.2-sol" } else { model };
    let payload_items: Vec<Value> = pending
        .iter()
        .map(|target| {
            json!({
                "key": target.key,
                "kind": target.kind,
                "name": target.name,
                "description": target.description,
            })
        })
        .collect();
    let client = build_proxy_aware_client(ORGANIZE_TIMEOUT_SECS, state.bypass_system_proxy).map_err(
        |err| OrganizeFailure {
            code: "GATEWAY_TIMEOUT".to_string(),
            message: "连接 Tako 网关失败，未写入任何备注".to_string(),
            diagnostic: err,
            partial: Vec::new(),
        },
    )?;
    let response = client
        .post(format!("{}/v1/chat/completions", state.normalized_base_url()))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&json!({
            "model": model,
            "messages": [
                {
                    "role": "system",
                    "content": "你只根据名称和英文描述给技能或 MCP 写不超过 40 字的简体中文备注，并归入一个不超过 8 字的中文分类。不要要求、不要复述任何文件正文。只返回 JSON 数组，元素为 {key, note, category}。"
                },
                {
                    "role": "user",
                    "content": serde_json::to_string(&payload_items).unwrap_or_else(|_| "[]".to_string())
                }
            ]
        }))
        .send()
        .await
        .map_err(|err| OrganizeFailure {
            code: if err.is_timeout() { "GATEWAY_TIMEOUT" } else { "GATEWAY_ERROR" }.to_string(),
            message: "AI 整理请求失败，未写入任何备注".to_string(),
            diagnostic: err.to_string(),
            partial: Vec::new(),
        })?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|err| OrganizeFailure {
        code: "BAD_RESPONSE".to_string(),
        message: "AI 返回无法解析，未写入任何备注".to_string(),
        diagnostic: err.to_string(),
        partial: Vec::new(),
    })?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(OrganizeFailure {
            code: "NOT_LOGGED_IN".to_string(),
            message: "登录已失效，请重新登录后再整理".to_string(),
            diagnostic: format!("网关返回 {status}: {body}"),
            partial: Vec::new(),
        });
    }
    if status.as_u16() == 402 || status.as_u16() == 429 {
        return Err(OrganizeFailure {
            code: "QUOTA_EXCEEDED".to_string(),
            message: "额度不足或请求过于频繁，未写入任何备注".to_string(),
            diagnostic: format!("网关返回 {status}: {body}"),
            partial: Vec::new(),
        });
    }
    if !status.is_success() {
        return Err(OrganizeFailure {
            code: "GATEWAY_ERROR".to_string(),
            message: "AI 整理失败，未写入任何备注".to_string(),
            diagnostic: format!("网关返回 {status}: {body}"),
            partial: Vec::new(),
        });
    }
    let content = body
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .ok_or_else(|| OrganizeFailure {
            code: "BAD_RESPONSE".to_string(),
            message: "AI 返回格式异常，未写入任何备注".to_string(),
            diagnostic: body.to_string(),
            partial: Vec::new(),
        })?;
    parse_generated(pending, content).map_err(|diagnostic| OrganizeFailure {
        code: "BAD_RESPONSE".to_string(),
        message: "AI 返回格式异常，未写入任何备注".to_string(),
        diagnostic,
        partial: Vec::new(),
    })
}

fn parse_generated(
    pending: &[NoteTarget],
    content: &str,
) -> Result<BTreeMap<String, (String, String)>, String> {
    let trimmed = content.trim();
    let json_text = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|rest| rest.trim_end_matches('`').trim())
        .unwrap_or(trimmed);
    let start = json_text.find('[').ok_or("返回中没有 JSON 数组")?;
    let end = json_text.rfind(']').ok_or("返回中的 JSON 数组不完整")?;
    let items: Vec<Value> =
        serde_json::from_str(&json_text[start..=end]).map_err(|err| format!("解析 JSON 失败: {err}"))?;
    let mut generated = BTreeMap::new();
    for item in items {
        let Some(key) = item.get("key").and_then(Value::as_str) else {
            continue;
        };
        if !pending.iter().any(|target| target.key == key) {
            continue;
        }
        let note = item.get("note").and_then(Value::as_str).unwrap_or("").trim();
        let category = item.get("category").and_then(Value::as_str).unwrap_or("").trim();
        if let Ok(note) = normalize_note(note) {
            generated.insert(key.to_string(), (note, normalize_category(category)));
        }
    }
    if generated.len() != pending.len() {
        return Err(format!(
            "只生成了 {}/{} 项，已暂存已生成部分，可重试剩余项",
            generated.len(),
            pending.len()
        ));
    }
    Ok(generated)
}

pub fn apply_extension_notes_for_paths(
    paths: &AppPaths,
    request: OrganizeApplyRequest,
) -> Result<NotesSnapshot, String> {
    let _guard = store_lock()?;
    let mut file = read_notes(paths);
    let previous = file.entries.clone();
    let mut changed = false;
    for proposal in request.proposals {
        if !matches!(proposal.action, OrganizeAction::Add | OrganizeAction::Rewrite) {
            continue;
        }
        validate_key(&proposal.key)?;
        if file.entries.get(&proposal.key).is_some_and(|record| record.locked) {
            continue;
        }
        let note = normalize_note(&proposal.suggested_note)?;
        file.entries.insert(
            proposal.key,
            NoteRecord {
                note,
                category: normalize_category(&proposal.suggested_category),
                locked: request.lock,
                source: if request.lock { NoteSource::Manual } else { NoteSource::Ai },
                updated_at: now_stamp(),
            },
        );
        changed = true;
    }
    if changed {
        file.undo = Some(previous);
        save_notes(paths, &file)?;
    }
    Ok(snapshot_of(&file))
}

pub fn undo_extension_notes_for_paths(paths: &AppPaths) -> Result<NotesSnapshot, String> {
    let _guard = store_lock()?;
    let mut file = read_notes(paths);
    let previous = file.undo.take().ok_or("没有可撤销的 AI 整理")?;
    file.entries = previous;
    save_notes(paths, &file)?;
    Ok(snapshot_of(&file))
}

#[tauri::command]
pub async fn get_extension_notes() -> Result<NotesSnapshot, String> {
    super::with_extension_paths(get_extension_notes_for_paths).await
}

#[tauri::command]
pub async fn save_extension_note(
    key: String,
    note: String,
    category: String,
    locked: bool,
    source: NoteSource,
) -> Result<NotesSnapshot, String> {
    super::with_extension_paths(move |paths| {
        save_extension_note_for_paths(paths, &key, &note, &category, locked, source)
    })
    .await
}

#[tauri::command]
pub async fn delete_extension_note(key: String) -> Result<NotesSnapshot, String> {
    super::with_extension_paths(move |paths| delete_extension_note_for_paths(paths, &key)).await
}

#[tauri::command]
pub async fn preview_extension_notes(
    request: OrganizeRequest,
) -> Result<OrganizePreview, OrganizeFailure> {
    let paths = AppPaths::detect().map_err(|err| OrganizeFailure {
        code: "PATHS".to_string(),
        message: "无法定位本机配置目录".to_string(),
        diagnostic: err,
        partial: Vec::new(),
    })?;
    preview_extension_notes_for_paths(&paths, request).await
}

#[tauri::command]
pub async fn apply_extension_notes(request: OrganizeApplyRequest) -> Result<NotesSnapshot, String> {
    super::with_extension_paths(move |paths| apply_extension_notes_for_paths(paths, request)).await
}

#[tauri::command]
pub async fn undo_extension_notes() -> Result<NotesSnapshot, String> {
    super::with_extension_paths(undo_extension_notes_for_paths).await
}
