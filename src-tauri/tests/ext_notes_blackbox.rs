use std::fs;
use tako_switch_lib::config::write_atomic;
use tako_switch_lib::extensions::mcp::{
    upsert_mcp_entry_for_paths, McpEntry, McpSpec,
};
use tako_switch_lib::extensions::notes::{
    apply_extension_notes_for_paths, delete_extension_note_for_paths,
    get_extension_notes_for_paths, preview_extension_notes_for_paths,
    save_extension_note_for_paths, undo_extension_notes_for_paths, NoteSource,
    OrganizeAction, OrganizeApplyRequest, OrganizeProposal, OrganizeRequest,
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
    assert!(!legacy.locked);
    assert_eq!(legacy.source, NoteSource::Manual);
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
