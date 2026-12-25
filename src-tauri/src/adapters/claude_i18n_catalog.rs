use crate::adapters::antigravity_i18n::{sha256_hex, AsarArchive, AsarHeaderIndex};
use crate::adapters::claude_i18n::validate_icu_compatibility;
use crate::adapters::claude_i18n_js_extract::{
    extract_anchored_js_messages_into, extract_js_format_messages, AnchoredExtractOut,
    AnchoredTargetKeys,
};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

const REFERENCE_ION_LOCALES: &[&str] = &[
    "de-DE", "fr-FR", "ja-JP", "ko-KR", "es-419", "es-ES", "it-IT", "hi-IN", "pt-BR", "id-ID",
];

/// Server-delivered or legacy catalog keys present in non-English reference catalogs
/// (`i18n/de-DE.json` or `i18n/frame-shell/de-DE.json`) whose English source strings
/// are not inlined inside `ion-dist.asar` JS bundles in Claude Desktop `20.3155.1+`.
const KNOWN_ION_FALLBACK_EN: &[(&str, &str)] = &[
    ("0km0HZ4VXC", "Same doc as v{n}"),
    (
        "HXx+J2ojkF",
        "Allow the use of your chats and coding sessions to train and improve Anthropic AI models. Change anytime in privacy settings. <learnMoreLink>Learn more</learnMoreLink>",
    ),
    ("HoO32qFLKt", "Help improve our AI models:"),
    ("LUiQFbbGbW", "by {name}"),
    ("xeGrhBpkiy", "Older versions are no longer available"),
];

pub(crate) struct IonResolvedCatalog {
    pub has_en_us_catalog: bool,
    pub main_en_raw: Option<Map<String, Value>>,
    pub main_ref_keys: Vec<String>,
    pub en_map: HashMap<String, String>,
    pub js_only_messages: HashMap<String, String>,
}

pub(crate) struct FrameShellPatchSpec<'a> {
    pub html_path: &'a str,
    pub catalog_dir: &'a str,
    pub js_prefix: Option<&'a str>,
    pub require_html: bool,
}

pub(crate) fn has_supported_ion_i18n_catalog(ion_index: &AsarHeaderIndex) -> bool {
    if ion_index.has_packed_file("i18n/en-US.json") {
        return true;
    }
    REFERENCE_ION_LOCALES
        .iter()
        .any(|loc| ion_index.has_packed_file(&format!("i18n/{loc}.json")))
}

pub(crate) fn translate_en_to_zh<'a>(
    en: &'a str,
    shell_en_to_zh: &'a HashMap<String, String>,
    dict: &'a HashMap<String, String>,
) -> &'a str {
    if let Some(cand) = shell_en_to_zh.get(en) {
        if validate_icu_compatibility(en, cand) {
            return cand.as_str();
        }
    }
    if let Some(cand) = dict.get(en) {
        if validate_icu_compatibility(en, cand) {
            return cand.as_str();
        }
    }
    en
}

fn find_reference_ion_catalog_path(archive: &AsarArchive) -> Option<String> {
    for loc in REFERENCE_ION_LOCALES {
        let cand = format!("i18n/{loc}.json");
        if archive.get_file(&cand).is_some() {
            return Some(cand);
        }
    }
    archive.file_paths().into_iter().find(|p| {
        p.starts_with("i18n/")
            && p.ends_with(".json")
            && !p.ends_with("/zh-Hans.json")
            && p.matches('/').count() == 1
    })
}

