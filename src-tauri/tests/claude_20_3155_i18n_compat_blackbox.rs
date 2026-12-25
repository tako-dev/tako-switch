use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use tako_switch_lib::adapters::antigravity_i18n::AsarArchive;
use tako_switch_lib::adapters::{
    builtin_ui_patch_version, inspect_claude_ui_patch, patch_claude_ui_for_paths,
    restore_claude_ui_for_paths, AppId, UiPatchStatus, CLAUDE_PATCH_GUARD_COMMENT,
};
use tako_switch_lib::config::AppPaths;
use tempfile::TempDir;

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn pack_asar(files: &[(&str, &[u8])]) -> (Vec<u8>, String) {
    let mut minimal = Vec::with_capacity(28);
    minimal.extend_from_slice(&4u32.to_le_bytes());
    minimal.extend_from_slice(&20u32.to_le_bytes());
    minimal.extend_from_slice(&16u32.to_le_bytes());
    minimal.extend_from_slice(&12u32.to_le_bytes());
    minimal.extend_from_slice(br#"{"files":{}}"#);
    let mut arc = AsarArchive::parse(&minimal).expect("parse minimal empty ASAR");
    for &(rel, bytes) in files {
        arc.set_file(rel, bytes.to_vec()).unwrap();
    }
    arc.pack().unwrap()
}

fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn build_claude_20_3155_bundle(bundle_dir: &Path) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let res_dir = bundle_dir.join("Contents").join("Resources");
    let macos_dir = bundle_dir.join("Contents").join("MacOS");
    let sig_dir = bundle_dir.join("Contents").join("_CodeSignature");
    fs::create_dir_all(&res_dir).unwrap();
    fs::create_dir_all(&macos_dir).unwrap();
    fs::create_dir_all(&sig_dir).unwrap();

    // 20.3155.1 app.asar: NO resources/frame/shell/frame-shell.html, +5 new keys + "Remote control"
    let app_en = r#"{
        "0JHh2hcen9": "copy your sign-in for {site} to {name}’s browser",
        "H2Nz3JToZB": "change one of its security settings",
        "ICWNrwklBY": "list the sites you’re signed into in {browser}, to bring them into this cloud session’s browser",
        "hJWBsyF96x": "Claude will copy your sign-in for {site} to {name}’s browser.",
        "pjnfqPcSWB": "Claude will change one of its security settings.",
        "cRVVOOCDhw": "Remote control",
        "kSettings": "Settings"
    }"#;
    let app_zh = r#"{
        "cRVVOOCDhw": "Remote control",
        "kSettings": "设置"
    }"#;
    let app_js = concat!(
        r#"const QVe={en:"en-US",de:"de-DE",fr:"fr-FR",ko:"ko-KR",ja:"ja-JP","es-419":"es-419","es-ES":"es-ES",it:"it-IT",hi:"hi-IN","pt-BR":"pt-BR","id-ID":"id-ID"};"#,
        r#"function sHe(f){return /[a-z]{2}-[A-Z]{2}/.test(f);}"#,
        r#"function dr(){return JSON.parse('{"version":"2.1.358","manifest":{"version":"2.1.358","platforms":{"win32-x64":{"binary":"claude.exe.zst","checksum":"3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047","size":133244463}},"baseUrl":"https://downloads.claude.ai/claude-code-releases"},"baseUrl":"https://downloads.claude.ai/claude-code-releases"}')}"#,
    );
    let (app_asar, app_hdr_json) = pack_asar(&[
        ("package.json", br#"{"name":"claude-desktop","version":"20.3155.1"}"#),
        ("resources/i18n/en-US.json", app_en.as_bytes()),
        ("resources/i18n/zh-Hans.json", app_zh.as_bytes()),
        (".vite/build/index.js", br#""use strict";require("./index.chunk-5xh687h2.js");"#),
        (".vite/build/index.chunk-5xh687h2.js", app_js.as_bytes()),
    ]);

    // 20.3155.1 ion-dist.asar:
    // - NO i18n/en-US.json! Only non-English catalogs (i18n/de-DE.json)
    // - Relocated frame-shell.html (8-char catalog hashes) + i18n/frame-shell/de-DE.json
    // - index.html with <meta name="i18n-catalogs" data-i18n-catalogs="...">
    // - JS chunks exercising all 3 extractor priorities + decoys + server-only fallback keys
    let ion_de = r#"{
        "auYj3lyf1+": "Anthropic-Telemetrie",
        "DERzDswRxp": "Um {memberName} zu {tierLabel} zu verschieben, benötigst du zusätzliche {tierLabel}-Plätze.",
        "mBkls7ptkE": "Befindet sich bereits in diesem Ordner.",
        "+6uMSOO3vH": "Diese Sitzung ist schreibgeschützt. Starte eine neue Sitzung, um deine Arbeit fortzusetzen.",
        "v5B0H7+gtE": "Keine Orte gefunden, die zu „{query}“ passen",
        "6q0CEepgEh": "{count, number} ausgewählt · {size}",
        "Aw9x40svdJ": "Sandbox hat {sites} blockiert",
        "HoO32qFLKt": "Zur Verbesserung unserer KI-Modelle beitragen:",
        "HXx+J2ojkF": "Erlaube, dass deine Chats und Coding-Sitzungen verwendet werden.",
        "unknownDeOnly99": "Nur Deutsch ohne englischen Quelltext"
    }"#;
    let ion_dyn_en = r#"{
        "5nUga8tagy": "Big coding tasks. Claude plans and runs the workflow.",
        "V79eYmgxZF": "Higher effort means more thorough responses, but takes longer and uses more tokens.",
        "eADSJD3H85": "For the most demanding cybersecurity and life sciences research",
        "h3SeopimZQ": "Not Claude"
    }"#;
    let ion_fs_de = r#"{
        "+/0iSmMfhD": "{connector} (unbenanntes Konto)",
        "fsAllowEdit": "Claude erlauben, dieses Artefakt zu ändern?",
        "0km0HZ4VXC": "Gleiches Dokument wie v{n}",
        "LUiQFbbGbW": "von {name}",
        "xeGrhBpkiy": "Ältere Versionen sind nicht mehr verfügbar"
    }"#;
    let index_html = r#"<!doctype html><html lang="en"><head><meta charset="UTF-8"><meta name="i18n-catalogs" data-i18n-catalogs="de-DE:4fedc4668e5b.b095b42c78b2,ja-JP:2dc4c2840253.a152cbc10d93" data-i18n-messages="63634"></head><body><div id="root"></div></body></html>"#;
    let frame_shell_html = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="frame-shell-i18n" data-shipped="en-US,de-DE,ja-JP" data-catalogs="de-DE:81cf7ceb,ja-JP:90601e59"></head><body></body></html>"#;
    let ion_js_main = concat!(
        // Whitelist + display map
        r#"const SUPPORTED=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];"#,
        r#"var cv={"en-US":{name:"English (United States)",localName:"English (United States)"},"id-ID":{name:"Indonesian",localName:"Indonesia"}};"#,
        // Decoy property map + array literal (must NEVER mismatch!)
        r#"var jH={XhBz9JhRHE:"allowed-surfaces","auYj3lyf1+":"anthropic-telemetry"};"#,
        r#"var Fb={onboarding:["HoO32qFLKt","HXx+J2ojkF","acrOozm08x"],decoyArr:["not-english-source","+6uMSOO3vH"]};"#,
        // Prio 1: object descriptor + nested values:{...} object descriptor
        r#"var jO=EO({defaultMessage:"Anthropic telemetry",id:"auYj3lyf1+"});"#,
        r#"var mv=EO({defaultMessage:"To move {memberName} to {tierLabel}, you need additional {tierLabel} seats.",values:{memberName:c,tierLabel:l},id:"DERzDswRxp"});"#,
        // Prio 2: compiled positional calls + multi-tuple defineMessages
        r#"function RW(e){return $Q(e,"It\u2019s in this folder now.","mBkls7ptkE")}"#,
        r#"var ro=UZ(ow,"This session is read-only. Start a new session to continue your work.","+6uMSOO3vH");"#,
        r#"var dm=defineMessages("noMatch","No places match \u201C{query}\u201D","v5B0H7+gtE");"#,
        // Prio 3: React Compiler hoisted variable pairs
        r#"function sel($,k,r){let c=gZ,C="{count, number} selected \u00B7 {size}",w="6q0CEepgEh",b=k.length;let a="Sandbox blocked {sites}",o="Aw9x40svdJ",s="Status";}"#,
    );
    let ion_js_fs = concat!(
        r#"const fs1={unnamedAccountOf:{id:"+/\x30iSmMfhD".replace("\\x30","0"),defaultMessage:"noop"}};"#,
        r#"const fs2={unnamedAccountOf:{id:"+/0iSmMfhD",defaultMessage:"{connector} (unnamed account)"}};"#,
        r#"const fs3=$Q(e,"Allow Claude to change this artifact?","fsAllowEdit");"#,
    );

    let (ion_asar, ion_hdr_json) = pack_asar(&[
        ("index.html", index_html.as_bytes()),
        ("frame-shell.html", frame_shell_html.as_bytes()),
        ("i18n/de-DE.json", ion_de.as_bytes()),
        ("i18n/dynamic/en-US.json", ion_dyn_en.as_bytes()),
        ("i18n/frame-shell/de-DE.json", ion_fs_de.as_bytes()),
        ("assets/v1/c6e269b25-BpHLsJuT.js", ion_js_main.as_bytes()),
        ("assets/v1/frame-shell-chrome-8cI_nLCB.js", ion_js_fs.as_bytes()),
    ]);

    let app_hdr_sha = sha256_hex(app_hdr_json.as_bytes());
    let ion_hdr_sha = sha256_hex(ion_hdr_json.as_bytes());
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleShortVersionString</key><string>20.3155.1</string>
<key>ElectronAsarIntegrity</key>
<dict>
  <key>Resources/app.asar</key>
  <dict><key>algorithm</key><string>SHA256</string><key>hash</key><string>{app_hdr_sha}</string></dict>
  <key>Resources/ion-dist.asar</key>
  <dict><key>algorithm</key><string>SHA256</string><key>hash</key><string>{ion_hdr_sha}</string></dict>
