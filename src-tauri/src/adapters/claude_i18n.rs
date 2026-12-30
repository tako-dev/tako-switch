use crate::adapters::antigravity_i18n::{
    quick_check_clean_backup_asar, sha256_hex, AsarArchive, AsarHeaderIndex, UiPatchInfo,
    UiPatchStatus, PATCH_MARKER_FILE,
};
use crate::adapters::i18n_packs::{
    effective_ui_patch_version, is_ui_patch_version_current, load_i18n_overlay_dict,
};
#[cfg(target_os = "macos")]
use crate::adapters::antigravity_i18n::resign_macos_outer_bundle_for;
#[cfg(target_os = "macos")]
use crate::adapters::asar_patch::{
    compute_electron_asar_integrity_digest_from_plist_file,
    patch_electron_integrity_digest_slots_in_file, scan_active_electron_integrity_digest_slots,
};
use crate::adapters::asar_patch::{
    cleanup_stale_ui_patch_temp_files, cleanup_stale_ui_patch_temp_siblings,
    commit_staged_bundle_writes_checked, format_ui_patch_block_error,
    inspect_electron_asar_integrity_fuse, make_msix_readonly_prompt,
    patch_windows_pe_asar_integrity, probe_bundle_write_access, read_bundle_file_checked,
    rollback_committed_bundle_writes, stage_bundle_file_checked, update_info_plist_asar_key_hash,
    windows_pe_asar_integrity_matches, windows_pe_asar_integrity_matches_file,
    write_bundle_file_checked, StagedBundleWrite,
};
#[cfg(target_os = "macos")]
use crate::adapters::asar_patch::run_command_with_timeout;
use crate::adapters::claude_i18n_catalog::{
    has_supported_ion_i18n_catalog, patch_archive_frame_shell_i18n,
    patch_ion_index_html_catalogs_meta, prepare_ion_catalog, translate_en_to_zh,
    FrameShellPatchSpec, IonResolvedCatalog,
};
#[cfg(test)]
use crate::adapters::claude_i18n_catalog::patch_frame_shell_html_meta;
#[cfg(test)]
use crate::adapters::claude_i18n_js_extract::extract_js_format_messages;
use crate::adapters::{AppId, DesktopAppAdapter};
use crate::config::{write_atomic, AppPaths};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

pub const CLAUDE_PATCH_GUARD_COMMENT: &str = "/* __TAKO_CLAUDE_ZH_PATCH_V1__ */";
// 2026-12-21 事故定案：彻底移除空状态"美化"CSS 注入，永不恢复。上游每周改版，输入区
// 内部 DOM 结构随时会变——任何针对 epitaxy 内部选择器的布局覆写（宽高/margin/gap）一旦
// 失配就会把输入框与底部控制栏拆裂（v19.39161.x：.epitaxy-prompt 底部 margin 覆写 +
// .w-80 宽度覆写导致输入区上下拆裂、控制栏贴边、发送按钮不可见）。即便是纯装饰问候语
// 也属越权设计覆写，上游自身已带问候语渲染，不值得再冒一次失配风险。
// 此处只保留按 style id 剥离老补丁残留的能力，确保存量用户重打补丁后被彻底清除。
const CLAUDE_UI_POLISH_STYLE_ID: &str = "tako-claude-code-landing-polish";

/// Bump this only when Claude Desktop's patch engine / injected script / polish CSS changes
/// independently of `claude_zh_dict.json` (dictionary edits auto-bump via content hash).
pub const CLAUDE_UI_PATCH_ENGINE_REV: u32 = 5;
pub const CLAUDE_ZH_DICT_RAW: &str = include_str!("claude_zh_dict.json");

const KNOWN_DYNAMIC_EN: &[(&str, &str)] = &[
    ("0gtp5o1nEE", "Complex, detailed work"),
    (
        "29OLd9bgWw",
        "Opus consumes usage limits faster than other models",
    ),
    ("2EcGZn58SU", "Auto thinking"),
    ("2qTZeZCPue", "Analysis tool"),
    ("4EGZ/Kv9qH", "Most efficient for everyday tasks"),
    ("4N8a6wReLf", "Best for math and coding challenges"),
    ("4RgMF5iUDm", "Extended"),
    (
        "5nUga8tagy",
        "Big coding tasks. Claude plans and runs the workflow.",
    ),
    ("6EhWLLZwj4", "Enable fast mode"),
    ("6eNkKSj+Er", "Web search"),
    ("8iuHf335Ey", "Always uses deep reasoning"),
    ("B4Nw7coGbc", "Adaptive"),
    ("BDqDM65MnU", "Adaptive thinking"),
    ("DvRKnnUSOG", "Thinking"),
    ("EGP6HJPOg+", "Most efficient for simpler tasks"),
    ("EpijVevLzK", "Fast mode"),
    (
        "GoDyM43G4X",
        "Claude uses its access to the web to improve answers when appropriate.",
    ),
    ("HoZQmASaw3", "Extra"),
    ("LCyVJcnXTZ", "Most capable for ambitious work"),
    ("MnpOJUobxY", "Thinks for more complex tasks"),
    (
        "N+VJI9Z0SU",
        "Upload CSVs for Claude to analyze quantitative data with high accuracy and create interactive data visualizations.",
    ),
    ("NKydG2KArY", "Extended"),
    ("PLBs+fqKwX", "Off"),
    ("QQ2UzmdmNN", "Light, casual tasks"),
    ("QimMWHgE5g", "Respond right away"),
    (
        "RaZ/cp/eey",
        "May use excessive tokens resulting in long response times and may hit token limits. Use sparingly for the hardest tasks.",
    ),
    ("U0mtsR78v2", "Medium"),
    (
        "V79eYmgxZF",
        "Higher effort means more thorough responses, but takes longer and uses more tokens.",
    ),
    ("XBURx2a572", "For complex work and everyday tasks"),
    ("XPiJIxyAVt", "Recommended"),
    ("Xads8RoR+/", "Default"),
    ("Xft0R8xbIB", "Low"),
    ("Yrtr74Rv+h", "For your toughest challenges"),
    ("Zk4EtKw26K", "Max"),
    ("Ztf14WwmNM", "Balanced for everyday work"),
    ("Zyu/cxL2/B", "Uses usage credits"),
    ("aWuhH8qI9/", "Think longer for complex tasks"),
    ("c42Iq1UBqb", "Extended"),
    (
        "dapWFrcWv4",
        "Higher effort means more thorough responses, but takes longer and uses your limits faster.",
    ),
    (
        "eADSJD3H85",
        "For the most demanding cybersecurity and life sciences research",
    ),
    ("eAZhflTduv", "Match thinking to complexity"),
    ("g8BKYKpvDv", "Can think for more complex tasks"),
    (
        "gRa9I5BFc2",
        "Opus draws down usage faster than other models",
    ),
    ("h3SeopimZQ", "Not Claude"),
    (
        "hahKOhzAYF",
        "Claude can search the internet to provide more up-to-date and relevant responses. Claude will automatically determine when to use web search if the topic requires current information. Web search is only available when using Claude 3.7 Sonnet.",
    ),
    ("mQRd+O9jEI", "Org default"),
    ("n6XZvuhMVT", "Fastest for quick answers"),
    ("oAk189A0OS", "Fast"),
    ("oLD1YKsL8P", "The hardest problems. Takes longest."),
    (
        "sA9kR2u6VC",
        "Claude can write and run code to process data, run analysis, and produce data visualizations in real time.",
    ),
    ("u8fFNy1Mu4", "Instant"),
    ("u8n5HzNZ2R", "Extended thinking"),
    ("vv9L/MN3/H", "High"),
    ("w+qTzeepxX", "Best for most use cases"),
    ("zdSx1K4VL2", "Quick replies to simple questions"),
];

const STANDARD_ION_LOCALES: &[&str] = &[
    "en-US", "de-DE", "fr-FR", "ko-KR", "ja-JP", "es-419", "es-ES", "it-IT", "hi-IN", "pt-BR",
    "id-ID",
];

fn claude_zh_dict() -> &'static HashMap<String, String> {
    static DICT: OnceLock<HashMap<String, String>> = OnceLock::new();
    DICT.get_or_init(|| serde_json::from_str(CLAUDE_ZH_DICT_RAW).unwrap_or_default())
}

fn load_effective_claude_zh_dict(paths: &AppPaths) -> Cow<'static, HashMap<String, String>> {
    let base = claude_zh_dict();
    if let Some(overlay) = load_i18n_overlay_dict(paths, AppId::Claude) {
        let mut merged = base.clone();
        merged.extend(overlay);
        Cow::Owned(merged)
    } else {
        Cow::Borrowed(base)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudePatchMarker {
    schema: u32,
    patch_version: String,
    original_asar_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_version: Option<String>,
    /// Loopback port baked into the Claude Code mirror base URL snippet.
    /// `None` means a legacy patch baked with the default port (18419).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gateway_port: Option<u16>,
}

fn marker_gateway_port_matches(marker: &ClaudePatchMarker, active_port: u16) -> bool {
    marker
        .gateway_port
        .unwrap_or(crate::agy_proxy::DEFAULT_GATEWAY_PORT)
        == active_port
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudePatchMeta {
    schema: u32,
    patch_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    app_version: Option<String>,
    original_app_asar_sha256: String,
    patched_app_asar_sha256: String,
    original_ion_asar_sha256: String,
    patched_ion_asar_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_win_exe_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    patched_win_exe_sha256: Option<String>,
}

#[derive(Debug, Clone)]
struct ResolvedClaudeTarget {
    app_asar_path: PathBuf,
    ion_asar_path: PathBuf,
    bundle_root: Option<PathBuf>,
    info_plist_path: Option<PathBuf>,
    macos_bin_path: Option<PathBuf>,
    code_resources_path: Option<PathBuf>,
    win_exe_path: Option<PathBuf>,
    app_version_hint: Option<String>,
}

enum ClaudeTargetResolution {
    NotInstalled,
    MsixReadOnly { root: PathBuf },
    MissingAsar { root: PathBuf },
    Found(Box<ResolvedClaudeTarget>),
}

fn ui_patch_backup_dir(paths: &AppPaths) -> PathBuf {
    paths.backups_dir("claude").join("ui_patch")
}

fn read_patch_meta(paths: &AppPaths) -> Option<ClaudePatchMeta> {
    let raw = fs::read(ui_patch_backup_dir(paths).join("patch-meta.json")).ok()?;
    serde_json::from_slice::<ClaudePatchMeta>(&raw).ok()
}

fn is_windowsapps_path(path: &Path) -> bool {
    path.to_string_lossy()
        .to_ascii_lowercase()
        .contains("windowsapps")
}

fn find_windows_claude_exe(dir: &Path) -> Option<PathBuf> {
    for name in ["Claude.exe", "claude.exe"] {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn parse_numeric_version_components(ver: &str) -> Vec<u64> {
    ver.split(['.', '-', '_'])
        .filter_map(|seg| {
            let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                None
            } else {
                digits.parse::<u64>().ok()
            }
        })
        .collect()
}

fn resolve_target_from_dir(root: &Path, version_hint: Option<String>) -> ClaudeTargetResolution {
    if is_windowsapps_path(root) {
        return ClaudeTargetResolution::MsixReadOnly {
            root: root.to_path_buf(),
        };
    }

    if !root.exists() {
        return ClaudeTargetResolution::NotInstalled;
    }

    let base_dir = if root.is_file() {
        root.parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf())
    } else {
        root.to_path_buf()
    };

    // 1. macOS .app bundle
    let is_macos_bundle = base_dir
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        || base_dir.join("Contents").join("Resources").join("app.asar").is_file()
        || base_dir.join("Contents").is_dir();

    if is_macos_bundle {
        let res_dir = base_dir.join("Contents").join("Resources");
        let app_asar = res_dir.join("app.asar");
        let ion_asar = res_dir.join("ion-dist.asar");
        if !app_asar.is_file() || !ion_asar.is_file() {
            return ClaudeTargetResolution::MissingAsar { root: base_dir };
        }
        return ClaudeTargetResolution::Found(Box::new(ResolvedClaudeTarget {
            app_asar_path: app_asar,
            ion_asar_path: ion_asar,
            bundle_root: Some(base_dir.clone()),
            info_plist_path: Some(base_dir.join("Contents").join("Info.plist")),
            macos_bin_path: Some(base_dir.join("Contents").join("MacOS").join("Claude")),
            code_resources_path: Some(
                base_dir
                    .join("Contents")
                    .join("_CodeSignature")
                    .join("CodeResources"),
            ),
            win_exe_path: None,
            app_version_hint: version_hint,
        }));
    }

    // 2. Windows Squirrel app-* layout (numeric semver descending)
    if let Ok(entries) = fs::read_dir(&base_dir) {
        let mut squirrel_dirs: Vec<(Vec<u64>, String, PathBuf, String)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if let Some(ver_suffix) = lower.strip_prefix("app-") {
                let raw_suffix = name[name.len() - ver_suffix.len()..].to_string();
                let res = path.join("resources");
                if res.join("app.asar").is_file() && res.join("ion-dist.asar").is_file() {
                    let nums = parse_numeric_version_components(&raw_suffix);
                    squirrel_dirs.push((nums, name, path, raw_suffix));
                }
            }
        }
        squirrel_dirs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        if let Some((_, _, app_dir, ver_suffix)) = squirrel_dirs.into_iter().next() {
            let res = app_dir.join("resources");
            let win_exe_path = find_windows_claude_exe(&app_dir);
            return ClaudeTargetResolution::Found(Box::new(ResolvedClaudeTarget {
                app_asar_path: res.join("app.asar"),
                ion_asar_path: res.join("ion-dist.asar"),
                bundle_root: None,
                info_plist_path: None,
                macos_bin_path: None,
                code_resources_path: None,
                win_exe_path,
                app_version_hint: version_hint.or(Some(ver_suffix)),
            }));
        }
    }

    // 3. Direct resources/ layout (<dir>/resources/{app.asar, ion-dist.asar})
    let res_dir = base_dir.join("resources");
    if res_dir.join("app.asar").is_file() && res_dir.join("ion-dist.asar").is_file() {
        return ClaudeTargetResolution::Found(Box::new(ResolvedClaudeTarget {
            app_asar_path: res_dir.join("app.asar"),
            ion_asar_path: res_dir.join("ion-dist.asar"),
            bundle_root: None,
            info_plist_path: None,
            macos_bin_path: None,
            code_resources_path: None,
            win_exe_path: find_windows_claude_exe(&base_dir),
            app_version_hint: version_hint,
        }));
    }

    // 4. Flat layout (<dir>/{app.asar, ion-dist.asar})
    if base_dir.join("app.asar").is_file() && base_dir.join("ion-dist.asar").is_file() {
        let win_exe_path = find_windows_claude_exe(&base_dir).or_else(|| {
            base_dir
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.eq_ignore_ascii_case("resources"))
                .and_then(|_| base_dir.parent())
                .and_then(find_windows_claude_exe)
        });
        return ClaudeTargetResolution::Found(Box::new(ResolvedClaudeTarget {
            app_asar_path: base_dir.join("app.asar"),
            ion_asar_path: base_dir.join("ion-dist.asar"),
            bundle_root: None,
            info_plist_path: None,
            macos_bin_path: None,
            code_resources_path: None,
            win_exe_path,
            app_version_hint: version_hint,
        }));
    }

    ClaudeTargetResolution::MissingAsar { root: base_dir }
}

fn resolve_claude_target(paths: &AppPaths) -> ClaudeTargetResolution {
    if let Some(ref override_dir) = paths.claude_app_override_dir {
        return resolve_target_from_dir(override_dir, None);
    }

    // Never touch host /Applications/Claude.app in test sandboxes without explicit override.
    if paths.is_test {
        return ClaudeTargetResolution::NotInstalled;
    }

    let install = super::claude::ClaudeAdapter.detect_install(paths);
    if !install.installed {
        return ClaudeTargetResolution::NotInstalled;
    }

    let Some(raw_path) = install.install_path else {
        return ClaudeTargetResolution::NotInstalled;
    };
    let path_buf = PathBuf::from(&raw_path);

    if install
        .install_kind
        .as_deref()
        .is_some_and(|k| k.eq_ignore_ascii_case("msix"))
        || is_windowsapps_path(&path_buf)
    {
        return ClaudeTargetResolution::MsixReadOnly { root: path_buf };
    }

    resolve_target_from_dir(&path_buf, install.version)
}

#[derive(Debug, PartialEq, Eq)]
struct IcuProfile {
    vars: BTreeSet<String>,
    complex_kinds: BTreeMap<String, String>,
    tags: BTreeSet<String>,
}

fn is_valid_icu_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.contains('{')
        && !s.contains('}')
        && !s.chars().any(|c| c.is_whitespace())
}

fn extract_icu_vars_and_kinds(
    input: &str,
    vars: &mut BTreeSet<String>,
    complex_kinds: &mut BTreeMap<String, String>,
    record_complex: bool,
) -> bool {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut pos = 0usize;
    let mut depth = 0usize;
    let mut block_start = 0usize;

    while pos < chars.len() {
        let (idx, ch) = chars[pos];
        // Respect ICU MessageFormat single-quote escaping (`'{'`, `'}'`, `'<'`, `''`)
        // at top level so literal braces like `should start with '{'` validate cleanly.
        if ch == '\'' && depth == 0 {
            if let Some(&(_, next_ch)) = chars.get(pos + 1) {
                if next_ch == '\'' {
                    pos += 2;
                    continue;
                }
                if matches!(next_ch, '{' | '}' | '<') {
                    pos += 2;
                    while pos < chars.len() {
                        if chars[pos].1 == '\'' {
                            if chars.get(pos + 1).is_some_and(|&(_, c)| c == '\'') {
                                pos += 2;
                                continue;
                            }
                            pos += 1;
                            break;
                        }
                        pos += 1;
                    }
                    continue;
                }
            }
        }
        if ch == '{' {
            if depth == 0 {
                block_start = idx + ch.len_utf8();
            }
            depth += 1;
        } else if ch == '}' {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            if depth == 0 {
                let inner = &input[block_start..idx];
                let mut parts = inner.splitn(3, ',');
                let var_name = parts.next().unwrap_or("").trim();
                if !is_valid_icu_ident(var_name) {
                    return false;
                }
                vars.insert(var_name.to_string());

                if let Some(fmt_raw) = parts.next() {
                    let fmt_kind = fmt_raw.trim().to_ascii_lowercase();
                    if matches!(fmt_kind.as_str(), "plural" | "select" | "selectordinal") {
                        if record_complex {
                            complex_kinds.insert(var_name.to_string(), fmt_kind.clone());
                        }
                        let Some(arms_str) = parts.next() else {
                            return false;
                        };
                        if !parse_icu_arms(arms_str, vars, complex_kinds) {
                            return false;
                        }
                    } else if !fmt_kind.is_empty()
                        && record_complex
                        && matches!(fmt_kind.as_str(), "number" | "date" | "time")
                    {
                        complex_kinds.insert(var_name.to_string(), fmt_kind);
                    }
                }
            }
        }
        pos += 1;
    }

    depth == 0
}

fn parse_icu_arms(
    arms: &str,
    vars: &mut BTreeSet<String>,
    complex_kinds: &mut BTreeMap<String, String>,
) -> bool {
    let mut depth = 0usize;
    let mut arm_start = 0usize;
    let mut saw_arm = false;

    for (idx, ch) in arms.char_indices() {
        if ch == '{' {
            if depth == 0 {
                arm_start = idx + ch.len_utf8();
            }
            depth += 1;
        } else if ch == '}' {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            if depth == 0 {
                saw_arm = true;
                let arm_body = &arms[arm_start..idx];
                if !extract_icu_vars_and_kinds(arm_body, vars, complex_kinds, false) {
                    return false;
                }
            }
        }
    }

    depth == 0 && saw_arm
}

