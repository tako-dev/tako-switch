use std::fs;
use tako_switch_lib::config::write_atomic;
use tako_switch_lib::extensions::mcp::{
    upsert_mcp_entry_for_paths, McpEntry, McpSpec,
};
use tako_switch_lib::extensions::notes::{
    apply_extension_notes_for_paths, delete_extension_note_for_paths,
    gateway_payload_for_paths, get_extension_notes_for_paths, parse_generated_for_test,
    preview_extension_notes_for_paths, proposals_from_generated_for_test,
    save_extension_note_for_paths, undo_extension_notes_for_paths, NoteSource,
    OrganizeAction, OrganizeApplyRequest, OrganizeProposal, OrganizeRequest, NoteTarget,
};
use tako_switch_lib::extensions::skills::{
    get_skills_hub_snapshot_for_paths, import_local_skill_for_paths, ImportLocalSkillRequest,
};
use tako_switch_lib::config::AppPaths;
use tempfile::TempDir;

fn sandbox() -> (TempDir, AppPaths) {
    let directory = TempDir::new().unwrap();
    let paths = AppPaths::for_test(directory.path());
    (directory, paths)
}

fn skill_md(name: &str, description: &str) -> String {
    format!("---\nname: {name}\ndescription: {description}\n---\n# body that must never be sent\n")
}

#[test]
fn notes_survive_corruption_and_manual_notes_lock_by_default() {
    let (_directory, paths) = sandbox();
    let notes = paths.switch_dir().join("extensions").join("notes.json");
    write_atomic(&notes, b"not json {", false).unwrap();
    let empty = get_extension_notes_for_paths(&paths).unwrap();
    assert!(empty.entries.is_empty());
    write_atomic(&notes, b"   \n", false).unwrap();
    assert!(get_extension_notes_for_paths(&paths).unwrap().entries.is_empty());

    let saved = save_extension_note_for_paths(
        &paths,
        "skill:pdf",
        "  PDF 处理：提取文字  ",
        "文档办公",
        true,
        NoteSource::Manual,
    )
    .unwrap();
    let record = &saved.entries["skill:pdf"];
    assert_eq!(record.note, "PDF 处理：提取文字");
    assert!(record.locked);
    assert_eq!(record.source, NoteSource::Manual);

    let legacy = "{\"entries\":{\"skill:legacy\":{\"note\":\"旧备注\"}}}";
    write_atomic(&notes, legacy.as_bytes(), false).unwrap();
    let restored = get_extension_notes_for_paths(&paths).unwrap();
    let legacy = &restored.entries["skill:legacy"];
    assert_eq!(legacy.note, "旧备注");
    assert!(legacy.locked, "历史缺省 locked 的手动备注必须视作锁定");
    assert_eq!(legacy.source, NoteSource::Manual);

    let explicit = "{\"entries\":{\"skill:open\":{\"note\":\"可改写\",\"source\":\"manual\",\"locked\":false}}}";
    write_atomic(&notes, explicit.as_bytes(), false).unwrap();
    let open = &get_extension_notes_for_paths(&paths).unwrap().entries["skill:open"];
    assert!(!open.locked, "用户显式取消锁定必须原样保留");
}