pub(crate) fn prepare_ion_catalog(ion_archive: &AsarArchive) -> Result<IonResolvedCatalog, String> {
    let mut en_map: HashMap<String, String> = HashMap::new();
    let mut main_ref_keys: Vec<String> = Vec::new();
    let mut main_en_raw: Option<Map<String, Value>> = None;
    let has_en_us_catalog;

    if let Some(en_bytes) = ion_archive.get_file("i18n/en-US.json") {
        let parsed: Map<String, Value> = serde_json::from_slice(en_bytes)
            .map_err(|e| format!("解析 ion-dist.asar i18n/en-US.json 失败: {e}"))?;
        has_en_us_catalog = true;
        main_ref_keys.reserve(parsed.len());
        for (k, v) in &parsed {
            main_ref_keys.push(k.clone());
            if let Some(s) = v.as_str() {
                en_map.insert(k.clone(), s.to_string());
            }
        }
        main_en_raw = Some(parsed);
    } else {
        has_en_us_catalog = false;
        let ref_path = find_reference_ion_catalog_path(ion_archive)
            .ok_or_else(|| "ion-dist.asar 缺少受支持的 i18n 语言目录".to_string())?;
        let ref_bytes = ion_archive
            .get_file(&ref_path)
            .ok_or_else(|| format!("读取 ion-dist.asar {ref_path} 失败"))?;
        let ref_map: Map<String, Value> = serde_json::from_slice(ref_bytes)
            .map_err(|e| format!("解析 ion-dist.asar {ref_path} 失败: {e}"))?;
        main_ref_keys = ref_map.keys().cloned().collect();
    }

    let mut missing_keys: HashSet<String> = main_ref_keys
        .iter()
        .filter(|k| !en_map.contains_key(*k))
        .cloned()
        .collect();

    if let Some(fs_ref_path) = ion_archive.file_paths().into_iter().find(|p| {
        p.starts_with("i18n/frame-shell/") && p.ends_with(".json") && !p.ends_with("/zh-Hans.json")
    }) {
        if let Some(fs_bytes) = ion_archive.get_file(&fs_ref_path) {
            if let Ok(fs_map) = serde_json::from_slice::<Map<String, Value>>(fs_bytes) {
                for k in fs_map.keys() {
                    if !en_map.contains_key(k) {
                        missing_keys.insert(k.clone());
                    }
                }
            }
        }
    }

    let targets_opt = AnchoredTargetKeys::from_set(missing_keys);
    let mut anchored = AnchoredExtractOut::default();
    let mut js_only_messages: HashMap<String, String> = HashMap::new();

    for rel in ion_archive.file_paths() {
        let is_asset_js = rel.starts_with("assets/") && rel.ends_with(".js");
        let is_scan_target = rel.ends_with(".js") || rel.ends_with(".html");
        if !is_asset_js && (targets_opt.is_none() || !is_scan_target) {
            continue;
        }
        let Some(raw_bytes) = ion_archive.get_file(&rel) else {
            continue;
        };
        let Ok(raw_str) = std::str::from_utf8(raw_bytes) else {
            continue;
        };
        if is_asset_js {
            extract_js_format_messages(raw_str, &mut js_only_messages);
        }
        if let Some(ref targets) = targets_opt {
            if is_scan_target {
                extract_anchored_js_messages_into(raw_str, targets, &mut anchored);
            }
        }
    }

    for (k, v) in anchored.prio1_obj {
        en_map.entry(k).or_insert(v);
    }
    for (k, v) in anchored.prio2_pos {
        en_map.entry(k).or_insert(v);
    }
    for (k, v) in anchored.prio3_var {
        en_map.entry(k).or_insert(v);
    }
    for (k, v) in &js_only_messages {
        en_map.entry(k.clone()).or_insert_with(|| v.clone());
    }
    if let Some(ref targets) = targets_opt {
        for &(k, en_str) in KNOWN_ION_FALLBACK_EN {
            if targets.keys.contains(k) {
                en_map
                    .entry(k.to_string())
                    .or_insert_with(|| en_str.to_string());
            }
        }
    }

    Ok(IonResolvedCatalog {
        has_en_us_catalog,
        main_en_raw,
        main_ref_keys,
        en_map,
        js_only_messages,
    })
}