fn extract_xml_tags(input: &str) -> Option<BTreeSet<String>> {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut tags = BTreeSet::new();
    let mut stack: Vec<String> = Vec::new();

    while i < bytes.len() {
        // Skip ICU single-quoted literals like `'<device>'` or `'{'` so CLI placeholders
        // inside quotes are not misinterpreted as unclosed FormatJS XML tags.
        if bytes[i] == b'\'' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                i += 2;
                continue;
            }
            if i + 1 < bytes.len() && matches!(bytes[i + 1], b'<' | b'{' | b'}') {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == b'\'' {
                        if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                continue;
            }
        }
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let start = i + 1;
        if start >= bytes.len() {
            break;
        }
        let is_close = bytes[start] == b'/';
        let name_start = if is_close { start + 1 } else { start };
        if name_start >= bytes.len() || !bytes[name_start].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let mut j = name_start + 1;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
        {
            j += 1;
        }
        let tag_name = std::str::from_utf8(&bytes[name_start..j]).ok()?;
        let mut k = j;
        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        let is_self_closing = !is_close && k < bytes.len() && bytes[k] == b'/';
        if is_self_closing {
            k += 1;
        }
        if k < bytes.len() && bytes[k] == b'>' {
            tags.insert(tag_name.to_string());
            if !is_self_closing {
                if is_close {
                    let open = stack.pop()?;
                    if open != tag_name {
                        return None;
                    }
                } else {
                    stack.push(tag_name.to_string());
                }
            }
            i = k + 1;
            continue;
        }
        i += 1;
    }

    if !stack.is_empty() {
        return None;
    }
    Some(tags)
}

fn build_icu_profile(s: &str) -> Option<IcuProfile> {
    let mut vars = BTreeSet::new();
    let mut complex_kinds = BTreeMap::new();
    if !extract_icu_vars_and_kinds(s, &mut vars, &mut complex_kinds, true) {
        return None;
    }
    let tags = extract_xml_tags(s)?;
    Some(IcuProfile {
        vars,
        complex_kinds,
        tags,
    })
}

/// Validates that a candidate Simplified Chinese FormatJS / ICU translation preserves
/// balanced `{}` braces, identical ICU placeholder names & plural/select/number kinds,
/// and identical balanced XML/HTML rich-text tags (`<a>`, `<link>`, `<kbd>`, etc.).
pub fn validate_icu_compatibility(en: &str, zh: &str) -> bool {
    let Some(en_profile) = build_icu_profile(en) else {
        return false;
    };
    let Some(zh_profile) = build_icu_profile(zh) else {
        return false;
    };
    en_profile == zh_profile
}

fn extract_asar_header_sha256(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() < 16 {
        return Err("ASAR 文件过短，不足 16 字节头部".to_string());
    }
    let strlen = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let json_end = 16usize
        .checked_add(strlen)
        .ok_or_else(|| "ASAR 头部 JSON 长度溢出".to_string())?;
    if json_end > bytes.len() {
        return Err("ASAR 头部 JSON 越界".to_string());
    }
    Ok(sha256_hex(&bytes[16..json_end]))
}

/// Read only the ASAR header JSON from disk and hash it (matches Electron's ASAR integrity value).
fn read_asar_header_sha256(path: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let mut file = fs::File::open(path)
        .map_err(|e| format!("打开 ASAR 文件 {} 失败: {e}", path.display()))?;
    let mut prefix = [0u8; 16];
    file.read_exact(&mut prefix)
        .map_err(|e| format!("读取 ASAR 头部失败: {e}"))?;
    let strlen = u32::from_le_bytes([prefix[12], prefix[13], prefix[14], prefix[15]]) as usize;
    if strlen > 64 * 1024 * 1024 {
        return Err("ASAR 头部 JSON 体积异常过大".to_string());
    }
    let mut header = vec![0u8; strlen];
    file.read_exact(&mut header)
        .map_err(|e| format!("读取 ASAR 头部 JSON 失败: {e}"))?;
    Ok(sha256_hex(&header))
}

#[derive(Clone, PartialEq, Eq)]
struct CachedWindowsExeIntegrity {
    exe_path: PathBuf,
    len: u64,
    mtime: Option<SystemTime>,
    app_header_sha: String,
    ion_header_sha: String,
    edge_hash: String,
}

fn windows_exe_integrity_cache(
) -> &'static Mutex<Option<(CachedWindowsExeIntegrity, bool)>> {
    static CACHE: OnceLock<Mutex<Option<(CachedWindowsExeIntegrity, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn windows_exe_edge_fingerprint(path: &Path, len: u64) -> Option<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let head_len = len.min(4096) as usize;
    let tail_len = len.min(64 * 1024) as usize;
    let mut sample = Vec::with_capacity(head_len + tail_len);
    let mut head = vec![0u8; head_len];
    file.read_exact(&mut head).ok()?;
    sample.extend_from_slice(&head);
    if len > tail_len as u64 {
        file.seek(SeekFrom::Start(len - tail_len as u64)).ok()?;
    } else {
        file.seek(SeekFrom::Start(0)).ok()?;
    }
    let mut tail = vec![0u8; tail_len];
    file.read_exact(&mut tail).ok()?;
    sample.extend_from_slice(&tail);
    Some(sha256_hex(&sample))
}

/// Check that the on-disk Windows `claude.exe` embedded ASAR integrity hashes match the current
/// ASAR header hashes (returns `true` when the executable is absent or the fuse is off).
/// Results are cached by file length/mtime/edge fingerprint so dashboard refreshes do not
/// re-scan the ~250 MB executable on every snapshot.
fn windows_claude_exe_integrity_matches_headers(
    target: &ResolvedClaudeTarget,
    app_header_sha: &str,
    ion_header_sha: &str,
    allow_cache: bool,
) -> bool {
    let Some(ref exe_path) = target.win_exe_path else {
        return true;
    };
    if !exe_path.is_file() {
        return true;
    }
    let cache_key = if allow_cache {
        fs::metadata(exe_path).ok().and_then(|meta| {
            let len = meta.len();
            let edge_hash = windows_exe_edge_fingerprint(exe_path, len)?;
            Some(CachedWindowsExeIntegrity {
                exe_path: exe_path.clone(),
                len,
                mtime: meta.modified().ok(),
                app_header_sha: app_header_sha.to_string(),
                ion_header_sha: ion_header_sha.to_string(),
                edge_hash,
            })
        })
    } else {
        None
    };
    if let Some(ref key) = cache_key {
        let guard = windows_exe_integrity_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((cached_key, cached_ok)) = guard.as_ref() {
            if cached_key == key {
                return *cached_ok;
            }
        }
    }
    let ok = windows_pe_asar_integrity_matches_file(
        exe_path,
        &[
            ("resources/app.asar", app_header_sha),
            ("resources/ion-dist.asar", ion_header_sha),
        ],
    )
    .unwrap_or(false);
    if let Some(key) = cache_key {
        let mut guard = windows_exe_integrity_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = Some((key, ok));
    }
    ok
}

fn windows_pe_bytes_match_headers(
    exe_bytes: &[u8],
    app_header_sha: &str,
    ion_header_sha: &str,
) -> bool {
    windows_pe_asar_integrity_matches(
        exe_bytes,
        &[
            ("resources/app.asar", app_header_sha),
            ("resources/ion-dist.asar", ion_header_sha),
        ],
    )
}

/// Pick the executable bytes that carry the clean ASAR header hashes so re-patching is
/// deterministic even if the on-disk exe is already patched or the `.orig` backup is stale.
fn select_clean_windows_exe_bytes<'a>(
    exe_path: &Path,
    backup_dir: &Path,
    app_header_sha: &str,
    ion_header_sha: &str,
    pre_op_bytes: Option<&'a [u8]>,
) -> Result<Option<Cow<'a, [u8]>>, String> {
    let current_bytes: Option<Cow<'a, [u8]>> = match pre_op_bytes {
        Some(bytes) => Some(Cow::Borrowed(bytes)),
        None if exe_path.is_file() => Some(Cow::Owned(read_bundle_file_checked(
            AppId::Claude,
            "patch",
            exe_path,
        )?)),
        None => None,
    };
    if let Some(ref cur) = current_bytes {
        if windows_pe_bytes_match_headers(cur, app_header_sha, ion_header_sha) {
            return Ok(current_bytes);
        }
    }
    // Only read the `.orig` backup when the on-disk executable cannot serve as the clean base.
    let orig_exe_path = backup_dir.join("Claude.exe.orig");
    if orig_exe_path.is_file() {
        let orig = fs::read(&orig_exe_path)
            .map_err(|e| format!("读取 {} 失败: {e}", orig_exe_path.display()))?;
        if windows_pe_bytes_match_headers(&orig, app_header_sha, ion_header_sha)
            || current_bytes.is_none()
        {
            return Ok(Some(Cow::Owned(orig)));
        }
    }
    Ok(current_bytes)
}

fn read_archive_app_version(archive: &AsarArchive) -> Option<String> {
    let pkg = archive.get_file("package.json")?;
    let val: Value = serde_json::from_slice(pkg).ok()?;
    val.get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn verify_clean_backup_file(
    paths: &AppPaths,
    backup_filename: &str,
    expected_sha256: &str,
) -> Result<Vec<u8>, String> {
    if expected_sha256.trim().is_empty() {
        return Err(format!("备份元数据缺少 {backup_filename} 对应的 SHA-256"));
    }
    let orig_path = ui_patch_backup_dir(paths).join(backup_filename);
    if !orig_path.is_file() {
        return Err(format!("缺少 {backup_filename} 原始备份文件"));
    }
    let bytes = fs::read(&orig_path)
        .map_err(|e| format!("读取原始备份 {} 失败: {e}", orig_path.display()))?;
    let actual_sha = sha256_hex(&bytes);
    if !actual_sha.eq_ignore_ascii_case(expected_sha256.trim()) {
        return Err(format!(
            "原始备份 {backup_filename} SHA-256 校验不一致（期望 {}，实际 {}）",
            expected_sha256, actual_sha
        ));
    }
    let parsed = AsarArchive::parse(&bytes)?;
    if parsed.get_file(PATCH_MARKER_FILE).is_some() {
        return Err(format!(
            "备份文件 {backup_filename} 异常包含补丁标识，拒绝使用已污染备份"
        ));
    }
    Ok(bytes)
}

fn find_matching_delim(bytes: &[u8], open_idx: usize, open_ch: u8, close_ch: u8) -> Option<usize> {
    if bytes.get(open_idx).copied() != Some(open_ch) {
        return None;
    }
    let mut depth = 0usize;
    let mut i = open_idx;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let ch = bytes[i];
        if let Some(q) = quote {
            if ch == b'\\' {
                i += 2;
                continue;
            }
            if ch == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if ch == b'\'' || ch == b'"' || ch == b'`' {
            quote = Some(ch);
            i += 1;
            continue;
        }
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn find_enclosing_brace_open(bytes: &[u8], pos: usize) -> Option<usize> {
    let mut depth = 0isize;
    let mut i = pos;
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => depth += 1,
            b'{' => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn patch_app_asar_desktop_intl_js(raw: &str) -> (String, bool) {
    if raw.contains(CLAUDE_PATCH_GUARD_COMMENT) {
        return (raw.to_string(), false);
    }

    let mut out = raw.to_string();
    let mut changed = false;

    // 1. Add zh-Hans/zh mappings to DesktopIntl locale map containing en:"en-US" (or "en":"en-US"), "ja-JP", and "id-ID".
    let needles = [
        "en:\"en-US\"",
        "\"en\":\"en-US\"",
        "en: \"en-US\"",
        "\"en\": \"en-US\"",
        "en:'en-US'",
        "'en':'en-US'",
    ];
    let mut search_from = 0usize;
    while search_from < out.len() {
        let next_match = needles
            .iter()
            .filter_map(|needle| out[search_from..].find(needle).map(|rel| (search_from + rel, *needle)))
            .min_by_key(|(pos, _)| *pos);
        let Some((match_pos, needle)) = next_match else {
            break;
        };
        let bytes = out.as_bytes();
        if let Some(open_idx) = find_enclosing_brace_open(bytes, match_pos) {
            if let Some(close_idx) = find_matching_delim(bytes, open_idx, b'{', b'}') {
                let obj_slice = &out[open_idx..=close_idx];
                if obj_slice.contains("ja-JP")
                    && obj_slice.contains("id-ID")
                    && !obj_slice.contains("zh-Hans")
                {
                    let inner_trim = out[open_idx + 1..close_idx].trim_end();
                    let sep = if inner_trim.ends_with(',') { "" } else { "," };
                    let injection = format!(
                        r#"{sep}"zh-Hans":"zh-Hans",zh:"zh-Hans","zh-CN":"zh-Hans","zh-SG":"zh-Hans""#
                    );
                    out.insert_str(close_idx, &injection);
                    changed = true;
                    search_from = close_idx + injection.len() + 1;
                    continue;
                }
            }
        }
        search_from = match_pos + needle.len();
    }

    // 2. Relax sHe() locale filename regex /[a-z]{2}-[A-Z]{2}/ -> /[a-z]{2,3}-[A-Za-z0-9]{2,8}/
    // so zh-Hans.json and es-419.json pass alongside en-US.json.
    if out.contains("[a-z]{2}-[A-Z]{2}") {
        out = out.replace("[a-z]{2}-[A-Z]{2}", "[a-z]{2,3}-[A-Za-z0-9]{2,8}");
        changed = true;
    }

    if changed {
        (format!("{CLAUDE_PATCH_GUARD_COMMENT}\n{out}"), true)
    } else {
        (out, false)
    }
}

const CLAUDE_CODE_BASE_URL_JSON_PREFIX: &str =
    r#""baseUrl":"https://downloads.claude.ai/claude-code-releases"#;
const CLAUDE_CODE_BASE_URL_JSON_PROP_TEMPLATE: &str = r#""baseUrl":"'+((()=>{try{return require("electron").app.getPath("userData").replaceAll("\\","/").replace(/\/+$/,"").toLowerCase().endsWith("/claude-3p")?"http://127.0.0.1:__PORT__/claude-code-releases__SUFFIX__":"https://downloads.claude.ai/claude-code-releases__SUFFIX__"}catch{return"https://downloads.claude.ai/claude-code-releases__SUFFIX__"}})())+'""#;

fn is_valid_claude_code_base_url_suffix(suffix: &str) -> bool {
    if suffix.is_empty() {
        return true;
    }
    if !suffix.starts_with('/') || suffix.ends_with('/') || suffix.len() > 160 {
        return false;
    }
    for seg in suffix[1..].split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return false;
        }
        if !seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return false;
        }
    }
    true
}

fn is_inside_single_quoted_json_parse(raw: &str, match_pos: usize) -> bool {
    let mut lookback_start = match_pos.saturating_sub(32 * 1024);
    while lookback_start < match_pos && !raw.is_char_boundary(lookback_start) {
        lookback_start += 1;
    }
    let prefix = &raw[lookback_start..match_pos];
    let Some(parse_rel) = prefix.rfind("JSON.parse('") else {
        return false;
    };
    let between = &prefix[parse_rel + "JSON.parse('".len()..];
    // Strip any previously-injected dynamic baseUrl concat snippets (`'+((()=>{...})())+'`)
    // so partially-patched bundles (where only the 1st of two `baseUrl` keys was patched)
    // still recognize subsequent `baseUrl` properties inside the same `JSON.parse('...')`.
    let mut rest = between;
    let mut cleaned = String::with_capacity(between.len());
    while let Some(inj_start) = rest.find("'+((()=>{") {
        cleaned.push_str(&rest[..inj_start]);
        let after = &rest[inj_start + "'+((()=>{".len()..];
        let Some(inj_end) = after.find("})())+'") else {
            return false;
        };
        rest = &after[inj_end + "})())+'".len()..];
    }
    cleaned.push_str(rest);

    let mut escaped = false;
    for ch in cleaned.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' {
            return false;
        }
    }
    true
}

/// Rewrites ALL occurrences of Claude Desktop's embedded `claude-code-releases` `baseUrl`
/// inside `JSON.parse('...')` (both `manifest.baseUrl` and top-level `baseUrl`, with or
/// without channel/commit subpaths like `/rc/<sha>`) so Tako (3P / `Claude-3p`) mode
/// downloads Claude Code CLI through the local Tako gateway
/// (`http://127.0.0.1:18419/claude-code-releases<suffix>`, China CDN mirror with official
/// upstream fallback), while Official (1P) mode continues using
/// `https://downloads.claude.ai/claude-code-releases<suffix>` directly.
fn rewrite_injected_claude_code_mirror_port(raw: &str, active_port: u16) -> (String, bool) {
    let needle = r#"endsWith("/claude-3p")?"http://127.0.0.1:"#;
    let active = active_port.to_string();
    let mut out = String::with_capacity(raw.len());
    let mut cursor = 0usize;
    let mut changed = false;
    while let Some(rel) = raw[cursor..].find(needle) {
        let start = cursor + rel;
        let port_start = start + needle.len();
        let rest = &raw[port_start..];
        let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_len == 0 || rest.as_bytes().get(digits_len) != Some(&b'/') {
            out.push_str(&raw[cursor..port_start]);
            cursor = port_start;
            continue;
        }
        let port_str = &rest[..digits_len];
        out.push_str(&raw[cursor..port_start]);
        if port_str != active && port_str.parse::<u16>().is_ok() {
            out.push_str(&active);
            changed = true;
        } else {
            out.push_str(port_str);
        }
        cursor = port_start + digits_len;
    }
    out.push_str(&raw[cursor..]);
    (out, changed)
}

#[cfg(test)]
fn patch_claude_code_mirror_base_url(raw: &str) -> (String, bool) {
    patch_claude_code_mirror_base_url_for_port(raw, crate::agy_proxy::active_gateway_port())
}

fn patch_claude_code_mirror_base_url_for_port(raw: &str, gateway_port: u16) -> (String, bool) {
    let (normalized, mut changed) = rewrite_injected_claude_code_mirror_port(raw, gateway_port);
    let source = normalized.as_str();
    let mut out = String::with_capacity(source.len() + 768);
    let mut cursor = 0usize;

    while let Some(rel_pos) = source[cursor..].find(CLAUDE_CODE_BASE_URL_JSON_PREFIX) {
        let match_pos = cursor + rel_pos;
        let suffix_start = match_pos + CLAUDE_CODE_BASE_URL_JSON_PREFIX.len();
        let mut search_end = (suffix_start + 164).min(source.len());
        while search_end > suffix_start && !source.is_char_boundary(search_end) {
            search_end -= 1;
        }
        let Some(close_rel) = source[suffix_start..search_end].find('"') else {
            out.push_str(&source[cursor..suffix_start]);
            cursor = suffix_start;
            continue;
        };
        let close_quote = suffix_start + close_rel;
        let suffix = &source[suffix_start..close_quote];
        if !is_valid_claude_code_base_url_suffix(suffix)
            || !is_inside_single_quoted_json_parse(source, match_pos)
        {
            out.push_str(&source[cursor..=close_quote]);
            cursor = close_quote + 1;
            continue;
        }

        out.push_str(&source[cursor..match_pos]);
        let port = gateway_port.to_string();
        let template = CLAUDE_CODE_BASE_URL_JSON_PROP_TEMPLATE
            .replace("__PORT__", &port)
            .replace("__SUFFIX__", suffix);
        out.push_str(&template);
        cursor = close_quote + 1;
        changed = true;
    }

    if !changed {
        return (source.to_string(), false);
    }
    out.push_str(&source[cursor..]);
    (out, true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedClaudeCodeSpec {
    pub version: String,
    pub base_url: String,
    pub platform: String,
    pub use_bundle: bool,
    pub checksum: String,
    pub size: u64,
    pub archive_filename: String,
    pub binary_rel_path: String,
}

fn current_host_claude_code_platform() -> Option<(&'static str, bool)> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some(("darwin-arm64", true))
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Some(("darwin-x64", true))
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some(("win32-x64", false))
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        Some(("win32-arm64", false))
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some(("linux-x64", false))
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Some(("linux-arm64", false))
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    )))]
    {
        None
    }
}