</dict>
</dict></plist>"#
    );
    let plist_bytes = plist.into_bytes();

    fs::write(res_dir.join("app.asar"), &app_asar).unwrap();
    fs::write(res_dir.join("ion-dist.asar"), &ion_asar).unwrap();
    fs::write(bundle_dir.join("Contents").join("Info.plist"), &plist_bytes).unwrap();
    fs::write(macos_dir.join("Claude"), b"BIN-20.3155.1").unwrap();
    fs::write(sig_dir.join("CodeResources"), b"SIG-20.3155.1").unwrap();

    (app_asar, ion_asar, plist_bytes)
}

#[test]
fn claude_20_3155_1_without_ion_en_us_patches_all_catalogs_and_restores_losslessly() {
    let tmp = TempDir::new().unwrap();
    let mut paths = AppPaths::for_test(tmp.path());
    let app_dir = tmp.path().join("Claude.app");
    let (orig_app, orig_ion, orig_plist) = build_claude_20_3155_bundle(&app_dir);
    paths.claude_app_override_dir = Some(app_dir.clone());

    // 1. Inspect must detect 20.3155.1 as Unpatched (NOT Unsupported despite missing i18n/en-US.json)
    let before = inspect_claude_ui_patch(&paths);
    assert_eq!(before.status, UiPatchStatus::Unpatched);

    // 2. Patch must succeed cleanly
    let patched = patch_claude_ui_for_paths(&paths).expect("patch 20.3155.1 must succeed");
    assert_eq!(patched.status, UiPatchStatus::Patched);
    assert!(patched.has_valid_backup);
    assert_eq!(
        patched.patch_version.as_deref(),
        Some(builtin_ui_patch_version(AppId::Claude))
    );

    let app_asar_bytes = fs::read(app_dir.join("Contents/Resources/app.asar")).unwrap();
    let ion_asar_bytes = fs::read(app_dir.join("Contents/Resources/ion-dist.asar")).unwrap();
    let app_arc = AsarArchive::parse(&app_asar_bytes).unwrap();
    let ion_arc = AsarArchive::parse(&ion_asar_bytes).unwrap();

    // 3. Verify app.asar 20.3155.1 newly added strings + upgraded "Remote control"
    let app_zh: Map<String, Value> =
        serde_json::from_slice(app_arc.get_file("resources/i18n/zh-Hans.json").unwrap()).unwrap();
    for key in [
        "0JHh2hcen9",
        "H2Nz3JToZB",
        "ICWNrwklBY",
        "hJWBsyF96x",
        "pjnfqPcSWB",
        "cRVVOOCDhw",
    ] {
        let val = app_zh.get(key).and_then(Value::as_str).unwrap();
        assert!(
            contains_cjk(val),
            "app.asar key {key} must be translated to Chinese, got {val:?}"
        );
    }
    assert_eq!(app_zh.get("cRVVOOCDhw").and_then(Value::as_str), Some("远程控制"));
    assert!(
        app_arc
            .get_file("resources/frame/shell/i18n/frame-shell/zh-Hans.json")
            .is_none(),
        "must not invent legacy app.asar frame-shell dir when relocated to ion-dist.asar"
    );

    // 4. Verify ion-dist.asar main i18n/zh-Hans.json across Prio 1 / Prio 2 / Prio 3 / Fallback / Decoy safety
    let ion_zh_bytes = ion_arc.get_file("i18n/zh-Hans.json").unwrap();
    let ion_zh: Map<String, Value> = serde_json::from_slice(ion_zh_bytes).unwrap();
    assert_ne!(
        ion_zh.get("auYj3lyf1+").and_then(Value::as_str),
        Some("allowed-surfaces"),
        "decoy property map must never poison FormatJS extraction"
    );
    assert_ne!(
        ion_zh.get("+6uMSOO3vH").and_then(Value::as_str),
        Some("not-english-source"),
        "array literal element must never be mistaken for positional helper argument"
    );
    for key in [
        "auYj3lyf1+",
        "DERzDswRxp",
        "mBkls7ptkE",
        "+6uMSOO3vH",
        "v5B0H7+gtE",
        "6q0CEepgEh",
        "Aw9x40svdJ",
        "HoO32qFLKt",
        "HXx+J2ojkF",
    ] {
        let val = ion_zh
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("missing extracted key {key} in i18n/zh-Hans.json"));
        assert!(
            contains_cjk(val),
            "ion-dist key {key} must be translated into Simplified Chinese, got {val:?}"
        );
    }
    assert_eq!(
        ion_zh.get("Aw9x40svdJ").and_then(Value::as_str),
        Some("沙盒已拦截 {sites}")
    );
    // Hypothetical key without English source must NOT leak German text into zh-Hans.json
    assert!(
        !ion_zh.contains_key("unknownDeOnly99"),
        "unrecoverable foreign-only key must be omitted so React-Intl falls back to inline English"
    );

    // 5. Verify ion-dist.asar dynamic/zh-Hans.json translates all 4 new 20.3155.1 dynamic keys
    let dyn_zh_bytes = ion_arc.get_file("i18n/dynamic/zh-Hans.json").unwrap();
    let dyn_zh: Map<String, Value> = serde_json::from_slice(dyn_zh_bytes).unwrap();
    for key in ["5nUga8tagy", "V79eYmgxZF", "eADSJD3H85", "h3SeopimZQ"] {
        let val = dyn_zh.get(key).and_then(Value::as_str).unwrap();
        assert!(
            contains_cjk(val),
            "dynamic key {key} must be translated to Chinese, got {val:?}"
        );
    }

    // 6. Verify relocated frame-shell in ion-dist.asar (8-char SHA-256 prefix matching existing entries)
    let fs_zh_bytes = ion_arc
        .get_file("i18n/frame-shell/zh-Hans.json")
        .expect("ion-dist.asar i18n/frame-shell/zh-Hans.json must be generated");
    let fs_zh_sha8 = &sha256_hex(fs_zh_bytes)[..8];
    let fs_zh: Map<String, Value> = serde_json::from_slice(fs_zh_bytes).unwrap();
    assert_eq!(
        fs_zh.get("+/0iSmMfhD").and_then(Value::as_str),
        Some("{connector}（未命名账户）")
    );
    assert_eq!(
        fs_zh.get("fsAllowEdit").and_then(Value::as_str),
        Some("允许 Claude 修改此 Artifact？")
    );
    assert_eq!(
        fs_zh.get("0km0HZ4VXC").and_then(Value::as_str),
        Some("与 v{n} 为同一文档")
    );
    assert_eq!(
        fs_zh.get("LUiQFbbGbW").and_then(Value::as_str),
        Some("由 {name} 创建")
    );
    assert_eq!(
        fs_zh.get("xeGrhBpkiy").and_then(Value::as_str),
        Some("旧版本已不再可用")
    );

    let fs_html = std::str::from_utf8(ion_arc.get_file("frame-shell.html").unwrap()).unwrap();
    assert!(fs_html.contains(r#"data-shipped="en-US,de-DE,ja-JP,zh-Hans""#));
    assert!(
        fs_html.contains(&format!("zh-Hans:{fs_zh_sha8}\"")),
        "frame-shell.html must append 8-char SHA-256 catalog entry, got: {fs_html}"
    );

    // 7. Verify index.html <meta name="i18n-catalogs"> registers zh-Hans:<base12>.<dyn12>
    let base_sha12 = &sha256_hex(ion_zh_bytes)[..12];
    let dyn_sha12 = &sha256_hex(dyn_zh_bytes)[..12];
    let patched_index_html = std::str::from_utf8(ion_arc.get_file("index.html").unwrap()).unwrap();
    assert!(
        patched_index_html.contains(&format!("zh-Hans:{base_sha12}.{dyn_sha12}\"")),
        "index.html must register zh-Hans:<base12>.<dyn12>, got: {patched_index_html}"
    );

    // 8. Verify JS whitelist guard comment once + idempotent second patch + byte-for-byte restore
    let patched_js =
        std::str::from_utf8(ion_arc.get_file("assets/v1/c6e269b25-BpHLsJuT.js").unwrap()).unwrap();
    assert_eq!(patched_js.matches(CLAUDE_PATCH_GUARD_COMMENT).count(), 1);

    let second = patch_claude_ui_for_paths(&paths).expect("idempotent second patch");
    assert_eq!(second.status, UiPatchStatus::Patched);

    let restored = restore_claude_ui_for_paths(&paths).expect("lossless restore");
    assert_eq!(restored.status, UiPatchStatus::Unpatched);
    assert_eq!(fs::read(app_dir.join("Contents/Resources/app.asar")).unwrap(), orig_app);
    assert_eq!(fs::read(app_dir.join("Contents/Resources/ion-dist.asar")).unwrap(), orig_ion);
    assert_eq!(fs::read(app_dir.join("Contents/Info.plist")).unwrap(), orig_plist);
}

#[test]
fn cross_generation_upgrade_19_39161_7_to_20_3155_1_and_corrupt_bundle_guard() {
    let tmp = TempDir::new().unwrap();
    let mut paths = AppPaths::for_test(tmp.path());
    let app_dir = tmp.path().join("Claude.app");
    let res_dir = app_dir.join("Contents/Resources");
    fs::create_dir_all(&res_dir).unwrap();

    // 1. Legacy 19.39161.7 layout (ion-dist has i18n/en-US.json, app.asar has frame-shell.html)
    let legacy_app_js = r#"const QVe={en:"en-US","ja-JP":"ja-JP","id-ID":"id-ID"};const r=/[a-z]{2}-[A-Z]{2}/;"#;
    let (legacy_app, _) = pack_asar(&[
        ("package.json", br#"{"version":"19.39161.7"}"#),
        ("resources/i18n/en-US.json", br#"{"k1":"Settings"}"#),
        (
            "resources/frame/shell/frame-shell.html",
            br#"<!doctype html><head><meta name="frame-shell-i18n" data-shipped="en-US,de-DE" data-catalogs="de-DE:0123456789ab"></head>"#,
        ),
        (
            "resources/frame/shell/i18n/frame-shell/de-DE.json",
            br#"{"k1":"Einstellungen"}"#,
        ),
        (".vite/build/index.js", legacy_app_js.as_bytes()),
    ]);
    let (legacy_ion, _) = pack_asar(&[
        ("i18n/en-US.json", br#"{"k1":"Settings","k2":"New chat"}"#),
        (
            "assets/v1/main.js",
            br#"const L=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];"#,
        ),
    ]);
    fs::write(res_dir.join("app.asar"), &legacy_app).unwrap();
    fs::write(res_dir.join("ion-dist.asar"), &legacy_ion).unwrap();
    paths.claude_app_override_dir = Some(app_dir.clone());

    assert_eq!(
        patch_claude_ui_for_paths(&paths).unwrap().status,
        UiPatchStatus::Patched
    );
    let legacy_patched_app = AsarArchive::parse(&fs::read(res_dir.join("app.asar")).unwrap()).unwrap();
    let legacy_fs_html = std::str::from_utf8(
        legacy_patched_app
            .get_file("resources/frame/shell/frame-shell.html")
            .unwrap(),
    )
    .unwrap();
    assert!(
        legacy_fs_html.contains(",zh-Hans:") && legacy_fs_html.split("zh-Hans:").nth(1).unwrap().starts_with(|c: char| c.is_ascii_hexdigit()),
        "legacy 12-char frame-shell catalog must continue working: {legacy_fs_html}"
    );

    // 2. Simulate official self-upgrade from 19.39161.7 -> 20.3155.1
    let (orig_20_app, orig_20_ion, _) = build_claude_20_3155_bundle(&app_dir);
    assert_eq!(
        inspect_claude_ui_patch(&paths).status,
        UiPatchStatus::OutdatedAfterUpgrade
    );

    // Re-patching refreshes backups and patches 20.3155.1 cleanly
    assert_eq!(
        patch_claude_ui_for_paths(&paths).unwrap().status,
        UiPatchStatus::Patched
    );
    restore_claude_ui_for_paths(&paths).unwrap();
    assert_eq!(fs::read(res_dir.join("app.asar")).unwrap(), orig_20_app);
    assert_eq!(fs::read(res_dir.join("ion-dist.asar")).unwrap(), orig_20_ion);

    // 3. Truly broken ion-dist.asar without ANY i18n catalog remains Unsupported
    let broken_dir = tmp.path().join("BrokenClaude.app");
    let broken_res = broken_dir.join("Contents/Resources");
    fs::create_dir_all(&broken_res).unwrap();
    let (empty_ion, _) = pack_asar(&[(
        "assets/v1/main.js",
        br#"const L=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];"#,
    )]);
    fs::write(broken_res.join("app.asar"), &legacy_app).unwrap();
    fs::write(broken_res.join("ion-dist.asar"), &empty_ion).unwrap();
    paths.claude_app_override_dir = Some(broken_dir);
    assert_eq!(
        inspect_claude_ui_patch(&paths).status,
        UiPatchStatus::Unsupported
    );
    assert!(patch_claude_ui_for_paths(&paths).is_err());
}