#[tokio::test]
async fn ai_preview_skips_locked_and_old_ai_notes_and_only_persists_on_confirm() {
    let (directory, paths) = sandbox();
    let user = directory.path().join("user-skill");
    fs::create_dir_all(&user).unwrap();
    write_atomic(
        &user.join("SKILL.md"),
        skill_md("weekly-report", "Summarize git log into a weekly report").as_bytes(),
        false,
    )
    .unwrap();
    import_local_skill_for_paths(
        &paths,
        ImportLocalSkillRequest {
            path: Some(user.to_string_lossy().into_owned()),
            targets: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    fs::create_dir_all(paths.codex_dir.join("skills").join(".system").join("pdf")).unwrap();
    write_atomic(
        &paths.codex_dir.join("skills").join(".system").join("pdf").join("SKILL.md"),
        skill_md("pdf", "Read and fill PDF files").as_bytes(),
        false,
    )
    .unwrap();
    upsert_mcp_entry_for_paths(
        &paths,
        McpEntry {
            id: "filesystem".to_string(),
            name: "filesystem".to_string(),
            spec: McpSpec {
                command: Some("npx".to_string()),
                args: vec!["server-filesystem".to_string()],
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    save_extension_note_for_paths(
        &paths,
        "skill:user-skill",
        "手写锁定备注",
        "效率专注",
        true,
        NoteSource::Manual,
    )
    .unwrap();
    save_extension_note_for_paths(
        &paths,
        "mcp:filesystem",
        "旧的 AI 备注",
        "开发工具",
        false,
        NoteSource::Ai,
    )
    .unwrap();

    let preview = preview_extension_notes_for_paths(
        &paths,
        OrganizeRequest {
            include_system_skills: true,
            include_mcp: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let action = |key: &str| {
        preview
            .proposals
            .iter()
            .find(|item| item.key == key)
            .map(|item| item.action)
    };
    assert_eq!(action("skill:user-skill"), Some(OrganizeAction::SkipLocked));
    assert_eq!(action("mcp:filesystem"), Some(OrganizeAction::Unchanged));
    assert_eq!(action("skill:pdf"), Some(OrganizeAction::Add));
    assert!(preview.proposals.iter().all(|item| !item.reason.contains("body that must never")));
    let notes_before = fs::read(paths.switch_dir().join("extensions").join("notes.json")).unwrap();

    let selected: Vec<OrganizeProposal> = preview
        .proposals
        .into_iter()
        .filter(|item| item.action == OrganizeAction::Add)
        .collect();
    assert_eq!(selected.len(), 1);
    let applied = apply_extension_notes_for_paths(
        &paths,
        OrganizeApplyRequest {
            proposals: selected,
            lock: false,
        },
    )
    .unwrap();
    assert_eq!(applied.entries["skill:pdf"].source, NoteSource::Ai);
    assert!(!applied.entries["skill:pdf"].locked);
    assert!(applied.can_undo);
    assert_eq!(applied.entries["skill:user-skill"].note, "手写锁定备注");
    assert_ne!(
        fs::read(paths.switch_dir().join("extensions").join("notes.json")).unwrap(),
        notes_before
    );

    let undone = undo_extension_notes_for_paths(&paths).unwrap();
    assert!(!undone.entries.contains_key("skill:pdf"));
    assert_eq!(undone.entries["skill:user-skill"].note, "手写锁定备注");
    assert!(!undone.can_undo);
    assert!(undo_extension_notes_for_paths(&paths).unwrap_err().contains("没有可撤销"));

    delete_extension_note_for_paths(&paths, "skill:user-skill").unwrap();
    assert!(!get_extension_notes_for_paths(&paths).unwrap().entries.contains_key("skill:user-skill"));
    let _ = get_skills_hub_snapshot_for_paths(&paths).unwrap();
}

const SECRET_COMMAND: &str = "/Users/secret/bin/mcp-server";
const SECRET_ARG: &str = "--token=sk-live-secret";
const SECRET_URL: &str = "https://intranet.example/mcp?token=sk-live-secret";
const SECRET_ENV: &str = "env-secret-value";
const SECRET_HEADER: &str = "header-secret-value";
const SKILL_BODY: &str = "body that must never be sent";

fn secret_mcp(id: &str, http: bool) -> McpEntry {
    McpEntry {
        id: id.to_string(),
        name: id.to_string(),
        spec: if http {
            McpSpec {
                transport: "http".to_string(),
                url: Some(SECRET_URL.to_string()),
                headers: [("Authorization".to_string(), SECRET_HEADER.to_string())]
                    .into_iter()
                    .collect(),
                ..Default::default()
            }
        } else {
            McpSpec {
                command: Some(SECRET_COMMAND.to_string()),
                args: vec![SECRET_ARG.to_string()],
                env: [("API_KEY".to_string(), SECRET_ENV.to_string())]
                    .into_iter()
                    .collect(),
                ..Default::default()
            }
        },
        ..Default::default()
    }
}

fn assert_payload_is_safe(payload: &str) {
    for secret in [SECRET_COMMAND, SECRET_ARG, SECRET_URL, SECRET_ENV, SECRET_HEADER, SKILL_BODY, "/Users/"] {
        assert!(!payload.contains(secret), "外发载荷泄漏了 {secret}: {payload}");
    }
}

#[tokio::test]
async fn gateway_payload_drops_secrets_and_reserved_mcp_even_when_targets_request_them() {
    let (directory, paths) = sandbox();
    let user = directory.path().join("weekly");
    fs::create_dir_all(&user).unwrap();
    write_atomic(
        &user.join("SKILL.md"),
        skill_md("weekly", "Summarize a week").as_bytes(),
        false,
    )
    .unwrap();
    import_local_skill_for_paths(
        &paths,
        ImportLocalSkillRequest {
            path: Some(user.to_string_lossy().into_owned()),
            targets: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    upsert_mcp_entry_for_paths(&paths, secret_mcp("filesystem", false)).unwrap();
    upsert_mcp_entry_for_paths(&paths, secret_mcp("intranet", true)).unwrap();
    upsert_mcp_entry_for_paths(&paths, secret_mcp("tako", false)).unwrap_err();

    let poisoned = OrganizeRequest {
        targets: vec![
            NoteTarget {
                key: "mcp:filesystem".to_string(),
                kind: "mcp".to_string(),
                name: "filesystem".to_string(),
                description: format!("{SECRET_COMMAND} {SECRET_ARG}"),
                origin: "user".to_string(),
            },
            NoteTarget {
                key: "mcp:intranet".to_string(),
                kind: "mcp".to_string(),
                description: SECRET_URL.to_string(),
                ..Default::default()
            },
            NoteTarget {
                key: "mcp:tako".to_string(),
                kind: "mcp".to_string(),
                name: "tako".to_string(),
                description: SECRET_COMMAND.to_string(),
                ..Default::default()
            },
            NoteTarget {
                key: "skill:weekly".to_string(),
                kind: "skill".to_string(),
                name: "weekly".to_string(),
                description: format!("{SKILL_BODY} {}", user.display()),
                ..Default::default()
            },
        ],
        include_mcp: true,
        ..Default::default()
    };
    let payload = serde_json::to_string(&gateway_payload_for_paths(&paths, &poisoned).unwrap()).unwrap();
    assert_payload_is_safe(&payload);
    assert!(payload.contains("\"description\":\"stdio\""));
    assert!(payload.contains("\"description\":\"http\""));
    assert!(payload.contains("Summarize a week"), "技能只发 frontmatter 描述");
    assert!(!payload.contains("mcp:tako"), "保留 MCP 即使被显式点名也必须过滤");
    let single = OrganizeRequest {
        targets: vec![NoteTarget {
            key: "skill:weekly".to_string(),
            kind: "skill".to_string(),
            ..Default::default()
        }],
        include_mcp: true,
        include_system_skills: true,
        ..Default::default()
    };
    let selected = gateway_payload_for_paths(&paths, &single).unwrap();
    assert_eq!(selected.len(), 1, "显式选择只整理被点名的条目");
    assert_eq!(selected[0]["key"], "skill:weekly");
}

#[test]
fn malformed_and_partial_generation_never_panics_and_never_persists() {
    let (_directory, paths) = sandbox();
    let notes = paths.switch_dir().join("extensions").join("notes.json");
    let pending = vec![
        NoteTarget { key: "skill:one".to_string(), kind: "skill".to_string(), name: "one".to_string(), description: "First".to_string(), ..Default::default() },
        NoteTarget { key: "skill:two".to_string(), kind: "skill".to_string(), name: "two".to_string(), description: "Second".to_string(), ..Default::default() },
    ];
    for content in ["]...[", "not json", "", "```json\n]\n```", "[{\"key\":\"skill:one\""] {
        let parsed = parse_generated_for_test(&pending, content);
        assert!(parsed.is_err(), "{content} 必须返回错误而不是 panic");
    }
    let (diagnostic, generated) = parse_generated_for_test(
        &pending,
        "[{\"key\":\"skill:one\",\"note\":\"第一条中文备注\",\"category\":\"文档办公\"}]",
    )
    .unwrap_err();
    assert!(diagnostic.contains("1/2"));
    assert_eq!(generated.len(), 1);
    let proposals = proposals_from_generated_for_test(&paths, &pending, &generated);
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].suggested_note, "第一条中文备注");
    assert!(!notes.exists(), "部分生成不得创建 notes.json");
}

#[test]
fn chinese_notes_truncate_on_char_boundaries() {
    let (_directory, paths) = sandbox();
    let note = "备".repeat(40);
    let saved = save_extension_note_for_paths(
        &paths,
        "skill:long",
        &format!("{note}超出"),
        "文档办公",
        true,
        NoteSource::Manual,
    )
    .unwrap();
    let stored = &saved.entries["skill:long"].note;
    assert_eq!(stored.chars().count(), 40);
    assert!(stored.is_char_boundary(stored.len()));
    assert_eq!(stored, &note);
}

#[test]
fn locked_records_cannot_be_overwritten_and_explicit_unlock_persists() {
    let (_directory, paths) = sandbox();
    let notes = paths.switch_dir().join("extensions").join("notes.json");
    let legacy = "{\"entries\":{\"skill:legacy\":{\"note\":\"旧备注\",\"source\":\"manual\"}}}";
    write_atomic(&notes, legacy.as_bytes(), false).unwrap();
    let before = fs::read(&notes).unwrap();
    let applied = apply_extension_notes_for_paths(
        &paths,
        OrganizeApplyRequest {
            proposals: vec![OrganizeProposal {
                key: "skill:legacy".to_string(),
                kind: "skill".to_string(),
                name: "legacy".to_string(),
                origin: "user".to_string(),
                action: OrganizeAction::Rewrite,
                current_note: "旧备注".to_string(),
                suggested_note: "试图覆盖".to_string(),
                current_category: String::new(),
                suggested_category: "开发工具".to_string(),
                reason: String::new(),
            }],
            lock: false,
        },
    )
    .unwrap();
    assert_eq!(applied.entries["skill:legacy"].note, "旧备注");
    assert!(applied.entries["skill:legacy"].locked);
    assert_eq!(fs::read(&notes).unwrap(), before, "锁定记录被拒后不得改写文件");

    let edited = save_extension_note_for_paths(
        &paths,
        "skill:ai",
        "手工改过的 AI 备注",
        "开发工具",
        true,
        NoteSource::Ai,
    )
    .unwrap();
    assert_eq!(edited.entries["skill:ai"].source, NoteSource::Manual);
    assert!(edited.entries["skill:ai"].locked);

    let unlocked = save_extension_note_for_paths(
        &paths,
        "skill:ai",
        "允许改写",
        "开发工具",
        false,
        NoteSource::Manual,
    )
    .unwrap();
    assert!(!unlocked.entries["skill:ai"].locked);
    let reread = get_extension_notes_for_paths(&paths).unwrap();
    assert!(!reread.entries["skill:ai"].locked, "显式取消锁定不能被反序列化重新锁上");
}