fn restore_patched_base_url_for_json(raw_json: &str) -> String {
    let mut out = String::with_capacity(raw_json.len());
    let mut rest = raw_json;
    while let Some(start) = rest.find(r#""baseUrl":"'+((()=>{try{return"#) {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end_rel) = after.find(r#"})())+'""#) else {
            out.push_str(after);
            return out;
        };
        let snippet = &after[..end_rel + r#"})())+'""#.len()];
        let fallback_url = snippet
            .rsplit_once(r#"catch{return""#)
            .and_then(|(_, tail)| tail.split('"').next())
            .filter(|u| u.starts_with("https://"))
            .unwrap_or("https://downloads.claude.ai/claude-code-releases");
        out.push_str(r#""baseUrl":""#);
        out.push_str(fallback_url);
        out.push('"');
        rest = &after[end_rel + r#"})())+'""#.len()..];
    }
    out.push_str(rest);
    out
}

fn find_single_quoted_json_parse_end(raw_js: &str, json_start: usize) -> Option<usize> {
    const INJ_OPEN: &str = "'+((()=>{";
    const INJ_CLOSE: &str = "})())+'";
    let mut i = json_start;
    let bytes = raw_js.as_bytes();
    let max_end = (json_start + 64 * 1024).min(bytes.len());
    while i < max_end {
        if bytes[i..].starts_with(INJ_OPEN.as_bytes()) {
            let after = i + INJ_OPEN.len();
            let close_rel = raw_js[after..].find(INJ_CLOSE)?;
            i = after + close_rel + INJ_CLOSE.len();
            continue;
        }
        match bytes[i] {
            b'\\' => {
                i += 2;
            }
            b'\'' => {
                if bytes.get(i + 1) == Some(&b')') {
                    return Some(i);
                }
                return None;
            }
            _ => {
                i += 1;
            }
        }
    }
    None
}

pub(crate) fn parse_embedded_claude_code_spec_from_js(
    raw_js: &str,
    platform: &str,
    is_darwin: bool,
) -> Option<EmbeddedClaudeCodeSpec> {
    let mut search_from = 0usize;
    while let Some(rel) = raw_js[search_from..].find("claude-code-releases") {
        let marker_pos = search_from + rel;
        search_from = marker_pos + "claude-code-releases".len();

        let mut lookback_start = marker_pos.saturating_sub(32 * 1024);
        while lookback_start < marker_pos && !raw_js.is_char_boundary(lookback_start) {
            lookback_start += 1;
        }
        let Some(parse_rel) = raw_js[lookback_start..marker_pos].rfind("JSON.parse('") else {
            continue;
        };
        let json_start = lookback_start + parse_rel + "JSON.parse('".len();
        let Some(json_end) = find_single_quoted_json_parse_end(raw_js, json_start) else {
            continue;
        };
        if json_end < marker_pos {
            continue;
        }

        let normalized = restore_patched_base_url_for_json(&raw_js[json_start..json_end]);
        let Ok(parsed) = serde_json::from_str::<Value>(&normalized) else {
            continue;
        };
        let Some(version) = parsed
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
        else {
            continue;
        };
        let Some(manifest) = parsed.get("manifest") else {
            continue;
        };
        let base_url = parsed
            .get("baseUrl")
            .or_else(|| manifest.get("baseUrl"))
            .and_then(Value::as_str)
            .unwrap_or("https://downloads.claude.ai/claude-code-releases")
            .trim_end_matches('/')
            .to_string();
        let Some(plat_entry) = manifest.get("platforms").and_then(|p| p.get(platform)) else {
            continue;
        };
        let bundle = is_darwin.then(|| plat_entry.get("bundle")).flatten();
        let (use_bundle, checksum, size, archive_filename, binary_rel_path) = if let Some(b) =
            bundle
        {
            let Some(cs) = b
                .get("checksum")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
            else {
                continue;
            };
            let sz = b.get("size").and_then(Value::as_u64).unwrap_or(0);
            (
                true,
                cs,
                sz,
                "claude.app.tar.zst".to_string(),
                "claude.app/Contents/MacOS/claude".to_string(),
            )
        } else {
            let Some(cs) = plat_entry
                .get("checksum")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
            else {
                continue;
            };
            let sz = plat_entry.get("size").and_then(Value::as_u64).unwrap_or(0);
            let archive = plat_entry
                .get("binary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(if platform.starts_with("win32-") {
                    "claude.exe.zst"
                } else {
                    "claude.zst"
                })
                .to_string();
            let bin = if platform.starts_with("win32-") {
                "claude.exe".to_string()
            } else {
                "claude".to_string()
            };
            (false, cs, sz, archive, bin)
        };
        if checksum.len() != 64 || !checksum.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        return Some(EmbeddedClaudeCodeSpec {
            version,
            base_url,
            platform: platform.to_string(),
            use_bundle,
            checksum,
            size,
            archive_filename,
            binary_rel_path,
        });
    }
    None
}

fn resolve_claude_app_asar_readonly(paths: &AppPaths) -> Option<PathBuf> {
    match resolve_claude_target(paths) {
        ClaudeTargetResolution::Found(t) => Some(t.app_asar_path),
        ClaudeTargetResolution::MsixReadOnly { root } => [
            root.join("resources").join("app.asar"),
            root.join("app").join("resources").join("app.asar"),
            root.join("app.asar"),
        ]
        .into_iter()
        .find(|p| p.is_file()),
        ClaudeTargetResolution::NotInstalled | ClaudeTargetResolution::MissingAsar { .. } => None,
    }
}

/// Reads the embedded Claude Code binary manifest (version, baseUrl, checksum, size)
/// directly from the installed Claude Desktop `app.asar` (read-only; works for macOS `.app`,
/// Windows Squirrel, and read-only Windows MSIX installs).
pub fn read_embedded_claude_code_spec(paths: &AppPaths) -> Option<EmbeddedClaudeCodeSpec> {
    let (platform, is_darwin) = current_host_claude_code_platform()?;
    read_embedded_claude_code_spec_for_platform(paths, platform, is_darwin)
}

#[derive(Clone)]
struct CachedEmbeddedSpec {
    asar_path: PathBuf,
    len: u64,
    mtime: Option<SystemTime>,
    platform: String,
    is_darwin: bool,
    spec: Option<EmbeddedClaudeCodeSpec>,
}

fn embedded_spec_cache() -> &'static Mutex<Option<CachedEmbeddedSpec>> {
    static CACHE: OnceLock<Mutex<Option<CachedEmbeddedSpec>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub(crate) fn read_embedded_claude_code_spec_for_platform(
    paths: &AppPaths,
    platform: &str,
    is_darwin: bool,
) -> Option<EmbeddedClaudeCodeSpec> {
    let app_asar_path = resolve_claude_app_asar_readonly(paths)?;
    let meta = fs::metadata(&app_asar_path).ok()?;
    let len = meta.len();
    let mtime = meta.modified().ok();

    if !paths.is_test {
        let guard = embedded_spec_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(ref entry) = *guard {
            if entry.asar_path == app_asar_path
                && entry.len == len
                && entry.mtime == mtime
                && entry.platform == platform
                && entry.is_darwin == is_darwin
            {
                return entry.spec.clone();
            }
        }
    }

    let index = AsarHeaderIndex::open(&app_asar_path).ok()?;
    let mut found: Option<EmbeddedClaudeCodeSpec> = None;
    for rel in index.list_dir_files(".vite/build") {
        if !rel.ends_with(".js") {
            continue;
        }
        let Ok(Some(bytes)) = index.read_file(&rel) else {
            continue;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        if !text.contains("claude-code-releases") {
            continue;
        }
        if let Some(spec) = parse_embedded_claude_code_spec_from_js(text, platform, is_darwin) {
            found = Some(spec);
            break;
        }
    }

    if !paths.is_test {
        let mut guard = embedded_spec_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = Some(CachedEmbeddedSpec {
            asar_path: app_asar_path,
            len,
            mtime,
            platform: platform.to_string(),
            is_darwin,
            spec: found.clone(),
        });
    }
    found
}

const CLAUDE_MOCK_KEYCHAIN_MARKER: &str = "/* tako-claude-3p-mock-keychain-v1 */";
const CLAUDE_MOCK_KEYCHAIN_SNIPPET: &str = concat!(
    "/* tako-claude-3p-mock-keychain-v1 */\n",
    r#"try{if(process.platform==="darwin"){const _e=require("electron"),_fs=require("fs"),_p=require("path");const _m=_p.join(_e.app.getPath("appData"),"Claude-3p","configLibrary","_meta.json");if(_fs.existsSync(_m)&&String(JSON.parse(_fs.readFileSync(_m,"utf8")).appliedId||"").trim()){_e.app.commandLine.appendSwitch("use-mock-keychain")}}}catch{}"#,
    "\n"
);

/// On macOS, patching `Claude.app` requires ad-hoc re-signing, which invalidates
/// Anthropic's Developer ID ACL on the login Keychain entry `"Claude Safe Storage"`
/// and causes a Keychain password prompt on every launch. In Tako (3P / `Claude-3p`)
/// mode no official Anthropic login exists, so appending Electron's `use-mock-keychain`
/// switch before `app.whenReady()` completely eliminates the prompt without affecting
/// Official (1P) mode.
fn patch_claude_macos_mock_keychain(raw: &str) -> (String, bool) {
    if raw.contains(CLAUDE_MOCK_KEYCHAIN_MARKER) {
        return (raw.to_string(), false);
    }
    let trimmed = raw.trim_start();
    if let Some(after_strict) = trimmed.strip_prefix("\"use strict\";") {
        let leading_ws_len = raw.len() - trimmed.len();
        let mut out = String::with_capacity(raw.len() + CLAUDE_MOCK_KEYCHAIN_SNIPPET.len() + 1);
        out.push_str(&raw[..leading_ws_len]);
        out.push_str("\"use strict\";\n");
        out.push_str(CLAUDE_MOCK_KEYCHAIN_SNIPPET);
        out.push_str(after_strict);
        (out, true)
    } else {
        (format!("{CLAUDE_MOCK_KEYCHAIN_SNIPPET}{raw}"), true)
    }
}

fn parse_quoted_string_array_elements(slice: &str) -> Option<(Vec<String>, char)> {
    let trimmed = slice.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return None;
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    if inner.is_empty() {
        return None;
    }
    let mut elems = Vec::new();
    let mut quote_char = '"';
    for part in inner.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let bytes = p.as_bytes();
        if bytes.len() < 2 {
            return None;
        }
        let q = bytes[0];
        if (q != b'"' && q != b'\'') || bytes[bytes.len() - 1] != q {
            return None;
        }
        quote_char = q as char;
        elems.push(p[1..p.len() - 1].to_string());
    }
    Some((elems, quote_char))
}

fn patch_ion_whitelist_arrays(src: &str) -> (String, usize) {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len() + 128);
    let mut cursor = 0usize;
    let mut count = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'[' {
            let max_end = (i + 320).min(bytes.len());
            if let Some(rel_close) = bytes[i..max_end].iter().position(|&b| b == b']') {
                let close_idx = i + rel_close;
                let candidate = &src[i..=close_idx];
                if !candidate.contains('{') && !candidate.contains(';') {
                    if let Some((elems, q)) = parse_quoted_string_array_elements(candidate) {
                        let matched_std = STANDARD_ION_LOCALES
                            .iter()
                            .filter(|loc| elems.iter().any(|e| e == *loc))
                            .count();
                        if matched_std >= 8
                            && elems.iter().any(|e| e == "en-US")
                            && elems.iter().any(|e| e == "id-ID")
                        {
                            if elems.iter().any(|e| e == "zh-Hans") {
                                count += 1;
                            } else {
                                out.push_str(&src[cursor..close_idx]);
                                let inner_trim = src[i + 1..close_idx].trim_end();
                                if !inner_trim.ends_with(',') {
                                    out.push(',');
                                }
                                out.push(q);
                                out.push_str("zh-Hans");
                                out.push(q);
                                out.push(']');
                                cursor = close_idx + 1;
                                count += 1;
                                i = close_idx + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }

    out.push_str(&src[cursor..]);
    (out, count)
}

fn patch_ion_locale_display_map(src: &str) -> (String, bool) {
    let mut out = src.to_string();
    let mut changed = false;
    let needles = ["\"en-US\":{", "\"en-US\": {", "'en-US':{", "'en-US': {"];
    let mut search_from = 0usize;

    while search_from < out.len() {
        let next_match = needles
            .iter()
            .filter_map(|n| out[search_from..].find(n).map(|rel| (search_from + rel, *n)))
            .min_by_key(|(pos, _)| *pos);
        let Some((match_pos, needle)) = next_match else {
            break;
        };
        let bytes = out.as_bytes();
        if let Some(open_idx) = find_enclosing_brace_open(bytes, match_pos) {
            if let Some(close_idx) = find_matching_delim(bytes, open_idx, b'{', b'}') {
                let slice = &out[open_idx..=close_idx];
                if slice.contains("localName")
                    && (slice.contains("id-ID") || slice.contains("ja-JP"))
                    && !slice.contains("zh-Hans")
                {
                    let inner_trim = out[open_idx + 1..close_idx].trim_end();
                    let sep = if inner_trim.ends_with(',') { "" } else { "," };
                    let injection = format!(
                        r#"{sep}"zh-Hans":{{name:"Chinese (Simplified)",localName:"中文（简体）"}}"#
                    );
                    out.insert_str(close_idx, &injection);
                    changed = true;
                    search_from = close_idx + injection.len() + 1;
                    continue;
                }
            }
        }
        search_from = match_pos + needle.len();
    }

    (out, changed)
}

fn patch_ion_js_chunk(raw: &str) -> (String, usize, bool) {
    if raw.contains(CLAUDE_PATCH_GUARD_COMMENT) {
        return (raw.to_string(), 1, false);
    }
    let (after_arr, arr_hits) = patch_ion_whitelist_arrays(raw);
    let (after_map, map_changed) = patch_ion_locale_display_map(&after_arr);
    let mutated = after_arr != raw || map_changed;
    if mutated {
        (
            format!("{CLAUDE_PATCH_GUARD_COMMENT}\n{after_map}"),
            arr_hits,
            true,
        )
    } else {
        (raw.to_string(), arr_hits, false)
    }
}

fn patch_app_frame_shell_i18n(
    archive: &mut AsarArchive,
    app_en_map: &HashMap<String, String>,
    ion_en_map: &HashMap<String, String>,
    shell_en_to_zh: &HashMap<String, String>,
    dict: &HashMap<String, String>,
) -> Result<(), String> {
    let spec = FrameShellPatchSpec {
        html_path: "resources/frame/shell/frame-shell.html",
        catalog_dir: "resources/frame/shell/i18n/frame-shell",
        js_prefix: Some("resources/frame/shell/"),
        require_html: true,
    };
    let _ = patch_archive_frame_shell_i18n(
        archive,
        &spec,
        ion_en_map,
        Some(app_en_map),
        shell_en_to_zh,
        dict,
    )?;
    Ok(())
}

fn patch_app_asar_in_memory(
    archive: &mut AsarArchive,
    orig_sha256: &str,
    app_version: Option<&str>,
    target_patch_version: &str,
    ion_en_map: &HashMap<String, String>,
    dict: &HashMap<String, String>,
    gateway_port: u16,
) -> Result<HashMap<String, String>, String> {
    let mut shell_en_to_zh: HashMap<String, String> = HashMap::new();
    let mut app_en_strings: HashMap<String, String> = HashMap::new();

    // 1. Merge/fill resources/i18n/zh-Hans.json while preserving genuinely translated entries
    //    and upgrading entries that upstream left untranslated (existing_zh == en_str).
    if let Some(en_bytes) = archive.get_file("resources/i18n/en-US.json") {
        let en_map: Map<String, Value> = serde_json::from_slice(en_bytes)
            .map_err(|e| format!("解析 app.asar resources/i18n/en-US.json 失败: {e}"))?;
        let mut zh_map: Map<String, Value> = archive
            .get_file("resources/i18n/zh-Hans.json")
            .and_then(|b| serde_json::from_slice::<Map<String, Value>>(b).ok())
            .unwrap_or_default();

        for (key, en_val) in &en_map {
            let Some(en_str) = en_val.as_str() else {
                continue;
            };
            app_en_strings.insert(key.clone(), en_str.to_string());
            if let Some(existing_zh) = zh_map.get(key).and_then(Value::as_str) {
                let existing_is_translated = !existing_zh.is_empty() && existing_zh != en_str;
                if existing_is_translated && validate_icu_compatibility(en_str, existing_zh) {
                    shell_en_to_zh
                        .entry(en_str.to_string())
                        .or_insert_with(|| existing_zh.to_string());
                } else if let Some(cand) = dict.get(en_str).filter(|cand| {
                    cand.as_str() != en_str && validate_icu_compatibility(en_str, cand)
                }) {
                    zh_map.insert(key.clone(), Value::String(cand.clone()));
                }
            } else {
                let translated = dict
                    .get(en_str)
                    .filter(|cand| validate_icu_compatibility(en_str, cand))
                    .map(String::as_str)
                    .unwrap_or(en_str);
                zh_map.insert(key.clone(), Value::String(translated.to_string()));
            }
        }

        let zh_bytes = serde_json::to_vec(&Value::Object(zh_map))
            .map_err(|e| format!("序列化 app.asar resources/i18n/zh-Hans.json 失败: {e}"))?;
        archive.set_file("resources/i18n/zh-Hans.json", zh_bytes)?;
    }

    // 1b. Generate resources/frame/shell/i18n/frame-shell/zh-Hans.json and register it in
    //     frame-shell.html so embedded Artifact / Cowork frames also render in Chinese.
    patch_app_frame_shell_i18n(archive, &app_en_strings, ion_en_map, &shell_en_to_zh, dict)?;

    // 2. Patch .vite/build/*.js
    let build_js_paths: Vec<String> = archive
        .file_paths()
        .into_iter()
        .filter(|p| p.starts_with(".vite/build/") && p.ends_with(".js"))
        .collect();

    let mut matched_or_guarded = 0usize;
    for rel in build_js_paths {
        let Some(raw_bytes) = archive.get_file(&rel) else {
            continue;
        };
        let Ok(raw_str) = std::str::from_utf8(raw_bytes) else {
            continue;
        };
        let (working, intl_changed) = if raw_str.contains(CLAUDE_PATCH_GUARD_COMMENT) {
            matched_or_guarded += 1;
            (raw_str.to_string(), false)
        } else {
            let (patched, changed) = patch_app_asar_desktop_intl_js(raw_str);
            if changed {
                matched_or_guarded += 1;
            }
            (patched, changed)
        };
        let (after_ccd, ccd_changed) =
            patch_claude_code_mirror_base_url_for_port(&working, gateway_port);
        let (final_js, keychain_changed) = if rel == ".vite/build/index.js" {
            patch_claude_macos_mock_keychain(&after_ccd)
        } else {
            (after_ccd, false)
        };
        if intl_changed || ccd_changed || keychain_changed {
            archive.set_file(&rel, final_js.into_bytes())?;
        }
    }

    if matched_or_guarded == 0 {
        return Err(
            "未在 Claude Desktop app.asar (.vite/build/*.js) 中找到受支持的语言配置入口，已安全中止修改"
                .to_string(),
        );
    }

    // 3. Inject patch marker
    let marker = ClaudePatchMarker {
        schema: 1,
        patch_version: target_patch_version.to_string(),
        original_asar_sha256: orig_sha256.to_string(),
        app_version: app_version.map(str::to_string),
        gateway_port: Some(gateway_port),
    };
    let marker_bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|e| format!("序列化 app.asar 补丁标识失败: {e}"))?;
    archive.set_file(PATCH_MARKER_FILE, marker_bytes)?;

    Ok(shell_en_to_zh)
}

/// 剥离历史注入的空状态美化样式块（V1/V2 均按同一 style id 清除），不再注入任何替代物。
/// 返回 (结果 HTML, 是否有剥离动作)。
fn strip_legacy_ui_polish_style(raw: &str) -> (String, bool) {
    if let Some(start) = raw.find(&format!("<style id=\"{CLAUDE_UI_POLISH_STYLE_ID}\"")) {
        if let Some(end_rel) = raw[start..].find("</style>") {
            let end = start + end_rel + "</style>".len();
            return (format!("{}{}", &raw[..start], &raw[end..]), true);
        }
    }
    (raw.to_string(), false)
}

#[cfg(test)]
fn patch_ion_asar_in_memory(
    archive: &mut AsarArchive,
    orig_sha256: &str,
    app_version: Option<&str>,
    target_patch_version: &str,
    shell_en_to_zh: &HashMap<String, String>,
    dict: &HashMap<String, String>,
) -> Result<(), String> {
    let resolved = prepare_ion_catalog(archive)?;
    patch_ion_asar_in_memory_with_catalog(
        archive,
        orig_sha256,
        app_version,
        target_patch_version,
        shell_en_to_zh,
        dict,
        &resolved,
        crate::agy_proxy::active_gateway_port(),
    )
}

#[allow(clippy::too_many_arguments)]
fn patch_ion_asar_in_memory_with_catalog(
    archive: &mut AsarArchive,
    orig_sha256: &str,
    app_version: Option<&str>,
    target_patch_version: &str,
    shell_en_to_zh: &HashMap<String, String>,
    dict: &HashMap<String, String>,
    resolved: &IonResolvedCatalog,
    gateway_port: u16,
) -> Result<(), String> {
    // 1. Scan assets/**/*.js for 11-locale whitelist arrays and display name map.
    let js_paths: Vec<String> = archive
        .file_paths()
        .into_iter()
        .filter(|p| p.starts_with("assets/") && p.ends_with(".js"))
        .collect();

    let mut total_whitelist_hits = 0usize;
    for rel in js_paths {
        let Some(raw_bytes) = archive.get_file(&rel) else {
            continue;
        };
        let Ok(raw_str) = std::str::from_utf8(raw_bytes) else {
            continue;
        };
        let (patched, hits, mutated) = patch_ion_js_chunk(raw_str);
        total_whitelist_hits += hits;
        if mutated {
            archive.set_file(&rel, patched.into_bytes())?;
        }
    }

    if total_whitelist_hits == 0 {
        return Err(
            "未在 Claude Desktop ion-dist.asar 中找到受支持的语言白名单数组，已安全中止修改"
                .to_string(),
        );
    }

    // 2. Build & inject i18n/dynamic/zh-Hans.json
    let mut dyn_zh = Map::new();
    if let Some(dyn_en_bytes) = archive.get_file("i18n/dynamic/en-US.json") {
        let dyn_en: Map<String, Value> = serde_json::from_slice(dyn_en_bytes)
            .map_err(|e| format!("解析 ion-dist.asar i18n/dynamic/en-US.json 失败: {e}"))?;
        for (k, v) in dyn_en {
            if let Some(en_str) = v.as_str() {
                let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
                dyn_zh.insert(k, Value::String(zh.to_string()));
            } else {
                dyn_zh.insert(k, v);
            }
        }
    } else {
        for &(k, en_str) in KNOWN_DYNAMIC_EN {
            let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
            dyn_zh.insert(k.to_string(), Value::String(zh.to_string()));
        }
    }
    let dyn_zh_bytes = serde_json::to_vec(&Value::Object(dyn_zh))
        .map_err(|e| format!("序列化 i18n/dynamic/zh-Hans.json 失败: {e}"))?;
    let dyn_zh_sha = sha256_hex(&dyn_zh_bytes);
    archive.set_file("i18n/dynamic/zh-Hans.json", dyn_zh_bytes)?;

    // 3. Build & inject i18n/zh-Hans.json:
    //    - Legacy (`<= 19.39161.7`): 100% key parity with `i18n/en-US.json` + JS-only descriptors.
    //    - Modern (`20.3155.1+`): translate keys from shipped reference catalog via JS-extracted
    //      English source strings (never copying non-English strings into zh-Hans.json).
    let mut zh_map = Map::with_capacity(
        resolved.main_ref_keys.len() + resolved.js_only_messages.len().min(512),
    );
    if let Some(ref en_raw) = resolved.main_en_raw {
        for (k, v) in en_raw {
            if let Some(en_str) = v.as_str() {
                let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
                zh_map.insert(k.clone(), Value::String(zh.to_string()));
            } else {
                zh_map.insert(k.clone(), v.clone());
            }
        }
    } else {
        for k in &resolved.main_ref_keys {
            if let Some(en_str) = resolved.en_map.get(k) {
                let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
                zh_map.insert(k.clone(), Value::String(zh.to_string()));
            }
        }
        let total = resolved.main_ref_keys.len();
        let recovered = zh_map.len();
        // A handful of server-only keys may lack an inlined English source and are
        // omitted on purpose. Shipping a mostly empty catalog would leave the UI
        // English while reporting success, so fail closed below 90% key recovery.
        if total > 0 && recovered * 100 / total < 90 {
            return Err(format!(
                "Claude Desktop ion-dist.asar 英文基准词条提取覆盖率过低（{recovered}/{total}），已安全中止修改"
            ));
        }
    }
    for (id, en_str) in &resolved.js_only_messages {
        if !zh_map.contains_key(id) {
            let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
            if zh != en_str.as_str() {
                zh_map.insert(id.clone(), Value::String(zh.to_string()));
            }
        }
    }
    if !resolved.has_en_us_catalog && !resolved.main_ref_keys.is_empty() && zh_map.is_empty() {
        return Err(
            "未能从 Claude Desktop ion-dist.asar 提取有效的英文基准词条，已安全中止修改"
                .to_string(),
        );
    }
    let zh_bytes = serde_json::to_vec(&Value::Object(zh_map))
        .map_err(|e| format!("序列化 i18n/zh-Hans.json 失败: {e}"))?;
    let zh_sha = sha256_hex(&zh_bytes);
    archive.set_file("i18n/zh-Hans.json", zh_bytes)?;

    // 3a. Patch relocated frame-shell (`frame-shell.html` + `i18n/frame-shell/zh-Hans.json` in 20.3155.1+)
    let ion_fs_spec = FrameShellPatchSpec {
        html_path: "frame-shell.html",
        catalog_dir: "i18n/frame-shell",
        js_prefix: None,
        require_html: false,
    };
    let _ = patch_archive_frame_shell_i18n(
        archive,
        &ion_fs_spec,
        &resolved.en_map,
        None,
        shell_en_to_zh,
        dict,
    )?;

    // 3b. 剥离历史注入的空状态美化样式残留（2026-12-21 起永不注入任何自定义 CSS），
    //     并在 index.html `<meta name="i18n-catalogs">` 注册 `zh-Hans:<base12>.<dyn12>`。
    if let Some(html_bytes) = archive.get_file("index.html") {
        if let Ok(html_str) = std::str::from_utf8(html_bytes).map(str::to_string) {
            let (stripped_html, stripped) = strip_legacy_ui_polish_style(&html_str);
            let (final_html, meta_changed) =
                patch_ion_index_html_catalogs_meta(&stripped_html, &zh_sha, &dyn_zh_sha);
            if stripped || meta_changed {
                archive.set_file("index.html", final_html.into_bytes())?;
            }
        }
    }

    // 4. Inject patch marker
    let marker = ClaudePatchMarker {
        schema: 1,
        patch_version: target_patch_version.to_string(),
        original_asar_sha256: orig_sha256.to_string(),
        app_version: app_version.map(str::to_string),
        gateway_port: Some(gateway_port),
    };
    let marker_bytes = serde_json::to_vec_pretty(&marker)
        .map_err(|e| format!("序列化 ion-dist.asar 补丁标识失败: {e}"))?;
    archive.set_file(PATCH_MARKER_FILE, marker_bytes)?;

    Ok(())
}

fn update_claude_info_plist_integrity(
    info_plist_path: &Path,
    new_app_header_sha256: &str,
    new_ion_header_sha256: &str,
    is_test: bool,
) -> Result<(), String> {
    if !info_plist_path.is_file() {
        return Ok(());
    }
    let raw_bytes = read_bundle_file_checked(AppId::Claude, "patch", info_plist_path)?;
    if let Ok(xml_text) = std::str::from_utf8(&raw_bytes) {
        let mut updated = xml_text.to_string();
        let mut changed = false;
        if let Some(next) =
            update_info_plist_asar_key_hash(&updated, "Resources/app.asar", new_app_header_sha256)
        {
            updated = next;
            changed = true;
        }
        if let Some(next) = update_info_plist_asar_key_hash(
            &updated,
            "Resources/ion-dist.asar",
            new_ion_header_sha256,
        ) {
            updated = next;
            changed = true;
        }
        if changed {
            return write_bundle_file_checked(
                AppId::Claude,
                "patch",
                info_plist_path,
                updated.as_bytes(),
                false,
            );
        }
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    if !is_test && raw_bytes.starts_with(b"bplist00") {
        for (key, hash) in [
            (r"ElectronAsarIntegrity.Resources/app\.asar.hash", new_app_header_sha256),
            (
                r"ElectronAsarIntegrity.Resources/ion-dist\.asar.hash",
                new_ion_header_sha256,
            ),
        ] {
            let mut cmd = std::process::Command::new("/usr/bin/plutil");
            cmd.args(["-replace", key, "-string", hash])
                .arg(info_plist_path);
            let out = run_command_with_timeout(
                &mut cmd,
                std::time::Duration::from_secs(30),
                "plutil 更新 Info.plist 完整性哈希",
            )?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!(
                    "更新 {} 的 ElectronAsarIntegrity 哈希失败: {stderr}",
                    info_plist_path.display()
                ));
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = is_test;

    Ok(())
}

#[cfg(target_os = "macos")]
fn electron_framework_paths(bundle_root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let fw_bundle = bundle_root
        .join("Contents")
        .join("Frameworks")
        .join("Electron Framework.framework");
    let fw_bin = fw_bundle.join("Versions").join("A").join("Electron Framework");
    let fw_cr = fw_bundle
        .join("Versions")
        .join("A")
        .join("_CodeSignature")
        .join("CodeResources");
    (fw_bundle, fw_bin, fw_cr)
}

#[cfg(target_os = "macos")]
fn list_claude_helper_apps(bundle_root: &Path) -> Vec<(String, PathBuf)> {
    let frameworks_dir = bundle_root.join("Contents").join("Frameworks");
    let Ok(entries) = fs::read_dir(&frameworks_dir) else {
        return Vec::new();
    };
    let mut helpers = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_suffix(".app") {
            helpers.push((stem.to_string(), path));
        }
    }
    helpers.sort_by(|a, b| a.0.cmp(&b.0));
    helpers
}

#[cfg(target_os = "macos")]
fn copy_file_cow_or_regular(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    }
    let tmp = dst.with_file_name(format!(
        ".{}.tako-tmp.{}",
        dst.file_name().and_then(|n| n.to_str()).unwrap_or("orig"),
        std::process::id()
    ));
    let _ = fs::remove_file(&tmp);
    let mut cp_cmd = std::process::Command::new("/bin/cp");
    cp_cmd.args(["-c", "-p"]).arg(src).arg(&tmp);
    let cow_ok = match run_command_with_timeout(
        &mut cp_cmd,
        std::time::Duration::from_secs(120),
        "复制大体积应用文件",
    ) {
        Ok(o) => o.status.success(),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(format!(
                "复制 {} -> {} 失败: {err}",
                src.display(),
                dst.display()
            ));
        }
    };
    if !cow_ok {
        if let Err(e) = fs::copy(src, &tmp) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("复制 {} -> {} 失败: {e}", src.display(), dst.display()));
        }
    }
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("原子保存 {} 失败: {e}", dst.display())
    })
}