pub(crate) fn patch_frame_shell_html_meta(html: &str, hash_hex: &str) -> (String, bool) {
    let Some(meta_pos) = html.find("name=\"frame-shell-i18n\"") else {
        return (html.to_string(), false);
    };
    let Some(tag_start) = html[..meta_pos].rfind('<') else {
        return (html.to_string(), false);
    };
    let Some(tag_end_rel) = html[meta_pos..].find('>') else {
        return (html.to_string(), false);
    };
    let tag_end = meta_pos + tag_end_rel + 1;
    let orig_tag = &html[tag_start..tag_end];
    let mut tag = orig_tag.to_string();

    if let Some(shipped_pos) = tag.find("data-shipped=\"") {
        let val_start = shipped_pos + "data-shipped=\"".len();
        if let Some(val_end_rel) = tag[val_start..].find('"') {
            let val_end = val_start + val_end_rel;
            let shipped_val = &tag[val_start..val_end];
            if !shipped_val.split(',').any(|loc| loc == "zh-Hans") {
                let sep = if shipped_val.is_empty() { "" } else { "," };
                tag.insert_str(val_end, &format!("{sep}zh-Hans"));
            }
        }
    }

    if let Some(cat_pos) = tag.find("data-catalogs=\"") {
        let val_start = cat_pos + "data-catalogs=\"".len();
        if let Some(val_end_rel) = tag[val_start..].find('"') {
            let val_end = val_start + val_end_rel;
            let cat_val = &tag[val_start..val_end];
            let existing_hash_len = cat_val
                .split(',')
                .filter(|e| !e.is_empty() && !e.starts_with("zh-Hans:"))
                .find_map(|e| e.split_once(':').map(|(_, h)| h.len()))
                .filter(|&len| (8..=64).contains(&len))
                .unwrap_or(12);
            let effective_hash = if hash_hex.len() >= existing_hash_len {
                &hash_hex[..existing_hash_len]
            } else {
                hash_hex
            };
            let mut entries: Vec<String> = cat_val
                .split(',')
                .filter(|e| !e.is_empty() && !e.starts_with("zh-Hans:"))
                .map(str::to_string)
                .collect();
            entries.push(format!("zh-Hans:{effective_hash}"));
            let next_cat = entries.join(",");
            if next_cat != cat_val {
                tag.replace_range(val_start..val_end, &next_cat);
            }
        }
    }

    if tag == orig_tag {
        return (html.to_string(), false);
    }

    let mut out = String::with_capacity(html.len() + 32);
    out.push_str(&html[..tag_start]);
    out.push_str(&tag);
    out.push_str(&html[tag_end..]);
    (out, true)
}

pub(crate) fn patch_ion_index_html_catalogs_meta(
    html: &str,
    base_sha256_hex: &str,
    dyn_sha256_hex: &str,
) -> (String, bool) {
    let Some(meta_pos) = html.find("name=\"i18n-catalogs\"") else {
        return (html.to_string(), false);
    };
    let Some(tag_start) = html[..meta_pos].rfind('<') else {
        return (html.to_string(), false);
    };
    let Some(tag_end_rel) = html[meta_pos..].find('>') else {
        return (html.to_string(), false);
    };
    let tag_end = meta_pos + tag_end_rel + 1;
    let orig_tag = &html[tag_start..tag_end];
    let mut tag = orig_tag.to_string();

    if let Some(cat_pos) = tag.find("data-i18n-catalogs=\"") {
        let val_start = cat_pos + "data-i18n-catalogs=\"".len();
        if let Some(val_end_rel) = tag[val_start..].find('"') {
            let val_end = val_start + val_end_rel;
            let cat_val = &tag[val_start..val_end];
            let (base_len, dyn_len) = cat_val
                .split(',')
                .filter(|e| !e.is_empty() && !e.starts_with("zh-Hans:"))
                .find_map(|e| {
                    let (_, rest) = e.split_once(':')?;
                    let (b, d) = rest.split_once('.')?;
                    Some((b.len(), d.len()))
                })
                .filter(|&(bl, dl)| (8..=64).contains(&bl) && (8..=64).contains(&dl))
                .unwrap_or((12, 12));
            let b_hash = &base_sha256_hex[..base_len.min(base_sha256_hex.len())];
            let d_hash = &dyn_sha256_hex[..dyn_len.min(dyn_sha256_hex.len())];
            let mut entries: Vec<String> = cat_val
                .split(',')
                .filter(|e| !e.is_empty() && !e.starts_with("zh-Hans:"))
                .map(str::to_string)
                .collect();
            entries.push(format!("zh-Hans:{b_hash}.{d_hash}"));
            let next_cat = entries.join(",");
            if next_cat != cat_val {
                tag.replace_range(val_start..val_end, &next_cat);
            }
        }
    }

    if tag == orig_tag {
        return (html.to_string(), false);
    }

    let mut out = String::with_capacity(html.len() + 40);
    out.push_str(&html[..tag_start]);
    out.push_str(&tag);
    out.push_str(&html[tag_end..]);
    (out, true)
}