#[cfg(target_os = "macos")]
fn macos_electron_framework_digest_matches_plist(bundle_root: &Path, plist_path: &Path) -> bool {
    let (_, fw_bin, _) = electron_framework_paths(bundle_root);
    if !fw_bin.is_file() {
        return true;
    }
    let Ok(slots) = scan_active_electron_integrity_digest_slots(&fw_bin) else {
        return true;
    };
    if slots.is_empty() {
        return true;
    }
    let Ok(Some(expected)) = compute_electron_asar_integrity_digest_from_plist_file(plist_path) else {
        return false;
    };
    slots.iter().all(|(_, current)| current == &expected)
}

#[cfg(target_os = "macos")]
fn sync_macos_electron_framework_and_resign(
    bundle_root: &Path,
    plist_path: &Path,
    backup_dir: &Path,
    need_refresh_backups: bool,
) -> Result<(), String> {
    let (fw_bundle, fw_bin, fw_cr) = electron_framework_paths(bundle_root);
    let mut patched_framework = false;

    if fw_bin.is_file() {
        let slots = scan_active_electron_integrity_digest_slots(&fw_bin)?;
        if !slots.is_empty() {
            let expected_digest = compute_electron_asar_integrity_digest_from_plist_file(plist_path)?
                .ok_or_else(|| {
                    "无法从 Claude.app Info.plist 解析 ElectronAsarIntegrity 摘要".to_string()
                })?;

            let needs_digest_patch = slots.iter().any(|(_, cur)| cur != &expected_digest);
            if needs_digest_patch {
                probe_bundle_write_access(AppId::Claude, "patch", &fw_bin)?;

                let fw_backup = backup_dir.join("Electron_Framework.orig");
                let fw_cr_backup = backup_dir.join("Electron_Framework_CodeResources.orig");
                if need_refresh_backups || !fw_backup.is_file() {
                    copy_file_cow_or_regular(&fw_bin, &fw_backup)?;
                }
                if fw_cr.is_file() && (need_refresh_backups || !fw_cr_backup.is_file()) {
                    copy_file_cow_or_regular(&fw_cr, &fw_cr_backup)?;
                }

                let helpers = list_claude_helper_apps(bundle_root);
                for (stem, helper_app) in &helpers {
                    let h_bin = helper_app.join("Contents").join("MacOS").join(stem);
                    let h_cr = helper_app
                        .join("Contents")
                        .join("_CodeSignature")
                        .join("CodeResources");
                    let h_dir = backup_dir.join("helpers").join(stem);
                    let h_bin_bak = h_dir.join("binary.orig");
                    let h_cr_bak = h_dir.join("CodeResources.orig");
                    if h_bin.is_file() && (need_refresh_backups || !h_bin_bak.is_file()) {
                        copy_file_cow_or_regular(&h_bin, &h_bin_bak)?;
                    }
                    if h_cr.is_file() && (need_refresh_backups || !h_cr_bak.is_file()) {
                        copy_file_cow_or_regular(&h_cr, &h_cr_bak)?;
                    }
                }

                let offsets: Vec<u64> = slots.iter().map(|(off, _)| *off).collect();
                patch_electron_integrity_digest_slots_in_file(
                    AppId::Claude,
                    "patch",
                    &fw_bin,
                    &offsets,
                    &expected_digest,
                )?;
                patched_framework = true;
            }
        }
    }

    if patched_framework {
        resign_macos_outer_bundle_for(AppId::Claude, "patch", &fw_bundle, backup_dir)?;
        for (_, helper_app) in list_claude_helper_apps(bundle_root) {
            resign_macos_outer_bundle_for(AppId::Claude, "patch", &helper_app, backup_dir)?;
        }
    }

    resign_macos_outer_bundle_for(AppId::Claude, "patch", bundle_root, backup_dir)
}

#[cfg(target_os = "macos")]
fn restore_macos_electron_framework_and_helpers(
    bundle_root: &Path,
    backup_dir: &Path,
) -> Result<(), String> {
    let (_, fw_bin, fw_cr) = electron_framework_paths(bundle_root);
    let fw_backup = backup_dir.join("Electron_Framework.orig");
    if fw_backup.is_file() && fw_bin.is_file() {
        probe_bundle_write_access(AppId::Claude, "restore", &fw_bin)?;
        copy_file_cow_or_regular(&fw_backup, &fw_bin)?;
    }
    let fw_cr_backup = backup_dir.join("Electron_Framework_CodeResources.orig");
    if fw_cr_backup.is_file() && fw_cr.is_file() {
        let bytes = fs::read(&fw_cr_backup)
            .map_err(|e| format!("读取 {} 失败: {e}", fw_cr_backup.display()))?;
        write_bundle_file_checked(AppId::Claude, "restore", &fw_cr, &bytes, false)?;
    }

    for (stem, helper_app) in list_claude_helper_apps(bundle_root) {
        let h_dir = backup_dir.join("helpers").join(&stem);
        let h_bin_bak = h_dir.join("binary.orig");
        let h_cr_bak = h_dir.join("CodeResources.orig");
        let h_bin = helper_app.join("Contents").join("MacOS").join(&stem);
        let h_cr = helper_app
            .join("Contents")
            .join("_CodeSignature")
            .join("CodeResources");
        if h_bin_bak.is_file() && h_bin.is_file() {
            let bytes = fs::read(&h_bin_bak)
                .map_err(|e| format!("读取 {} 失败: {e}", h_bin_bak.display()))?;
            write_bundle_file_checked(AppId::Claude, "restore", &h_bin, &bytes, true)?;
        }
        if h_cr_bak.is_file() && h_cr.is_file() {
            let bytes = fs::read(&h_cr_bak)
                .map_err(|e| format!("读取 {} 失败: {e}", h_cr_bak.display()))?;
            write_bundle_file_checked(AppId::Claude, "restore", &h_cr, &bytes, false)?;
        }
    }
    Ok(())
}

pub fn inspect_claude_ui_patch(paths: &AppPaths) -> UiPatchInfo {
    let target_patch_version = effective_ui_patch_version(paths, AppId::Claude);
    let target = match resolve_claude_target(paths) {
        ClaudeTargetResolution::NotInstalled => {
            return UiPatchInfo {
                status: UiPatchStatus::NotInstalled,
                patch_version: None,
                target_patch_version: Some(target_patch_version),
                update_available: false,
                has_valid_backup: false,
                target_asar_path: None,
                note: None,
            };
        }
        ClaudeTargetResolution::MsixReadOnly { root } => {
            let prompt = make_msix_readonly_prompt(AppId::Claude, "patch", Some(&root));
            return UiPatchInfo {
                status: UiPatchStatus::Unsupported,
                patch_version: None,
                target_patch_version: Some(target_patch_version),
                update_available: false,
                has_valid_backup: false,
                target_asar_path: Some(root.to_string_lossy().to_string()),
                note: Some(prompt.message),
            };
        }
        ClaudeTargetResolution::MissingAsar { root } => {
            return UiPatchInfo {
                status: UiPatchStatus::Unsupported,
                patch_version: None,
                target_patch_version: Some(target_patch_version),
                update_available: false,
                has_valid_backup: false,
                target_asar_path: None,
                note: Some(format!(
                    "未在 {} 中找到完整的 app.asar 与 ion-dist.asar 资源包",
                    root.display()
                )),
            };
        }
        ClaudeTargetResolution::Found(t) => *t,
    };

    let target_asar_str = target.ion_asar_path.to_string_lossy().to_string();
    let (Ok(app_index), Ok(ion_index)) = (
        AsarHeaderIndex::open(&target.app_asar_path),
        AsarHeaderIndex::open(&target.ion_asar_path),
    ) else {
        return UiPatchInfo {
            status: UiPatchStatus::Unsupported,
            patch_version: None,
            target_patch_version: Some(target_patch_version),
            update_available: false,
            has_valid_backup: false,
            target_asar_path: Some(target_asar_str),
            note: Some("读取或解析 Claude Desktop ASAR 资源包头部失败".to_string()),
        };
    };

    let meta = read_patch_meta(paths);
    let app_marker_bytes = app_index.read_file(PATCH_MARKER_FILE).ok().flatten();
    let ion_marker_bytes = ion_index.read_file(PATCH_MARKER_FILE).ok().flatten();

    if let (Some(app_mb), Some(ion_mb)) = (app_marker_bytes.as_deref(), ion_marker_bytes.as_deref())
    {
        let app_marker = serde_json::from_slice::<ClaudePatchMarker>(app_mb).ok();
        let ion_marker = serde_json::from_slice::<ClaudePatchMarker>(ion_mb).ok();
        let patch_version = ion_marker
            .as_ref()
            .map(|m| m.patch_version.clone())
            .or_else(|| app_marker.as_ref().map(|m| m.patch_version.clone()))
            .or_else(|| meta.as_ref().map(|m| m.patch_version.clone()));
        let expected_app_sha = meta
            .as_ref()
            .map(|m| m.original_app_asar_sha256.as_str())
            .or_else(|| app_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
            .unwrap_or("");
        let expected_ion_sha = meta
            .as_ref()
            .map(|m| m.original_ion_asar_sha256.as_str())
            .or_else(|| ion_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
            .unwrap_or("");
        let backup_dir = ui_patch_backup_dir(paths);
        let has_valid_backup =
            quick_check_clean_backup_asar(&backup_dir.join("app.asar.orig"), expected_app_sha)
                && quick_check_clean_backup_asar(
                    &backup_dir.join("ion-dist.asar.orig"),
                    expected_ion_sha,
                );
        let update_available = !is_ui_patch_version_current(
            AppId::Claude,
            patch_version.as_deref(),
            &target_patch_version,
        );
        let win_exe_integrity_ok = match (
            read_asar_header_sha256(&target.app_asar_path),
            read_asar_header_sha256(&target.ion_asar_path),
        ) {
            (Ok(app_hdr), Ok(ion_hdr)) => {
                windows_claude_exe_integrity_matches_headers(&target, &app_hdr, &ion_hdr, !paths.is_test)
            }
            _ => true,
        };
        if !win_exe_integrity_ok {
            return UiPatchInfo {
                status: UiPatchStatus::OutdatedAfterUpgrade,
                patch_version,
                target_patch_version: Some(target_patch_version),
                update_available: true,
                has_valid_backup,
                target_asar_path: Some(target_asar_str),
                note: Some(
                    "检测到 Claude Desktop 程序与汉化资源包不同步（ASAR 完整性校验未同步），关闭客户端时将自动修复，也可立即重新应用"
                        .to_string(),
                ),
            };
        }
        let note = if update_available {
            format!(
                "检测到新版简体中文词典（v{target_patch_version}），Claude 关闭时将自动同步，也可立即一键更新"
            )
        } else {
            "Claude Desktop 全量简体中文界面补丁已生效（Chat / Cowork / Claude Code）".to_string()
        };

        return UiPatchInfo {
            status: UiPatchStatus::Patched,
            patch_version,
            target_patch_version: Some(target_patch_version),
            update_available,
            has_valid_backup,
            target_asar_path: Some(target_asar_str),
            note: Some(note),
        };
    }

    if let Some(old_meta) = meta {
        return UiPatchInfo {
            status: UiPatchStatus::OutdatedAfterUpgrade,
            patch_version: Some(old_meta.patch_version),
            target_patch_version: Some(target_patch_version),
            update_available: true,
            has_valid_backup: false,
            target_asar_path: Some(target_asar_str),
            note: Some(
                "检测到 Claude Desktop 已升级至新版本，关闭客户端时将自动重打汉化，也可立即重新应用"
                    .to_string(),
            ),
        };
    }

    if !has_supported_ion_i18n_catalog(&ion_index) {
        return UiPatchInfo {
            status: UiPatchStatus::Unsupported,
            patch_version: None,
            target_patch_version: Some(target_patch_version),
            update_available: false,
            has_valid_backup: false,
            target_asar_path: Some(target_asar_str),
            note: Some("当前 Claude Desktop 安装包缺少受支持的 i18n 语言目录".to_string()),
        };
    }

    UiPatchInfo {
        status: UiPatchStatus::Unpatched,
        patch_version: None,
        target_patch_version: Some(target_patch_version),
        update_available: false,
        has_valid_backup: false,
        target_asar_path: Some(target_asar_str),
        note: None,
    }
}

pub fn patch_claude_ui_for_paths(paths: &AppPaths) -> Result<UiPatchInfo, String> {
    patch_claude_ui_for_paths_for_port(paths, crate::agy_proxy::active_gateway_port())
}

type CleanClaudePatchBases<'a> = (
    AsarArchive,
    String,
    String,
    AsarArchive,
    String,
    String,
    Option<Cow<'a, [u8]>>,
    bool,
);

fn patch_claude_ui_for_paths_for_port(
    paths: &AppPaths,
    gateway_port: u16,
) -> Result<UiPatchInfo, String> {
    let target = match resolve_claude_target(paths) {
        ClaudeTargetResolution::NotInstalled => {
            return Err("未检测到 Claude Desktop 安装目录".to_string());
        }
        ClaudeTargetResolution::MsixReadOnly { root } => {
            return Err(format_ui_patch_block_error(&make_msix_readonly_prompt(
                AppId::Claude,
                "patch",
                Some(&root),
            )));
        }
        ClaudeTargetResolution::MissingAsar { root } => {
            return Err(format!(
                "未在 {} 中找到完整的 app.asar 与 ion-dist.asar 资源包",
                root.display()
            ));
        }
        ClaudeTargetResolution::Found(t) => *t,
    };

    cleanup_stale_ui_patch_temp_files(&ui_patch_backup_dir(paths), true);
    cleanup_stale_ui_patch_temp_siblings(&target.app_asar_path);
    cleanup_stale_ui_patch_temp_siblings(&target.ion_asar_path);
    if let Some(ref plist_path) = target.info_plist_path {
        cleanup_stale_ui_patch_temp_siblings(plist_path);
    }
    if let Some(ref exe_path) = target.win_exe_path {
        cleanup_stale_ui_patch_temp_siblings(exe_path);
    }

    let current_app_bytes = read_bundle_file_checked(AppId::Claude, "patch", &target.app_asar_path)?;
    let current_ion_bytes = read_bundle_file_checked(AppId::Claude, "patch", &target.ion_asar_path)?;
    let current_app_archive = AsarArchive::parse(&current_app_bytes)?;
    let current_ion_archive = AsarArchive::parse(&current_ion_bytes)?;

    let target_patch_version = effective_ui_patch_version(paths, AppId::Claude);
    let backup_dir = ui_patch_backup_dir(paths);
    let existing_meta = read_patch_meta(paths);

    let both_marked = current_app_archive.get_file(PATCH_MARKER_FILE).is_some()
        && current_ion_archive.get_file(PATCH_MARKER_FILE).is_some();

    if both_marked {
        let app_marker = current_app_archive
            .get_file(PATCH_MARKER_FILE)
            .and_then(|b| serde_json::from_slice::<ClaudePatchMarker>(b).ok());
        let ion_marker = current_ion_archive
            .get_file(PATCH_MARKER_FILE)
            .and_then(|b| serde_json::from_slice::<ClaudePatchMarker>(b).ok());
        let expected_app_sha = existing_meta
            .as_ref()
            .map(|m| m.original_app_asar_sha256.as_str())
            .or_else(|| app_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
            .unwrap_or("");
        let expected_ion_sha = existing_meta
            .as_ref()
            .map(|m| m.original_ion_asar_sha256.as_str())
            .or_else(|| ion_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
            .unwrap_or("");
        if app_marker.as_ref().is_some_and(|m| {
            is_ui_patch_version_current(AppId::Claude, Some(&m.patch_version), &target_patch_version)
                && marker_gateway_port_matches(m, gateway_port)
        }) && ion_marker.as_ref().is_some_and(|m| {
            is_ui_patch_version_current(AppId::Claude, Some(&m.patch_version), &target_patch_version)
                && marker_gateway_port_matches(m, gateway_port)
        })
            && verify_clean_backup_file(paths, "app.asar.orig", expected_app_sha).is_ok()
            && verify_clean_backup_file(paths, "ion-dist.asar.orig", expected_ion_sha).is_ok()
        {
            #[cfg(target_os = "macos")]
            let framework_ok = if paths.is_test {
                true
            } else if let (Some(ref bundle_root), Some(ref plist_path)) =
                (&target.bundle_root, &target.info_plist_path)
            {
                macos_electron_framework_digest_matches_plist(bundle_root, plist_path)
            } else {
                true
            };
            #[cfg(not(target_os = "macos"))]
            let framework_ok = true;

            let win_exe_ok = match (
                read_asar_header_sha256(&target.app_asar_path),
                read_asar_header_sha256(&target.ion_asar_path),
            ) {
                (Ok(app_hdr), Ok(ion_hdr)) => {
                    windows_claude_exe_integrity_matches_headers(&target, &app_hdr, &ion_hdr, !paths.is_test)
                }
                _ => false,
            };

            if framework_ok && win_exe_ok {
                return Ok(inspect_claude_ui_patch(paths));
            }
        }
    }

    // Pre-flight write access checks BEFORE creating/updating any backup or mutating bundle files.
    probe_bundle_write_access(AppId::Claude, "patch", &target.app_asar_path)?;
    probe_bundle_write_access(AppId::Claude, "patch", &target.ion_asar_path)?;
    if let Some(ref plist_path) = target.info_plist_path {
        if plist_path.is_file() {
            probe_bundle_write_access(AppId::Claude, "patch", plist_path)?;
        }
    }
    let mut pre_op_win_exe_bytes: Option<Vec<u8>> = None;
    if let Some(ref exe_path) = target.win_exe_path {
        if exe_path.is_file() {
            let exe_bytes = read_bundle_file_checked(AppId::Claude, "patch", exe_path)?;
            if inspect_electron_asar_integrity_fuse(&exe_bytes) == Some(true) {
                probe_bundle_write_access(AppId::Claude, "patch", exe_path)?;
                pre_op_win_exe_bytes = Some(exe_bytes);
            }
        }
    }

    // Resolve clean base archives (NEVER overwrite .orig with patched ASAR bytes).
    let (
        mut base_app_archive,
        orig_app_sha,
        orig_app_header_sha,
        mut base_ion_archive,
        orig_ion_sha,
        orig_ion_header_sha,
        clean_win_exe_bytes_opt,
        need_refresh_backups,
    ): CleanClaudePatchBases<'_> = if both_marked {
        let app_marker = serde_json::from_slice::<ClaudePatchMarker>(
            current_app_archive.get_file(PATCH_MARKER_FILE).unwrap(),
        )
        .map_err(|e| format!("解析 app.asar 补丁标识失败: {e}"))?;
        let ion_marker = serde_json::from_slice::<ClaudePatchMarker>(
            current_ion_archive.get_file(PATCH_MARKER_FILE).unwrap(),
        )
        .map_err(|e| format!("解析 ion-dist.asar 补丁标识失败: {e}"))?;

        let expected_app_sha = existing_meta
            .as_ref()
            .map(|m| m.original_app_asar_sha256.clone())
            .unwrap_or(app_marker.original_asar_sha256);
        let expected_ion_sha = existing_meta
            .as_ref()
            .map(|m| m.original_ion_asar_sha256.clone())
            .unwrap_or(ion_marker.original_asar_sha256);

        let clean_app_bytes =
            verify_clean_backup_file(paths, "app.asar.orig", &expected_app_sha)?;
        let clean_ion_bytes =
            verify_clean_backup_file(paths, "ion-dist.asar.orig", &expected_ion_sha)?;
        let app_hdr_sha = extract_asar_header_sha256(&clean_app_bytes)?;
        let ion_hdr_sha = extract_asar_header_sha256(&clean_ion_bytes)?;

        let clean_exe = if pre_op_win_exe_bytes.is_some() {
            if let Some(ref exe_path) = target.win_exe_path {
                select_clean_windows_exe_bytes(
                    exe_path,
                    &backup_dir,
                    &app_hdr_sha,
                    &ion_hdr_sha,
                    pre_op_win_exe_bytes.as_deref(),
                )?
            } else {
                None
            }
        } else {
            None
        };

        (
            AsarArchive::parse(&clean_app_bytes)?,
            expected_app_sha,
            app_hdr_sha,
            AsarArchive::parse(&clean_ion_bytes)?,
            expected_ion_sha,
            ion_hdr_sha,
            clean_exe,
            false,
        )
    } else {
        // At least one ASAR is clean (fresh install or after official self-upgrade).
        // If one ASAR still has a marker (partial upgrade), recover its clean bytes from backup if available.
        let (clean_app_bytes, app_arc) =
            if let Some(mb) = current_app_archive.get_file(PATCH_MARKER_FILE) {
                let marker = serde_json::from_slice::<ClaudePatchMarker>(mb)
                    .map_err(|e| format!("解析 app.asar 补丁标识失败: {e}"))?;
                let sha = existing_meta
                    .as_ref()
                    .map(|m| m.original_app_asar_sha256.as_str())
                    .unwrap_or(&marker.original_asar_sha256);
                let orig = verify_clean_backup_file(paths, "app.asar.orig", sha)?;
                let parsed = AsarArchive::parse(&orig)?;
                (orig, parsed)
            } else {
                (current_app_bytes.clone(), current_app_archive)
            };

        let (clean_ion_bytes, ion_arc) =
            if let Some(mb) = current_ion_archive.get_file(PATCH_MARKER_FILE) {
                let marker = serde_json::from_slice::<ClaudePatchMarker>(mb)
                    .map_err(|e| format!("解析 ion-dist.asar 补丁标识失败: {e}"))?;
                let sha = existing_meta
                    .as_ref()
                    .map(|m| m.original_ion_asar_sha256.as_str())
                    .unwrap_or(&marker.original_asar_sha256);
                let orig = verify_clean_backup_file(paths, "ion-dist.asar.orig", sha)?;
                let parsed = AsarArchive::parse(&orig)?;
                (orig, parsed)
            } else {
                (current_ion_bytes.clone(), current_ion_archive)
            };

        let app_sha = sha256_hex(&clean_app_bytes);
        let ion_sha = sha256_hex(&clean_ion_bytes);
        let app_hdr_sha = extract_asar_header_sha256(&clean_app_bytes)?;
        let ion_hdr_sha = extract_asar_header_sha256(&clean_ion_bytes)?;

        let clean_exe = if pre_op_win_exe_bytes.is_some() {
            if let Some(ref exe_path) = target.win_exe_path {
                select_clean_windows_exe_bytes(
                    exe_path,
                    &backup_dir,
                    &app_hdr_sha,
                    &ion_hdr_sha,
                    pre_op_win_exe_bytes.as_deref(),
                )?
            } else {
                None
            }
        } else {
            None
        };

        (
            app_arc,
            app_sha,
            app_hdr_sha,
            ion_arc,
            ion_sha,
            ion_hdr_sha,
            clean_exe,
            true,
        )
    };

    let app_version =
        read_archive_app_version(&base_app_archive).or(target.app_version_hint.clone());

    // Mutate BOTH archives fully in memory BEFORE writing anything to disk!
    let effective_dict = load_effective_claude_zh_dict(paths);
    let ion_catalog = prepare_ion_catalog(&base_ion_archive)?;
    let shell_en_to_zh = patch_app_asar_in_memory(
        &mut base_app_archive,
        &orig_app_sha,
        app_version.as_deref(),
        &target_patch_version,
        &ion_catalog.en_map,
        effective_dict.as_ref(),
        gateway_port,
    )?;
    patch_ion_asar_in_memory_with_catalog(
        &mut base_ion_archive,
        &orig_ion_sha,
        app_version.as_deref(),
        &target_patch_version,
        &shell_en_to_zh,
        effective_dict.as_ref(),
        &ion_catalog,
        gateway_port,
    )?;

    let (patched_app_bytes, patched_app_header_json) = base_app_archive.pack()?;
    let (patched_ion_bytes, patched_ion_header_json) = base_ion_archive.pack()?;

    let patched_app_sha = sha256_hex(&patched_app_bytes);
    let patched_ion_sha = sha256_hex(&patched_ion_bytes);
    let new_app_header_sha = sha256_hex(patched_app_header_json.as_bytes());
    let new_ion_header_sha = sha256_hex(patched_ion_header_json.as_bytes());

    // Prepare Windows PE patched bytes in memory (if applicable) before mutating disk
    let mut patched_win_exe_opt: Option<(Vec<u8>, String, String)> = None;
    if let Some(ref clean_exe_bytes) = clean_win_exe_bytes_opt {
        if let Some(patched_exe) = patch_windows_pe_asar_integrity(
            clean_exe_bytes.as_ref(),
            &[
                (&orig_app_header_sha, &new_app_header_sha),
                (&orig_ion_header_sha, &new_ion_header_sha),
            ],
        )? {
            let orig_exe_sha = sha256_hex(clean_exe_bytes.as_ref());
            let patched_exe_sha = sha256_hex(&patched_exe);
            patched_win_exe_opt = Some((patched_exe, orig_exe_sha, patched_exe_sha));
        }
    }

    // Write/refresh clean .orig backups ONLY now that in-memory patching succeeded
    if need_refresh_backups {
        // Save clean original ASARs (note: if partial upgrade recovered from orig, re-writing clean bytes is identical)
        if current_app_archive_is_clean(&target.app_asar_path) {
            write_atomic(&backup_dir.join("app.asar.orig"), &current_app_bytes, false)?;
        }
        if current_app_archive_is_clean(&target.ion_asar_path) {
            write_atomic(&backup_dir.join("ion-dist.asar.orig"), &current_ion_bytes, false)?;
        }
        if let Some(ref plist_path) = target.info_plist_path {
            if plist_path.is_file() {
                let bytes = read_bundle_file_checked(AppId::Claude, "patch", plist_path)?;
                write_atomic(&backup_dir.join("Info.plist.orig"), &bytes, false)?;
            }
        }
        if let Some(ref bin_path) = target.macos_bin_path {
            if bin_path.is_file() {
                let bytes = read_bundle_file_checked(AppId::Claude, "patch", bin_path)?;
                write_atomic(&backup_dir.join("MacOS_Claude.orig"), &bytes, false)?;
            }
        }
        if let Some(ref cr_path) = target.code_resources_path {
            if cr_path.is_file() {
                let bytes = read_bundle_file_checked(AppId::Claude, "patch", cr_path)?;
                write_atomic(&backup_dir.join("CodeResources.orig"), &bytes, false)?;
            }
        }
        if patched_win_exe_opt.is_some() {
            if let Some(ref clean_exe_bytes) = clean_win_exe_bytes_opt {
                write_atomic(
                    &backup_dir.join("Claude.exe.orig"),
                    clean_exe_bytes.as_ref(),
                    false,
                )?;
            }
        }
    } else if patched_win_exe_opt.is_some() {
        if let Some(ref clean_exe_bytes) = clean_win_exe_bytes_opt {
            // Refresh a missing or stale backup so restore/meta SHA-256 can never mismatch.
            let orig_exe_path = backup_dir.join("Claude.exe.orig");
            let expected_sha = sha256_hex(clean_exe_bytes.as_ref());
            let backup_matches = orig_exe_path.is_file()
                && fs::read(&orig_exe_path)
                    .map(|existing| sha256_hex(&existing).eq_ignore_ascii_case(&expected_sha))
                    .unwrap_or(false);
            if !backup_matches {
                write_atomic(&orig_exe_path, clean_exe_bytes.as_ref(), false)?;
            }
        }
    }
    drop(clean_win_exe_bytes_opt);

    // Stage every patched bundle file first so a lock/permission failure on one file can never
    // leave a half-patched bundle. On Windows the executable is committed first: a running or
    // locked client is the most likely failure point and failing there leaves ASARs untouched.
    let mut staged_writes: Vec<StagedBundleWrite<'_>> = Vec::new();
    let stage_result: Result<(), String> = (|| {
        if let (Some(ref exe_path), Some((ref patched_exe, _, _))) =
            (&target.win_exe_path, &patched_win_exe_opt)
        {
            let pre_op = pre_op_win_exe_bytes.as_deref().ok_or_else(|| {
                "缺少 Windows 可执行文件原始字节，无法安全写入补丁".to_string()
            })?;
            let tmp = stage_bundle_file_checked(
                AppId::Claude,
                "patch",
                exe_path,
                patched_exe,
                false,
            )?;
            staged_writes.push(StagedBundleWrite {
                tmp_path: tmp,
                target_path: exe_path.clone(),
                pre_op_bytes: Some(pre_op),
            });
        }
        let app_tmp = stage_bundle_file_checked(
            AppId::Claude,
            "patch",
            &target.app_asar_path,
            &patched_app_bytes,
            false,
        )?;
        staged_writes.push(StagedBundleWrite {
            tmp_path: app_tmp,
            target_path: target.app_asar_path.clone(),
            pre_op_bytes: Some(&current_app_bytes),
        });
        let ion_tmp = stage_bundle_file_checked(
            AppId::Claude,
            "patch",
            &target.ion_asar_path,
            &patched_ion_bytes,
            false,
        )?;
        staged_writes.push(StagedBundleWrite {
            tmp_path: ion_tmp,
            target_path: target.ion_asar_path.clone(),
            pre_op_bytes: Some(&current_ion_bytes),
        });
        Ok(())
    })();
    if let Err(err) = stage_result {
        for write in &staged_writes {
            let _ = fs::remove_file(&write.tmp_path);
        }
        return Err(err);
    }
    commit_staged_bundle_writes_checked(AppId::Claude, "patch", &staged_writes)?;

    let mut pre_op_plist: Option<(PathBuf, Vec<u8>)> = None;
    if let Some(ref plist_path) = target.info_plist_path {
        if plist_path.is_file() {
            pre_op_plist = read_bundle_file_checked(AppId::Claude, "patch", plist_path)
                .ok()
                .map(|bytes| (plist_path.clone(), bytes));
        }
    }
    if let Some(ref plist_path) = target.info_plist_path {
        if let Err(err) = update_claude_info_plist_integrity(
            plist_path,
            &new_app_header_sha,
            &new_ion_header_sha,
            paths.is_test,
        ) {
            let mut rollback_errors =
                rollback_committed_bundle_writes(AppId::Claude, "patch", &staged_writes);
            if let Some((ref p, ref bytes)) = pre_op_plist {
                if let Err(e) = write_bundle_file_checked(AppId::Claude, "patch", p, bytes, false) {
                    rollback_errors.push(e);
                }
            }
            return if rollback_errors.is_empty() {
                Err(err)
            } else {
                Err(format!(
                    "{err}；回滚已写入文件失败: {}",
                    rollback_errors.join("; ")
                ))
            };
        }
    }

    let (orig_win_exe_sha, patched_win_exe_sha) =
        if let (Some(ref exe_path), Some((_, ref orig_sha, ref patched_sha))) =
            (&target.win_exe_path, &patched_win_exe_opt)
        {
            let disk_ok = windows_pe_asar_integrity_matches_file(
                exe_path,
                &[
                    ("resources/app.asar", &new_app_header_sha),
                    ("resources/ion-dist.asar", &new_ion_header_sha),
                ],
            )
            .unwrap_or(false);
            if !disk_ok {
                let rollback_errors =
                    rollback_committed_bundle_writes(AppId::Claude, "patch", &staged_writes);
                let msg = format!(
                    "Windows 可执行文件 ASAR 完整性哈希写入后校验失败（{}）",
                    exe_path.display()
                );
                return if rollback_errors.is_empty() {
                    Err(msg)
                } else {
                    Err(format!(
                        "{msg}；回滚已写入文件失败: {}",
                        rollback_errors.join("; ")
                    ))
                };
            }
            (Some(orig_sha.clone()), Some(patched_sha.clone()))
        } else {
            (None, None)
        };

    let meta = ClaudePatchMeta {
        schema: 1,
        patch_version: target_patch_version,
        app_version,
        original_app_asar_sha256: orig_app_sha,
        patched_app_asar_sha256: patched_app_sha,
        original_ion_asar_sha256: orig_ion_sha,
        patched_ion_asar_sha256: patched_ion_sha,
        original_win_exe_sha256: orig_win_exe_sha,
        patched_win_exe_sha256: patched_win_exe_sha,
    };
    let meta_bytes = serde_json::to_vec_pretty(&meta)
        .map_err(|e| format!("序列化 Claude patch-meta.json 失败: {e}"))?;
    write_atomic(&backup_dir.join("patch-meta.json"), &meta_bytes, false)?;

    #[cfg(target_os = "macos")]
    if !paths.is_test {
        if let Some(ref bundle_root) = target.bundle_root {
            if let Some(ref plist_path) = target.info_plist_path {
                sync_macos_electron_framework_and_resign(
                    bundle_root,
                    plist_path,
                    &backup_dir,
                    need_refresh_backups,
                )?;
            } else {
                resign_macos_outer_bundle_for(AppId::Claude, "patch", bundle_root, &backup_dir)?;
            }
        }
    }

    Ok(inspect_claude_ui_patch(paths))
}

fn current_app_archive_is_clean(path: &Path) -> bool {
    fs::read(path)
        .ok()
        .and_then(|b| AsarArchive::parse(&b).ok())
        .is_some_and(|a| a.get_file(PATCH_MARKER_FILE).is_none())
}

pub fn restore_claude_ui_for_paths(paths: &AppPaths) -> Result<UiPatchInfo, String> {
    let target = match resolve_claude_target(paths) {
        ClaudeTargetResolution::NotInstalled => {
            return Err("未检测到 Claude Desktop 安装目录".to_string());
        }
        ClaudeTargetResolution::MsixReadOnly { root } => {
            return Err(format_ui_patch_block_error(&make_msix_readonly_prompt(
                AppId::Claude,
                "restore",
                Some(&root),
            )));
        }
        ClaudeTargetResolution::MissingAsar { root } => {
            return Err(format!(
                "未在 {} 中找到完整的 app.asar 与 ion-dist.asar 资源包",
                root.display()
            ));
        }
        ClaudeTargetResolution::Found(t) => *t,
    };

    cleanup_stale_ui_patch_temp_files(&ui_patch_backup_dir(paths), true);
    cleanup_stale_ui_patch_temp_siblings(&target.app_asar_path);
    cleanup_stale_ui_patch_temp_siblings(&target.ion_asar_path);
    if let Some(ref plist_path) = target.info_plist_path {
        cleanup_stale_ui_patch_temp_siblings(plist_path);
    }
    if let Some(ref exe_path) = target.win_exe_path {
        cleanup_stale_ui_patch_temp_siblings(exe_path);
    }

    let current_app_bytes =
        read_bundle_file_checked(AppId::Claude, "restore", &target.app_asar_path)?;
    let current_ion_bytes =
        read_bundle_file_checked(AppId::Claude, "restore", &target.ion_asar_path)?;
    let current_app_archive = AsarArchive::parse(&current_app_bytes)?;
    let current_ion_archive = AsarArchive::parse(&current_ion_bytes)?;

    let backup_dir = ui_patch_backup_dir(paths);
    let meta_path = backup_dir.join("patch-meta.json");

    // If either ASAR lacks our patch marker (e.g. upgraded by official updater), NEVER downgrade!
    let (Some(app_mb), Some(ion_mb)) = (
        current_app_archive.get_file(PATCH_MARKER_FILE),
        current_ion_archive.get_file(PATCH_MARKER_FILE),
    ) else {
        if meta_path.exists() {
            fs::remove_file(&meta_path)
                .map_err(|e| format!("清理过期 {} 失败: {e}", meta_path.display()))?;
        }
        return Ok(inspect_claude_ui_patch(paths));
    };

    let meta = read_patch_meta(paths);
    let app_marker = serde_json::from_slice::<ClaudePatchMarker>(app_mb).ok();
    let ion_marker = serde_json::from_slice::<ClaudePatchMarker>(ion_mb).ok();

    let expected_app_sha = meta
        .as_ref()
        .map(|m| m.original_app_asar_sha256.as_str())
        .or_else(|| app_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
        .unwrap_or("");
    let expected_ion_sha = meta
        .as_ref()
        .map(|m| m.original_ion_asar_sha256.as_str())
        .or_else(|| ion_marker.as_ref().map(|m| m.original_asar_sha256.as_str()))
        .unwrap_or("");

    let clean_app_bytes = verify_clean_backup_file(paths, "app.asar.orig", expected_app_sha)?;
    let clean_ion_bytes = verify_clean_backup_file(paths, "ion-dist.asar.orig", expected_ion_sha)?;

    // Pre-flight permission probe before writing restored files
    probe_bundle_write_access(AppId::Claude, "restore", &target.app_asar_path)?;
    probe_bundle_write_access(AppId::Claude, "restore", &target.ion_asar_path)?;
    if let Some(ref plist_path) = target.info_plist_path {
        if backup_dir.join("Info.plist.orig").is_file() && plist_path.is_file() {
            probe_bundle_write_access(AppId::Claude, "restore", plist_path)?;
        }
    }
    if let Some(ref exe_path) = target.win_exe_path {
        if backup_dir.join("Claude.exe.orig").is_file() && exe_path.is_file() {
            probe_bundle_write_access(AppId::Claude, "restore", exe_path)?;
        }
    }

    let restore_exe_bytes: Option<Vec<u8>> = if target.win_exe_path.is_some() {
        let orig_exe = backup_dir.join("Claude.exe.orig");
        if orig_exe.is_file() {
            let bytes = fs::read(&orig_exe)
                .map_err(|e| format!("读取 {} 失败: {e}", orig_exe.display()))?;
            if let Some(expected_exe_sha) = meta
                .as_ref()
                .and_then(|m| m.original_win_exe_sha256.as_deref())
            {
                let actual_exe_sha = sha256_hex(&bytes);
                if !actual_exe_sha.eq_ignore_ascii_case(expected_exe_sha) {
                    return Err(format!(
                        "Claude.exe.orig SHA-256 校验不一致（期望 {expected_exe_sha}，实际 {actual_exe_sha}）"
                    ));
                }
            }
            Some(bytes)
        } else {
            None
        }
    } else {
        None
    };
    // `None` means the executable was missing before restore (rollback removes it again).
    let pre_op_exe_bytes: Option<Vec<u8>> = if restore_exe_bytes.is_some() {
        match target.win_exe_path {
            Some(ref exe_path) if exe_path.is_file() => Some(read_bundle_file_checked(
                AppId::Claude,
                "restore",
                exe_path,
            )?),
            _ => None,
        }
    } else {
        None
    };

    let mut staged_writes: Vec<StagedBundleWrite<'_>> = Vec::new();
    let stage_result: Result<(), String> = (|| {
        // Same commit order as patch: on Windows commit `claude.exe` first so a locked client
        // fails before either ASAR is touched.
        if let (Some(ref exe_path), Some(ref bytes)) = (&target.win_exe_path, &restore_exe_bytes) {
            let exe_tmp =
                stage_bundle_file_checked(AppId::Claude, "restore", exe_path, bytes, false)?;
            staged_writes.push(StagedBundleWrite {
                tmp_path: exe_tmp,
                target_path: exe_path.clone(),
                pre_op_bytes: pre_op_exe_bytes.as_deref(),
            });
        }
        let app_tmp = stage_bundle_file_checked(
            AppId::Claude,
            "restore",
            &target.app_asar_path,
            &clean_app_bytes,
            false,
        )?;
        staged_writes.push(StagedBundleWrite {
            tmp_path: app_tmp,
            target_path: target.app_asar_path.clone(),
            pre_op_bytes: Some(&current_app_bytes),
        });
        let ion_tmp = stage_bundle_file_checked(
            AppId::Claude,
            "restore",
            &target.ion_asar_path,
            &clean_ion_bytes,
            false,
        )?;
        staged_writes.push(StagedBundleWrite {
            tmp_path: ion_tmp,
            target_path: target.ion_asar_path.clone(),
            pre_op_bytes: Some(&current_ion_bytes),
        });
        Ok(())
    })();
    if let Err(err) = stage_result {
        for write in &staged_writes {
            let _ = fs::remove_file(&write.tmp_path);
        }
        return Err(err);
    }
    commit_staged_bundle_writes_checked(AppId::Claude, "restore", &staged_writes)?;

    let mut restored_full_signature = false;
    if target.bundle_root.is_some() {
        let orig_plist = backup_dir.join("Info.plist.orig");
        if orig_plist.is_file() {
            if let Some(ref dst_plist) = target.info_plist_path {
                let bytes = fs::read(&orig_plist)
                    .map_err(|e| format!("读取 {} 失败: {e}", orig_plist.display()))?;
                write_bundle_file_checked(AppId::Claude, "restore", dst_plist, &bytes, false)?;
            }
        }

        let orig_bin = backup_dir.join("MacOS_Claude.orig");
        let orig_cr = backup_dir.join("CodeResources.orig");
        let mut restored_bin = false;
        let mut restored_cr = false;

        if orig_bin.is_file() {
            if let Some(ref dst_bin) = target.macos_bin_path {
                let bytes = fs::read(&orig_bin)
                    .map_err(|e| format!("读取 {} 失败: {e}", orig_bin.display()))?;
                write_bundle_file_checked(AppId::Claude, "restore", dst_bin, &bytes, true)?;
                restored_bin = true;
            }
        }

        if orig_cr.is_file() {
            if let Some(ref dst_cr) = target.code_resources_path {
                let bytes = fs::read(&orig_cr)
                    .map_err(|e| format!("读取 {} 失败: {e}", orig_cr.display()))?;
                write_bundle_file_checked(AppId::Claude, "restore", dst_cr, &bytes, false)?;
                restored_cr = true;
            }
        }

        #[cfg(target_os = "macos")]
        if !paths.is_test {
            if let Some(ref bundle_root) = target.bundle_root {
                restore_macos_electron_framework_and_helpers(bundle_root, &backup_dir)?;
            }
        }

        restored_full_signature = orig_plist.is_file() && restored_bin && restored_cr;
    }

    if meta_path.exists() {
        fs::remove_file(&meta_path)
            .map_err(|e| format!("清理 {} 失败: {e}", meta_path.display()))?;
    }

    #[cfg(target_os = "macos")]
    if !paths.is_test && !restored_full_signature {
        if let Some(ref bundle_root) = target.bundle_root {
            resign_macos_outer_bundle_for(AppId::Claude, "restore", bundle_root, &backup_dir)?;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = restored_full_signature;

    Ok(inspect_claude_ui_patch(paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::builtin_ui_patch_version;
    use crate::adapters::asar_patch::{parse_ui_patch_block_error, UiPatchBlockKind};
    use tempfile::TempDir;

    fn build_synthetic_asar(files: &[(&str, &[u8])]) -> (Vec<u8>, String) {
        let mut archive = AsarArchive::new_empty();
        for &(rel, content) in files {
            archive.set_file(rel, content.to_vec()).unwrap();
        }
        archive.pack().unwrap()
    }

    fn setup_fake_macos_claude_bundle(root: &Path, version: &str) -> (AppPaths, PathBuf) {
        let mut paths = AppPaths::for_test(root);
        let app_dir = root.join("Claude.app");
        let res_dir = app_dir.join("Contents").join("Resources");
        let macos_dir = app_dir.join("Contents").join("MacOS");
        let sig_dir = app_dir.join("Contents").join("_CodeSignature");
        fs::create_dir_all(&res_dir).unwrap();
        fs::create_dir_all(&macos_dir).unwrap();
        fs::create_dir_all(&sig_dir).unwrap();

        let pkg_json = format!(r#"{{"name":"claude-desktop","version":"{version}"}}"#);
        let shell_en = r#"{
            "3KbALjoPbx":"Claude needs to fix file ownership so auto-updates can work correctly.",
            "DLwCsMd5iw":"list the sites you’re signed into in {browser}",
            "existingKey":"Settings"
        }"#;
        let shell_zh = r#"{
            "existingKey":"设置（原厂）"
        }"#;
        let index_js = r#"const QVe={en:"en-US",de:"de-DE",fr:"fr-FR",ko:"ko-KR",ja:"ja-JP","es-419":"es-419","es-ES":"es-ES",it:"it-IT",hi:"hi-IN","pt-BR":"pt-BR","id-ID":"id-ID"};function sHe(f){return /[a-z]{2}-[A-Z]{2}/.test(f);}function nc(){return JSON.parse('{"version":"2.1.331","baseUrl":"https://downloads.claude.ai/claude-code-releases","sdkWrapperVersion":"0.3.331"}')}"#;
        let (app_asar_bytes, app_hdr_json) = build_synthetic_asar(&[
            ("package.json", pkg_json.as_bytes()),
            ("resources/i18n/en-US.json", shell_en.as_bytes()),
            ("resources/i18n/zh-Hans.json", shell_zh.as_bytes()),
            (".vite/build/index.js", index_js.as_bytes()),
        ]);

        let ion_en = r#"{
            "k1":"Settings",
            "k2":"New chat",
            "k3":"Upload CSVs for Claude to analyze quantitative data with high accuracy and create interactive data visualizations.",
            "k4":"Untranslated futuristic string {foo}"
        }"#;
        let ion_dyn_en = r#"{
            "2EcGZn58SU":"Auto thinking",
            "u8n5HzNZ2R":"Extended thinking",
            "vv9L/MN3/H":"High"
        }"#;
        let ion_chunk = r#"const SUPPORTED=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];const NAMES={"en-US":{name:"English (United States)",localName:"English (United States)"},"id-ID":{name:"Indonesian (Indonesia)",localName:"Indonesia (Indonesia)"}};"#;
        let (ion_asar_bytes, ion_hdr_json) = build_synthetic_asar(&[
            ("i18n/en-US.json", ion_en.as_bytes()),
            ("i18n/dynamic/en-US.json", ion_dyn_en.as_bytes()),
            ("assets/v1/index-abc.js", ion_chunk.as_bytes()),
        ]);

        fs::write(res_dir.join("app.asar"), &app_asar_bytes).unwrap();
        fs::write(res_dir.join("ion-dist.asar"), &ion_asar_bytes).unwrap();

        let app_hdr_sha = sha256_hex(app_hdr_json.as_bytes());
        let ion_hdr_sha = sha256_hex(ion_hdr_json.as_bytes());
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>ElectronAsarIntegrity</key>
<dict>
  <key>Resources/app.asar</key>
  <dict><key>algorithm</key><string>SHA256</string><key>hash</key><string>{app_hdr_sha}</string></dict>
  <key>Resources/ion-dist.asar</key>
  <dict><key>algorithm</key><string>SHA256</string><key>hash</key><string>{ion_hdr_sha}</string></dict>
</dict>
</dict></plist>"#
        );
        fs::write(app_dir.join("Contents").join("Info.plist"), plist).unwrap();
        fs::write(macos_dir.join("Claude"), format!("BIN-{version}")).unwrap();
        fs::write(sig_dir.join("CodeResources"), format!("SIG-{version}")).unwrap();

        paths.claude_app_override_dir = Some(app_dir.clone());
        (paths, app_dir)
    }

    #[test]
    fn icu_compatibility_validator_checks_vars_plurals_and_xml_tags() {
        assert!(validate_icu_compatibility("Hello {name}", "你好 {name}"));
        assert!(validate_icu_compatibility(
            "{count, plural, one {# item} other {# items}}",
            "{count, plural, other {# 项}}"
        ));
        assert!(validate_icu_compatibility(
            "Click <link>here</link> or <kbd>Enter</kbd>",
            "点击<link>这里</link>或按 <kbd>Enter</kbd>"
        ));
        assert!(!validate_icu_compatibility("Hello {name}", "你好 {user}"));
        assert!(!validate_icu_compatibility("Hello {name}", "你好 {name"));
        assert!(!validate_icu_compatibility(
            "Click <link>here</link>",
            "点击这里"
        ));
        assert!(!validate_icu_compatibility(
            "Click <link>here</link>",
            "点击<link>这里</other>"
        ));
    }

    #[test]
    fn claude_macos_dual_asar_patch_idempotent_upgrade_and_lossless_restore() {
        let tmp = TempDir::new().unwrap();
        let (paths, app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "6.28899.6");
        let app_asar_path = app_dir.join("Contents/Resources/app.asar");
        let ion_asar_path = app_dir.join("Contents/Resources/ion-dist.asar");
        let plist_path = app_dir.join("Contents/Info.plist");
        let bin_path = app_dir.join("Contents/MacOS/Claude");
        let cr_path = app_dir.join("Contents/_CodeSignature/CodeResources");

        let orig_app = fs::read(&app_asar_path).unwrap();
        let orig_ion = fs::read(&ion_asar_path).unwrap();
        let orig_plist = fs::read(&plist_path).unwrap();
        let orig_bin = fs::read(&bin_path).unwrap();
        let orig_cr = fs::read(&cr_path).unwrap();

        assert_eq!(inspect_claude_ui_patch(&paths).status, UiPatchStatus::Unpatched);

        let patched = patch_claude_ui_for_paths(&paths).unwrap();
        assert_eq!(patched.status, UiPatchStatus::Patched);
        assert!(patched.has_valid_backup);
        assert_eq!(
            patched.patch_version.as_deref(),
            Some(builtin_ui_patch_version(AppId::Claude))
        );

        // Verify app.asar mutations
        let patched_app_bytes = fs::read(&app_asar_path).unwrap();
        let app_arc = AsarArchive::parse(&patched_app_bytes).unwrap();
        let index_js = std::str::from_utf8(app_arc.get_file(".vite/build/index.js").unwrap()).unwrap();
        assert_eq!(index_js.matches(CLAUDE_PATCH_GUARD_COMMENT).count(), 1);
        assert!(index_js.contains(r#""zh-Hans":"zh-Hans""#));
        assert!(index_js.contains("[a-z]{2,3}-[A-Za-z0-9]{2,8}"));

        let shell_zh: Map<String, Value> =
            serde_json::from_slice(app_arc.get_file("resources/i18n/zh-Hans.json").unwrap()).unwrap();
        assert_eq!(shell_zh.get("existingKey").and_then(Value::as_str), Some("设置（原厂）"));
        assert!(shell_zh.contains_key("3KbALjoPbx"));
        assert!(shell_zh.contains_key("DLwCsMd5iw"));

        // Verify ion-dist.asar mutations
        let patched_ion_bytes = fs::read(&ion_asar_path).unwrap();
        let ion_arc = AsarArchive::parse(&patched_ion_bytes).unwrap();
        let chunk = std::str::from_utf8(ion_arc.get_file("assets/v1/index-abc.js").unwrap()).unwrap();
        assert_eq!(chunk.matches(CLAUDE_PATCH_GUARD_COMMENT).count(), 1);
        assert!(chunk.contains(r#""id-ID","zh-Hans"]"#));
        assert!(chunk.contains(r#""zh-Hans":{name:"Chinese (Simplified)",localName:"中文（简体）"}"#));

        let ion_zh: Map<String, Value> =
            serde_json::from_slice(ion_arc.get_file("i18n/zh-Hans.json").unwrap()).unwrap();
        assert_eq!(ion_zh.len(), 4);
        assert_eq!(ion_zh.get("k1").and_then(Value::as_str), Some("设置（原厂）"));
        assert_eq!(ion_zh.get("k4").and_then(Value::as_str), Some("Untranslated futuristic string {foo}"));

        let dyn_zh: Map<String, Value> =
            serde_json::from_slice(ion_arc.get_file("i18n/dynamic/zh-Hans.json").unwrap()).unwrap();
        assert_eq!(dyn_zh.get("2EcGZn58SU").and_then(Value::as_str), Some("自动思考"));

        // Verify dual Info.plist hashes updated
        let updated_plist = fs::read_to_string(&plist_path).unwrap();
        assert!(updated_plist.contains(&extract_asar_header_sha256(&patched_app_bytes).unwrap()));
        assert!(updated_plist.contains(&extract_asar_header_sha256(&patched_ion_bytes).unwrap()));

        // Idempotent second patch
        let second = patch_claude_ui_for_paths(&paths).unwrap();
        assert_eq!(second.status, UiPatchStatus::Patched);
        assert_eq!(fs::read(ui_patch_backup_dir(&paths).join("app.asar.orig")).unwrap(), orig_app);
        assert_eq!(fs::read(ui_patch_backup_dir(&paths).join("ion-dist.asar.orig")).unwrap(), orig_ion);

        // Lossless restore
        let restored = restore_claude_ui_for_paths(&paths).unwrap();
        assert_eq!(restored.status, UiPatchStatus::Unpatched);
        assert_eq!(fs::read(&app_asar_path).unwrap(), orig_app);
        assert_eq!(fs::read(&ion_asar_path).unwrap(), orig_ion);
        assert_eq!(fs::read(&plist_path).unwrap(), orig_plist);
        assert_eq!(fs::read(&bin_path).unwrap(), orig_bin);
        assert_eq!(fs::read(&cr_path).unwrap(), orig_cr);

        // Upgrade detection & safe restore (no downgrade)
        patch_claude_ui_for_paths(&paths).unwrap();
        let (_, _) = setup_fake_macos_claude_bundle(tmp.path(), "6.29000.0");
        let upgraded_ion = fs::read(&ion_asar_path).unwrap();
        assert_eq!(
            inspect_claude_ui_patch(&paths).status,
            UiPatchStatus::OutdatedAfterUpgrade
        );
        let safe_restore = restore_claude_ui_for_paths(&paths).unwrap();
        assert_eq!(safe_restore.status, UiPatchStatus::Unpatched);
        assert_eq!(fs::read(&ion_asar_path).unwrap(), upgraded_ion);
    }

    #[test]
    fn windows_squirrel_numeric_semver_and_msix_guard() {
        let tmp = TempDir::new().unwrap();
        let sq_root = tmp.path().join("AnthropicClaude");
        let old_res = sq_root.join("app-6.9999.0").join("resources");
        let new_res = sq_root.join("app-6.28899.6").join("resources");
        fs::create_dir_all(&old_res).unwrap();
        fs::create_dir_all(&new_res).unwrap();
        let (dummy, _) = build_synthetic_asar(&[("package.json", br#"{"version":"6.28899.6"}"#)]);
        fs::write(old_res.join("app.asar"), &dummy).unwrap();
        fs::write(old_res.join("ion-dist.asar"), &dummy).unwrap();
        fs::write(new_res.join("app.asar"), &dummy).unwrap();
        fs::write(new_res.join("ion-dist.asar"), &dummy).unwrap();

        match resolve_target_from_dir(&sq_root, None) {
            ClaudeTargetResolution::Found(t) => {
                assert!(t.app_asar_path.to_string_lossy().contains("app-6.28899.6"));
            }
            _ => panic!("expected numeric semver resolution to pick app-6.28899.6"),
        }

        // MSIX WindowsApps guard
        let mut msix_paths = AppPaths::for_test(tmp.path());
        let msix_dir = tmp.path().join("WindowsApps").join("Claude_1.0");
        fs::create_dir_all(&msix_dir).unwrap();
        msix_paths.claude_app_override_dir = Some(msix_dir);
        assert_eq!(
            inspect_claude_ui_patch(&msix_paths).status,
            UiPatchStatus::Unsupported
        );
        let err = patch_claude_ui_for_paths(&msix_paths).unwrap_err();
        let prompt = parse_ui_patch_block_error(&err).expect("must emit structured MSIX block");
        assert_eq!(prompt.kind, UiPatchBlockKind::WindowsMsixReadOnly);
    }

    #[test]
    fn cloud_overlay_pack_triggers_update_available_and_auto_sync() {
        let tmp = TempDir::new().unwrap();
        let (paths, app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "1.1.0");
        let ion_asar_path = app_dir.join("Contents").join("Resources").join("ion-dist.asar");

        let mut st = crate::config::read_switch_state(&paths);
        st.prefer_chinese_ui = true;
        crate::config::save_switch_state(&paths, &st).unwrap();

        // 1. Initial patch uses built-in version and has no pending update
        let first = patch_claude_ui_for_paths(&paths).unwrap();
        assert_eq!(first.status, UiPatchStatus::Patched);
        assert!(!first.update_available);
        assert_eq!(
            first.patch_version.as_deref(),
            Some(builtin_ui_patch_version(AppId::Claude))
        );

        // 2. Installing a newer cloud dictionary overlay marks update_available = true
        let overlay = r#"{"New chat":"全新会话（云端词典）"}"#.as_bytes();
        let sha = sha256_hex(overlay);
        assert!(crate::adapters::install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.9",
            overlay,
            Some(&sha),
            None,
        )
        .unwrap());

        let before_sync = inspect_claude_ui_patch(&paths);
        assert_eq!(before_sync.status, UiPatchStatus::Patched);
        assert!(before_sync.update_available);

        // 3. Background auto-sync upgrades the patch seamlessly with the overlay translation
        let report = crate::auto_sync_pending_ui_patches_for_paths(&paths, None);
        assert_eq!(report.updated, vec![AppId::Claude]);

        let after_sync = inspect_claude_ui_patch(&paths);
        assert_eq!(after_sync.status, UiPatchStatus::Patched);
        assert!(!after_sync.update_available);
        assert_eq!(
            after_sync.patch_version.as_deref(),
            Some(format!("{}+pack.20261123.9", builtin_ui_patch_version(AppId::Claude)).as_str())
        );

        let ion_arc = AsarArchive::parse(&fs::read(&ion_asar_path).unwrap()).unwrap();
        let zh_map: Map<String, Value> =
            serde_json::from_slice(ion_arc.get_file("i18n/zh-Hans.json").unwrap()).unwrap();
        assert_eq!(
            zh_map.get("k2").and_then(Value::as_str),
            Some("全新会话（云端词典）")
        );
    }

    #[test]
    fn auto_sync_failure_emits_terminal_error_progress_and_records_failed_app() {
        let tmp = TempDir::new().unwrap();
        let (paths, _app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "1.1.0");

        let mut st = crate::config::read_switch_state(&paths);
        st.prefer_chinese_ui = true;
        crate::config::save_switch_state(&paths, &st).unwrap();

        patch_claude_ui_for_paths(&paths).unwrap();

        // A newer overlay pack marks the existing patch as updatable.
        let overlay = r#"{"New chat":"全新会话（云端词典）"}"#.as_bytes();
        let sha = sha256_hex(overlay);
        assert!(crate::adapters::install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.9",
            overlay,
            Some(&sha),
            None,
        )
        .unwrap());
        assert!(inspect_claude_ui_patch(&paths).update_available);

        // Corrupt the clean backup so every patch attempt deterministically fails.
        let backup_dir = ui_patch_backup_dir(&paths);
        fs::write(backup_dir.join("app.asar.orig"), b"corrupted-backup").unwrap();

        // Repeated auto-sync attempts must each terminate with a readable error event
        // instead of stalling the UI progress bar at the first milestone (18% -> visual 40%).
        // Parallel unit tests may briefly hold the global patch lock; retry until this call
        // actually acquires it (busy calls intentionally return an empty report immediately).
        for attempt in 0..2 {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let (report, events) = loop {
                let mut events = Vec::new();
                let report = crate::auto_sync_pending_ui_patches_for_paths_with_progress(
                    &paths,
                    None,
                    |evt| events.push(evt),
                );
                if !events.is_empty()
                    || !report.failed.is_empty()
                    || !report.updated.is_empty()
                    || std::time::Instant::now() >= deadline
                {
                    break (report, events);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            assert!(report.updated.is_empty(), "attempt {attempt}: no app should update");
            assert_eq!(report.failed.len(), 1, "attempt {attempt}: must record failure");
            assert_eq!(report.failed[0].0, AppId::Claude);
            assert!(
                report.failed[0].1.contains("SHA-256") || report.failed[0].1.contains("备份"),
                "attempt {attempt}: readable failure expected, got {}",
                report.failed[0].1
            );

            let first = events.first().expect("must emit start progress");
            assert_eq!(first.stage, "patching");
            assert_eq!(first.percent, 18);
            let last = events.last().expect("must emit terminal progress event");
            assert_eq!(last.stage, "error");
            assert_eq!(last.percent, 100);
            assert!(last.message.contains("自动更新汉化未完成"));
            assert!(last.message.contains("Claude"));
            assert!(last.message.contains("SHA-256") || last.message.contains("备份"));
        }
    }

    #[test]
    fn repeated_identical_auto_sync_failure_suppresses_whole_round_without_reopening_progress() {
        let tmp = TempDir::new().unwrap();
        let (paths, _app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "1.1.0");
        let mut st = crate::config::read_switch_state(&paths);
        st.prefer_chinese_ui = true;
        crate::config::save_switch_state(&paths, &st).unwrap();

        patch_claude_ui_for_paths(&paths).unwrap();
        let overlay = r#"{"New chat":"全新会话（云端词典）"}"#.as_bytes();
        let sha = sha256_hex(overlay);
        assert!(crate::adapters::install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.9",
            overlay,
            Some(&sha),
            None,
        )
        .unwrap());
        let backup_dir = ui_patch_backup_dir(&paths);
        fs::write(backup_dir.join("app.asar.orig"), b"corrupted-backup").unwrap();

        let run_round = |previous_error: Option<String>| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let mut events = Vec::new();
                let (report, next_error, progress_emitted) =
                    crate::execute_auto_sync_round_with_dedupe(
                        &paths,
                        previous_error.clone(),
                        |evt| events.push(evt.clone()),
                    );
                if !events.is_empty()
                    || !report.failed.is_empty()
                    || std::time::Instant::now() >= deadline
                {
                    return (report, next_error, progress_emitted, events);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };

        // First failure round: start + terminal error are both delivered.
        let (report1, error1, emitted1, events1) = run_round(None);
        assert_eq!(report1.failed.len(), 1);
        assert!(emitted1);
        assert_eq!(events1.first().map(|e| e.stage.as_str()), Some("patching"));
        assert_eq!(events1.first().map(|e| e.percent), Some(18));
        assert_eq!(events1.last().map(|e| e.stage.as_str()), Some("error"));
        assert_eq!(events1.last().map(|e| e.percent), Some(100));
        let error1 = error1.expect("failure signature must be recorded");

        // Identical retry: the WHOLE round is suppressed — no 18% patching event reopens the
        // progress card only to miss its terminal event.
        let (report2, error2, emitted2, events2) = run_round(Some(error1.clone()));
        assert_eq!(report2.failed.len(), 1);
        assert!(!emitted2, "identical repeated failure must not emit any progress event");
        assert!(events2.is_empty(), "no start/terminal event may be emitted: {events2:?}");
        assert_eq!(error2.as_deref(), Some(error1.as_str()));

        // A changed failure message is delivered again (start + new terminal error).
        fs::remove_file(backup_dir.join("app.asar.orig")).unwrap();
        let (report3, error3, emitted3, events3) = run_round(error2);
        assert_eq!(report3.failed.len(), 1);
        assert!(emitted3);
        assert_eq!(events3.first().map(|e| e.stage.as_str()), Some("patching"));
        assert_eq!(events3.first().map(|e| e.percent), Some(18));
        assert_eq!(events3.last().map(|e| e.stage.as_str()), Some("error"));
        assert_eq!(events3.last().map(|e| e.percent), Some(100));
        assert!(
            events3
                .last()
                .is_some_and(|e| e.message.contains("缺少") || e.message.contains("备份")),
            "expected missing-backup error, got {:?}",
            events3.last()
        );
        let error3 = error3.expect("changed failure signature must be recorded");
        assert_ne!(error3, error1);

        // Identical changed failure again is also fully suppressed.
        let (_report4, error4, emitted4, events4) = run_round(Some(error3.clone()));
        assert!(!emitted4);
        assert!(events4.is_empty());
        assert_eq!(error4.as_deref(), Some(error3.as_str()));
    }

    #[test]
    fn manual_toggle_surfaces_non_permission_patch_failures_instead_of_claiming_success() {
        let tmp = TempDir::new().unwrap();
        let (paths, _app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "1.1.0");

        let mut st = crate::config::read_switch_state(&paths);
        st.prefer_chinese_ui = true;
        crate::config::save_switch_state(&paths, &st).unwrap();

        patch_claude_ui_for_paths(&paths).unwrap();
        let overlay = r#"{"New chat":"全新会话（云端词典）"}"#.as_bytes();
        let sha = sha256_hex(overlay);
        assert!(crate::adapters::install_i18n_pack_bytes(
            &paths,
            AppId::Claude,
            "20261123.9",
            overlay,
            Some(&sha),
            None,
        )
        .unwrap());
        fs::write(ui_patch_backup_dir(&paths).join("app.asar.orig"), b"corrupted-backup").unwrap();

        let mut events = Vec::new();
        let err = crate::apply_prefer_chinese_ui_for_paths_with_progress(
            &paths,
            true,
            true,
            false,
            |evt| events.push(evt),
        )
        .expect_err("non-permission patch failure must surface as Err");
        assert!(err.contains("界面汉化未完成"), "unexpected error: {err}");
        assert!(err.contains("Claude"));
        let last = events.last().expect("must emit terminal event");
        assert_eq!(last.stage, "error");
        assert_eq!(last.percent, 100);
        // Config layer still committed before the ASAR failure.
        assert!(crate::config::read_switch_state(&paths).prefer_chinese_ui);
    }

    #[test]
    fn patch_cleans_stale_temp_leftovers_and_repeated_patches_keep_backups_clean() {
        let tmp = TempDir::new().unwrap();
        let (paths, app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "1.1.0");
        let res_dir = app_dir.join("Contents").join("Resources");
        let backup_dir = ui_patch_backup_dir(&paths);
        fs::create_dir_all(&backup_dir).unwrap();
        let stale_files = [
            res_dir.join(".app.asar.tako-tmp.99999.deadbeef"),
            res_dir.join(".tako-perm-probe.99999.deadbeef"),
            backup_dir.join(".entitlements.99999.plist"),
            backup_dir.join(".patch-meta.json.tmp.99999.deadbeef"),
        ];
        for file in &stale_files {
            fs::write(file, b"stale").unwrap();
        }

        patch_claude_ui_for_paths(&paths).expect("first patch must clean stale temps and succeed");
        for file in &stale_files {
            assert!(
                !file.exists(),
                "stale temp {} must be cleaned up",
                file.display()
            );
        }

        let orig_before = fs::read(backup_dir.join("app.asar.orig")).unwrap();
        patch_claude_ui_for_paths(&paths).expect("second patch must be idempotent");
        patch_claude_ui_for_paths(&paths).expect("third patch must be idempotent");
        assert_eq!(
            fs::read(backup_dir.join("app.asar.orig")).unwrap(),
            orig_before,
            "repeated patches must never overwrite the clean original backup"
        );
        assert_eq!(inspect_claude_ui_patch(&paths).status, UiPatchStatus::Patched);
    }

    #[test]
    fn claude_code_mirror_base_url_patch_routes_only_3p_and_is_idempotent() {
        let sample = r#"function nc(){return JSON.parse('{"version":"2.1.331","baseUrl":"https://downloads.claude.ai/claude-code-releases","sdkWrapperVersion":"0.3.331"}')}"#;
        let (patched, changed) = patch_claude_code_mirror_base_url(sample);
        assert!(changed);
        assert!(patched.contains("127.0.0.1:18419/claude-code-releases"));
        assert!(patched.contains("https://downloads.claude.ai/claude-code-releases"));
        assert!(patched.contains("/claude-3p"));

        // Second pass must be a no-op.
        let (second, changed_again) = patch_claude_code_mirror_base_url(&patched);
        assert!(!changed_again);
        assert_eq!(second, patched);

        // Double-quoted JSON.parse("...") is skipped safely rather than producing invalid JS.
        let double_quoted = r#"JSON.parse("{\"baseUrl\":\"https://downloads.claude.ai/claude-code-releases\"}")"#;
        let (untouched, dq_changed) = patch_claude_code_mirror_base_url(double_quoted);
        assert!(!dq_changed);
        assert_eq!(untouched, double_quoted);
    }

    #[test]
    fn claude_code_mirror_patch_rebakes_port_when_active_port_changes() {
        let sample = r#"function nc(){return JSON.parse('{"version":"2.1.331","baseUrl":"https://downloads.claude.ai/claude-code-releases","sdkWrapperVersion":"0.3.331"}')}"#;
        let (baked_18419, changed) = patch_claude_code_mirror_base_url_for_port(sample, 18419);
        assert!(changed);
        assert!(baked_18419.contains("http://127.0.0.1:18419/claude-code-releases"));
        let (idempotent, changed_again) =
            patch_claude_code_mirror_base_url_for_port(&baked_18419, 18419);
        assert!(!changed_again);
        assert_eq!(idempotent, baked_18419);

        // Already-baked 18419 snippet must follow the new active port 18420.
        let (rebaked, rebaked_changed) =
            patch_claude_code_mirror_base_url_for_port(&baked_18419, 18420);
        assert!(rebaked_changed);
        assert!(rebaked.contains("http://127.0.0.1:18420/claude-code-releases"));
        assert!(!rebaked.contains("127.0.0.1:18419"));
        // And stays idempotent once at 18420.
        let (stable, changed_stable) = patch_claude_code_mirror_base_url_for_port(&rebaked, 18420);
        assert!(!changed_stable);
        assert_eq!(stable, rebaked);
    }

    #[test]
    fn claude_ui_patch_reapplies_current_version_when_baked_port_differs() {
        let tmp = TempDir::new().unwrap();
        let (paths, app_dir) = setup_fake_macos_claude_bundle(tmp.path(), "6.28899.6");
        let app_asar_path = app_dir.join("Contents/Resources/app.asar");
        let read_index_js = || {
            let bytes = fs::read(&app_asar_path).unwrap();
            let arc = AsarArchive::parse(&bytes).unwrap();
            String::from_utf8(arc.get_file(".vite/build/index.js").unwrap().to_vec()).unwrap()
        };
        let read_marker = || {
            let bytes = fs::read(&app_asar_path).unwrap();
            let arc = AsarArchive::parse(&bytes).unwrap();
            serde_json::from_slice::<ClaudePatchMarker>(
                arc.get_file(PATCH_MARKER_FILE).unwrap(),
            )
            .unwrap()
        };

        let first = patch_claude_ui_for_paths_for_port(&paths, 18419).unwrap();
        assert_eq!(first.status, UiPatchStatus::Patched);
        assert!(read_index_js().contains("http://127.0.0.1:18419/claude-code-releases"));
        assert_eq!(read_marker().gateway_port, Some(18419));

        // Patch version is already current, but the baked port differs -> must re-patch.
        let second = patch_claude_ui_for_paths_for_port(&paths, 18420).unwrap();
        assert_eq!(second.status, UiPatchStatus::Patched);
        let index_js = read_index_js();
        assert!(index_js.contains("http://127.0.0.1:18420/claude-code-releases"));
        assert!(!index_js.contains("127.0.0.1:18419"));
        assert_eq!(read_marker().gateway_port, Some(18420));

        // Same version + same port stays a no-op.
        let third = patch_claude_ui_for_paths_for_port(&paths, 18420).unwrap();
        assert_eq!(third.status, UiPatchStatus::Patched);
        assert_eq!(read_marker().gateway_port, Some(18420));
    }

    #[test]
    fn claude_code_mirror_base_url_patch_rewrites_both_nested_and_top_level_rc_subpath() {
        // Exact 19.39161.7 layout: BOTH manifest.baseUrl AND top-level baseUrl carry /rc/<sha>.
        let sample = r#"function dr(){return JSON.parse('{"version":"2.1.354","manifest":{"version":"2.1.354","platforms":{"win32-x64":{"binary":"claude.exe.zst","checksum":"3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047","size":133244463},"darwin-arm64":{"binary":"claude.zst","checksum":"a1b0784bb7e33f44664f9d5017838ccd266b2d63264b9087eb4b24e790a58ec0","size":120487646,"bundle":{"checksum":"b8afcb8ba8716f0b7a743747088b3715735c8fbff08da877e0b441d30d606db7","size":120487424}}},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823","sdkWrapperVersion":"0.3.354-rc.20261221.t031929.sha953b9dc"}')}"#;
        let (patched, changed) = patch_claude_code_mirror_base_url(sample);
        assert!(changed);
        // Must have NO remaining unpatched "baseUrl":"https://downloads.claude.ai/..." literals!
        assert!(
            !patched.contains(r#""baseUrl":"https://downloads.claude.ai/claude-code-releases"#),
            "top-level baseUrl was left unpatched: {patched}"
        );
        // Both occurrences rewritten with preserved /rc/<sha> suffix
        assert_eq!(
            patched
                .matches("http://127.0.0.1:18419/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823")
                .count(),
            2
        );
        // Idempotent second pass
        let (second, changed_again) = patch_claude_code_mirror_base_url(&patched);
        assert!(!changed_again);
        assert_eq!(second, patched);

        // Self-healing: if an older patch only rewrote the 1st occurrence, a pass heals the 2nd!
        let partial = sample.replacen(
            r#""baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823""#,
            &CLAUDE_CODE_BASE_URL_JSON_PROP_TEMPLATE
                .replace("__PORT__", &crate::agy_proxy::active_gateway_port().to_string())
                .replace(
                    "__SUFFIX__",
                    "/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823",
                ),
            1,
        );
        let (healed, healed_changed) = patch_claude_code_mirror_base_url(&partial);
        assert!(healed_changed);
        assert_eq!(healed, patched);

        // Embedded spec parser handles both unpatched AND patched JS cleanly for Windows and macOS
        for src in [sample, patched.as_str()] {
            let win = parse_embedded_claude_code_spec_from_js(src, "win32-x64", false).unwrap();
            assert_eq!(win.version, "2.1.354");
            assert!(!win.use_bundle);
            assert_eq!(
                win.base_url,
                "https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"
            );
            assert_eq!(
                win.checksum,
                "3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047"
            );
            assert_eq!(win.archive_filename, "claude.exe.zst");
            assert_eq!(win.binary_rel_path, "claude.exe");

            let mac = parse_embedded_claude_code_spec_from_js(src, "darwin-arm64", true).unwrap();
            assert_eq!(mac.version, "2.1.354");
            assert!(mac.use_bundle);
            assert_eq!(
                mac.checksum,
                "b8afcb8ba8716f0b7a743747088b3715735c8fbff08da877e0b441d30d606db7"
            );
            assert_eq!(mac.archive_filename, "claude.app.tar.zst");
            assert_eq!(mac.binary_rel_path, "claude.app/Contents/MacOS/claude");
        }
    }

    #[test]
    fn read_embedded_claude_code_spec_works_before_and_after_asar_patch() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let app_dir = tmp.path().join("Claude.app");
        let res_dir = app_dir.join("Contents").join("Resources");
        fs::create_dir_all(&res_dir).unwrap();

        let rc_js = concat!(
            r#"const loc={en:"en-US",ja:"ja-JP",id:"id-ID"};const re=/[a-z]{2}-[A-Z]{2}/;"#,
            r#"function dr(){return JSON.parse('{"version":"2.1.354","manifest":{"version":"2.1.354","platforms":{"win32-x64":{"binary":"claude.exe.zst","checksum":"3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047","size":133244463},"darwin-arm64":{"binary":"claude.zst","checksum":"a1b0784bb7e33f44664f9d5017838ccd266b2d63264b9087eb4b24e790a58ec0","size":120487646,"bundle":{"checksum":"b8afcb8ba8716f0b7a743747088b3715735c8fbff08da877e0b441d30d606db7","size":120487424}}},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823","sdkWrapperVersion":"0.3.354-rc.20261221.t031929.sha953b9dc"}')}"#,
        );
        let (app_asar, _) = build_synthetic_asar(&[
            ("package.json", br#"{"version":"19.39161.7"}"#),
            ("resources/i18n/en-US.json", br#"{"k1":"New chat"}"#),
            (".vite/build/index.chunk-test.js", rc_js.as_bytes()),
        ]);
        let (ion_asar, _) = build_synthetic_asar(&[
            ("assets/index.js", br#"const locales=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];"#),
            ("i18n/en-US.json", br#"{"k1":"New chat"}"#),
            ("i18n/dynamic/en-US.json", br#"{}"#),
        ]);
        fs::write(res_dir.join("app.asar"), app_asar).unwrap();
        fs::write(res_dir.join("ion-dist.asar"), ion_asar).unwrap();

        let mut test_paths = paths;
        test_paths.claude_app_override_dir = Some(app_dir);

        let before_win =
            read_embedded_claude_code_spec_for_platform(&test_paths, "win32-x64", false).unwrap();
        assert_eq!(before_win.version, "2.1.354");
        assert_eq!(
            before_win.checksum,
            "3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047"
        );

        // Apply UI patch and confirm BOTH baseUrl entries are rewritten in app.asar
        patch_claude_ui_for_paths(&test_paths).unwrap();
        let patched_bytes = fs::read(res_dir.join("app.asar")).unwrap();
        let patched_arc = AsarArchive::parse(&patched_bytes).unwrap();
        let patched_js =
            std::str::from_utf8(patched_arc.get_file(".vite/build/index.chunk-test.js").unwrap())
                .unwrap();
        assert!(
            !patched_js.contains(r#""baseUrl":"https://downloads.claude.ai/claude-code-releases"#)
        );
        assert_eq!(
            patched_js
                .matches("http://127.0.0.1:18419/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823")
                .count(),
            2
        );

        // Spec reader still extracts identical metadata from the patched ASAR
        let after_mac =
            read_embedded_claude_code_spec_for_platform(&test_paths, "darwin-arm64", true).unwrap();
        assert_eq!(after_mac.version, "2.1.354");
        assert!(after_mac.use_bundle);
        assert_eq!(
            after_mac.checksum,
            "b8afcb8ba8716f0b7a743747088b3715735c8fbff08da877e0b441d30d606db7"
        );
    }

    #[test]
    fn embedded_claude_code_parser_and_patcher_handle_utf8_boundaries_and_decoy_mentions() {
        // Multi-byte UTF-8 padding (~33 KiB) + an earlier decoy mention of "claude-code-releases"
        // outside JSON.parse('...'), plus semicolon terminator after JSON.parse('...').
        let mut js = "/* 中文注释与多字节边界—✓ */\n".repeat(1200);
        js.push_str(r#"const warnMsg = "cannot reach https://downloads.claude.ai/claude-code-releases";"#);
        js.push_str(
            r#"const cfg=JSON.parse('{"version":"2.1.354","manifest":{"version":"2.1.354","platforms":{"win32-x64":{"binary":"claude.exe.zst","checksum":"3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047","size":133244463}},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"}');const tail="中文尾巴";"#,
        );

        let (patched, changed) = patch_claude_code_mirror_base_url(&js);
        assert!(changed);
        assert_eq!(
            patched
                .matches("http://127.0.0.1:18419/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823")
                .count(),
            2
        );
        // Decoy outside JSON.parse('...') must remain untouched
        assert!(patched.contains(r#"const warnMsg = "cannot reach https://downloads.claude.ai/claude-code-releases";"#));

        for src in [js.as_str(), patched.as_str()] {
            let spec = parse_embedded_claude_code_spec_from_js(src, "win32-x64", false)
                .expect("must skip decoy and parse real manifest");
            assert_eq!(spec.version, "2.1.354");
            assert_eq!(
                spec.base_url,
                "https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"
            );
        }
    }

    #[test]
    fn embedded_claude_code_parser_handles_multibyte_utf8_inside_json_parse() {
        // 1) Unrelated preceding JSON.parse('...') containing multi-byte UTF-8 right before a decoy
        //    "claude-code-releases" mention, PLUS multi-byte UTF-8 inside the real manifest itself.
        let js = concat!(
            r#"const i18n=JSON.parse('{"msg":"中文—✓","tip":"不能连接"}');"#,
            r#"const decoy="claude-code-releases";"#,
            r#"const cfg=JSON.parse('{"note":"内置镜像—中文✓","version":"2.1.354","manifest":{"version":"2.1.354","platforms":{"win32-x64":{"binary":"claude.exe.zst","checksum":"3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047","size":133244463}},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"},"baseUrl":"https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823","tail":"完成—✓"}');"#,
        );

        let (patched, changed) = patch_claude_code_mirror_base_url(js);
        assert!(changed);

        for src in [js, patched.as_str()] {
            let spec = parse_embedded_claude_code_spec_from_js(src, "win32-x64", false)
                .expect("must not panic on multi-byte UTF-8 inside JSON.parse('...')");
            assert_eq!(spec.version, "2.1.354");
            assert_eq!(
                spec.checksum,
                "3c0bcad9fa80dc5c31343815bd265e524e1b0e1287d127e1da342611ee663047"
            );
            assert_eq!(
                spec.base_url,
                "https://downloads.claude.ai/claude-code-releases/rc/953b9dcc1f3e9f855ae1ace54305cac95e733823"
            );
        }
    }

    #[test]
    fn claude_macos_mock_keychain_patch_injects_once_after_use_strict_and_is_idempotent() {
        let sample = "\"use strict\";console.log('claude main');";
        let (patched, changed) = patch_claude_macos_mock_keychain(sample);
        assert!(changed);
        assert!(patched.starts_with("\"use strict\";\n/* tako-claude-3p-mock-keychain-v1 */\n"));
        assert!(patched.contains("use-mock-keychain"));
        assert!(patched.contains("Claude-3p"));
        assert!(patched.ends_with("console.log('claude main');"));

        let (second, changed_again) = patch_claude_macos_mock_keychain(&patched);
        assert!(!changed_again);
        assert_eq!(second, patched);
    }

    #[test]
    fn legacy_ui_polish_style_is_stripped_and_nothing_is_injected() {
        // 干净 HTML：不注入任何自定义样式，不改动内容。
        let clean_html = "<!doctype html><html><head></head><body><div id=\"root\"></div></body></html>";
        let (out, changed) = strip_legacy_ui_polish_style(clean_html);
        assert!(!changed);
        assert_eq!(out, clean_html);

        // 2026-12-21 回归防线：模拟老补丁注入的 V1 全套布局规则——重新打补丁时必须
        // 按 style id 整体剥离且不注入任何替代物，输出回到干净 HTML。
        let legacy_html = concat!(
            "<!doctype html><html><head></head><body><div id=\"root\"></div>",
            "<style id=\"tako-claude-code-landing-polish\">/* __TAKO_CLAUDE_UI_POLISH_V1__ */",
            "[data-testid=\"epitaxy-start-card\"] .w-80{width:min(100%,40rem)!important}",
            "@media (min-height:680px){.epitaxy-chat-panel:has([data-testid=\"epitaxy-start-card\"]) .epitaxy-prompt{margin-bottom:clamp(1.5rem,11vh,6.25rem)}}",
            "</style></body></html>"
        );
        let (stripped, changed) = strip_legacy_ui_polish_style(legacy_html);
        assert!(changed);
        assert_eq!(stripped, clean_html);
        assert!(!stripped.contains(CLAUDE_UI_POLISH_STYLE_ID));
        assert!(!stripped.contains("epitaxy"));

        // 剥离幂等：二次处理不再有任何动作。
        let (again, changed_again) = strip_legacy_ui_polish_style(&stripped);
        assert!(!changed_again);
        assert_eq!(again, stripped);
    }

    #[test]
    fn icu_validator_accepts_single_quoted_literal_braces_and_cli_tags() {
        assert!(validate_icu_compatibility(
            "The JSON must be an object of settings — it should start with '{'.",
            "JSON 必须是设置对象 — 应以 '{' 开头。"
        ));
        assert!(validate_icu_compatibility(
            "No booted simulator found. Boot one with `xcrun simctl boot '<device>'`.",
            "未找到已启动的模拟器。请运行 `xcrun simctl boot '<device>'` 启动一个。"
        ));
        // Still rejects truly unclosed ICU braces or mismatched XML tags
        assert!(!validate_icu_compatibility(
            "Hello {name}",
            "你好 {name"
        ));
        assert!(!validate_icu_compatibility(
            "Click <link>here</link>",
            "点击 <link>这里"
        ));
    }

    #[test]
    fn js_format_message_extractor_and_frame_shell_meta_patch_work_and_are_idempotent() {
        let js = r#"
            const a = f({defaultMessage:"Approve with edits",id:"UJPHMm0vsr"});
            const b = f({id:"prOcQ9FPvY",defaultMessage:"Don\u2019t enter passwords here."});
            const c = f({defaultMessage:"Voice call",description:"btn",id:"/3Yo0ONwYu"});
            const d = f({id:'singleId',defaultMessage:'Can\'t connect'});
        "#;
        let mut extracted = HashMap::new();
        extract_js_format_messages(js, &mut extracted);
        assert_eq!(
            extracted.get("UJPHMm0vsr").map(String::as_str),
            Some("Approve with edits")
        );
        assert_eq!(
            extracted.get("prOcQ9FPvY").map(String::as_str),
            Some("Don\u{2019}t enter passwords here.")
        );
        assert_eq!(
            extracted.get("/3Yo0ONwYu").map(String::as_str),
            Some("Voice call")
        );
        assert_eq!(
            extracted.get("singleId").map(String::as_str),
            Some("Can't connect")
        );

        let html = r#"<!doctype html><html><head><meta name="frame-shell-i18n" data-shipped="en-US,de-DE" data-catalogs="de-DE:7ff29108bb22"></head><body></body></html>"#;
        let (patched, changed) = patch_frame_shell_html_meta(html, "0123456789ab");
        assert!(changed);
        assert!(patched.contains(r#"data-shipped="en-US,de-DE,zh-Hans""#));
        assert!(patched.contains(r#"data-catalogs="de-DE:7ff29108bb22,zh-Hans:0123456789ab""#));

        let (second, changed_again) = patch_frame_shell_html_meta(&patched, "0123456789ab");
        assert!(!changed_again);
        assert_eq!(second, patched);
    }

    #[test]
    fn patch_upgrades_untranslated_app_shell_entries_and_injects_frame_shell_and_js_only_messages() {
        let mut app_arc = AsarArchive::new_empty();
        app_arc
            .set_file(
                "package.json",
                br#"{"name":"claude","version":"7.37095.0"}"#.to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                ".vite/build/index.js",
                br#"const locales={en:"en-US","ja-JP":"ja-JP","id-ID":"id-ID"};"#.to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                "resources/i18n/en-US.json",
                br#"{"jewac1Lnjr":"Max","NPqkiAP6m1":"Remote Control","k1":"Settings"}"#.to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                "resources/i18n/zh-Hans.json",
                r#"{"jewac1Lnjr":"Max","NPqkiAP6m1":"Remote Control","k1":"设置"}"#
                    .as_bytes()
                    .to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                "resources/frame/shell/frame-shell.html",
                br#"<!doctype html><head><meta name="frame-shell-i18n" data-shipped="en-US,de-DE" data-catalogs="de-DE:abc123456789"></head>"#.to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                "resources/frame/shell/i18n/frame-shell/de-DE.json",
                br#"{"fsOnly":"Das braucht deinen Chat.","sharedKey":"Schlaf"}"#.to_vec(),
            )
            .unwrap();
        app_arc
            .set_file(
                "resources/frame/shell/frame-shell-chrome.js",
                br#"const x={defaultMessage:"This needs your chat.",id:"fsOnly"};"#.to_vec(),
            )
            .unwrap();

        let mut ion_arc = AsarArchive::new_empty();
        ion_arc
            .set_file(
                "assets/main.js",
                br#"const LOC=["en-US","de-DE","fr-FR","ko-KR","ja-JP","es-419","es-ES","it-IT","hi-IN","pt-BR","id-ID"];const msg={defaultMessage:"Approve with edits",id:"UJPHMm0vsr"};"#.to_vec(),
            )
            .unwrap();
        ion_arc
            .set_file(
                "i18n/en-US.json",
                br#"{"sharedKey":"Sleep","mKey":"Max"}"#.to_vec(),
            )
            .unwrap();

        let ion_en: HashMap<String, String> = [
            ("sharedKey".to_string(), "Sleep".to_string()),
            ("mKey".to_string(), "Max".to_string()),
        ]
        .into_iter()
        .collect();
        let dict = claude_zh_dict();

        let shell_en_to_zh = patch_app_asar_in_memory(
            &mut app_arc,
            "orig_app_sha",
            Some("7.37095.0"),
            "2.3.7",
            &ion_en,
            dict,
            crate::agy_proxy::DEFAULT_GATEWAY_PORT,
        )
        .unwrap();
        // Untranslated English in orig zh-Hans must NOT shadow dict
        assert!(!shell_en_to_zh.contains_key("Max"));
        assert!(!shell_en_to_zh.contains_key("Remote Control"));
        assert_eq!(shell_en_to_zh.get("Settings").map(String::as_str), Some("设置"));

        let app_zh: Map<String, Value> =
            serde_json::from_slice(app_arc.get_file("resources/i18n/zh-Hans.json").unwrap())
                .unwrap();
        assert_eq!(app_zh.get("NPqkiAP6m1").and_then(Value::as_str), Some("远程控制"));
        assert_eq!(app_zh.get("jewac1Lnjr").and_then(Value::as_str), Some("极致"));

        let fs_zh: Map<String, Value> = serde_json::from_slice(
            app_arc
                .get_file("resources/frame/shell/i18n/frame-shell/zh-Hans.json")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs_zh.get("fsOnly").and_then(Value::as_str),
            Some("此操作需要打开您的对话。")
        );
        assert_eq!(fs_zh.get("sharedKey").and_then(Value::as_str), Some("休眠"));
        let fs_html =
            std::str::from_utf8(app_arc.get_file("resources/frame/shell/frame-shell.html").unwrap())
                .unwrap();
        assert!(fs_html.contains("data-shipped=\"en-US,de-DE,zh-Hans\""));
        assert!(fs_html.contains(",zh-Hans:"));

        patch_ion_asar_in_memory(
            &mut ion_arc,
            "orig_ion_sha",
            Some("7.37095.0"),
            "2.3.7",
            &shell_en_to_zh,
            dict,
        )
        .unwrap();
        let ion_zh: Map<String, Value> =
            serde_json::from_slice(ion_arc.get_file("i18n/zh-Hans.json").unwrap()).unwrap();
        assert_eq!(ion_zh.get("sharedKey").and_then(Value::as_str), Some("休眠"));
        assert_eq!(ion_zh.get("mKey").and_then(Value::as_str), Some("极致"));
        assert_eq!(
            ion_zh.get("UJPHMm0vsr").and_then(Value::as_str),
            Some("修改后批准")
        );
    }

    #[test]
    fn windows_exe_edge_fingerprint_handles_small_and_medium_files() {
        let tmp = TempDir::new().unwrap();
        for len in [0usize, 1, 100, 4096, 4097, 10_000, 64 * 1024] {
            let path = tmp.path().join(format!("exe-{len}.bin"));
            let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            fs::write(&path, &data).unwrap();
            let fp = windows_exe_edge_fingerprint(&path, len as u64);
            assert!(
                fp.is_some(),
                "edge fingerprint must succeed for {len}-byte file"
            );
            // Changing any byte in a small/medium file must change the fingerprint.
            if len > 0 {
                let mut changed = data.clone();
                changed[len / 2] ^= 0xFF;
                let changed_path = tmp.path().join(format!("exe-{len}-changed.bin"));
                fs::write(&changed_path, &changed).unwrap();
                assert_ne!(
                    fp,
                    windows_exe_edge_fingerprint(&changed_path, len as u64),
                    "fingerprint must change when content changes (len={len})"
                );
            }
        }
    }
}