pub(crate) fn patch_archive_frame_shell_i18n(
    archive: &mut AsarArchive,
    spec: &FrameShellPatchSpec<'_>,
    primary_en_map: &HashMap<String, String>,
    secondary_en_map: Option<&HashMap<String, String>>,
    shell_en_to_zh: &HashMap<String, String>,
    dict: &HashMap<String, String>,
) -> Result<bool, String> {
    let html_opt = archive
        .get_file(spec.html_path)
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(str::to_string);
    if spec.require_html && html_opt.is_none() {
        return Ok(false);
    }

    let catalog_prefix = format!("{}/", spec.catalog_dir.trim_end_matches('/'));
    let ref_catalog_path = archive.file_paths().into_iter().find(|p| {
        p.starts_with(&catalog_prefix) && p.ends_with(".json") && !p.ends_with("/zh-Hans.json")
    });
    let Some(ref_catalog_path) = ref_catalog_path else {
        return Ok(false);
    };
    let Some(ref_bytes) = archive.get_file(&ref_catalog_path) else {
        return Ok(false);
    };
    let Ok(ref_map) = serde_json::from_slice::<Map<String, Value>>(ref_bytes) else {
        return Ok(false);
    };

    let mut frame_js_msgs: HashMap<String, String> = HashMap::new();
    let mut anchored = AnchoredExtractOut::default();
    if let Some(js_prefix) = spec.js_prefix {
        let missing: HashSet<String> = ref_map
            .keys()
            .filter(|k| {
                !primary_en_map.contains_key(*k)
                    && !secondary_en_map.is_some_and(|m| m.contains_key(*k))
            })
            .cloned()
            .collect();
        let targets_opt = AnchoredTargetKeys::from_set(missing);
        let js_paths: Vec<String> = archive
            .file_paths()
            .into_iter()
            .filter(|p| p.starts_with(js_prefix) && p.ends_with(".js"))
            .collect();
        for rel in js_paths {
            if let Some(raw) = archive.get_file(&rel) {
                if let Ok(txt) = std::str::from_utf8(raw) {
                    extract_js_format_messages(txt, &mut frame_js_msgs);
                    if let Some(ref targets) = targets_opt {
                        extract_anchored_js_messages_into(txt, targets, &mut anchored);
                    }
                }
            }
        }
    }
    // Object descriptors outrank compiled positional calls, which outrank hoisted
    // variable pairs. `extract_js_format_messages` already filled high-confidence
    // `{defaultMessage,id}` hits; do not let a lower tier overwrite a higher one.
    for (k, v) in anchored.prio1_obj {
        frame_js_msgs.insert(k, v);
    }
    for (k, v) in anchored.prio2_pos {
        frame_js_msgs.entry(k).or_insert(v);
    }
    for (k, v) in anchored.prio3_var {
        frame_js_msgs.entry(k).or_insert(v);
    }

    let mut zh_map = Map::with_capacity(ref_map.len());
    for key in ref_map.keys() {
        let en_opt = primary_en_map
            .get(key)
            .or_else(|| frame_js_msgs.get(key))
            .or_else(|| secondary_en_map.and_then(|m| m.get(key)));
        if let Some(en_str) = en_opt {
            let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
            zh_map.insert(key.clone(), Value::String(zh.to_string()));
        }
    }
    for (key, en_str) in &frame_js_msgs {
        if !zh_map.contains_key(key) {
            let zh = translate_en_to_zh(en_str, shell_en_to_zh, dict);
            if zh != en_str.as_str() {
                zh_map.insert(key.clone(), Value::String(zh.to_string()));
            }
        }
    }

    if zh_map.is_empty() {
        return Ok(false);
    }

    let zh_bytes = serde_json::to_vec(&Value::Object(zh_map))
        .map_err(|e| format!("序列化 frame-shell zh-Hans.json 失败: {e}"))?;
    let full_sha = sha256_hex(&zh_bytes);
    let out_catalog_path = format!("{catalog_prefix}zh-Hans.json");
    archive.set_file(&out_catalog_path, zh_bytes)?;

    if let Some(html_str) = html_opt {
        let (patched_html, changed) = patch_frame_shell_html_meta(&html_str, &full_sha);
        if changed {
            archive.set_file(spec.html_path, patched_html.into_bytes())?;
        }
    }
    Ok(true)
}
