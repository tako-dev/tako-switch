use super::catalog_options::{
    encode_claude_models_response_wire_ids, is_antigravity_default_compatible_id,
};
use super::daemon::AGY_MAX_CUSTOM_PLACEHOLDERS;
use super::{DEFAULT_CODEX_BASE_INSTRUCTIONS, TAKO_MODEL_PREFIX};
use crate::adapters::workbuddy::WorkBuddyModelEntrySpec;
use crate::config::AppPaths;
use crate::gateway::{resolve_explicit_plan_gateway_target, ResolvedGatewayTarget};
use crate::plan_types::{
    decode_byok_wire_model_id, encode_byok_wire_model_id, ComputePlan, PlanRegistry,
    BYOK_WIRE_MODEL_PREFIX,
};
use crate::plans::{active_appended_byok_plans, load_plan_registry};
use bytes::Bytes;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

pub fn byok_display_label(plan_name: &str, model_id: &str) -> String {
    format!("[自带 · {}] {}", plan_name.trim(), model_id.trim())
}

pub fn build_byok_codex_row(
    slug: String,
    display_name: String,
    plan_name: &str,
    priority: usize,
) -> Value {
    let levels = vec![
        json!({"effort": "low", "description": "快速响应"}),
        json!({"effort": "medium", "description": "均衡推理"}),
        json!({"effort": "high", "description": "深度思考"}),
    ];
    let mut obj = Map::new();
    obj.insert("slug".to_string(), Value::String(slug));
    obj.insert("display_name".to_string(), Value::String(display_name));
    obj.insert(
        "description".to_string(),
        Value::String(format!("自带密钥 ({}) · 按需选用", plan_name.trim())),
    );
    obj.insert(
        "default_reasoning_level".to_string(),
        Value::String("medium".to_string()),
    );
    obj.insert("supported_reasoning_levels".to_string(), Value::Array(levels));
    obj.insert(
        "shell_type".to_string(),
        Value::String("unified_exec".to_string()),
    );
    obj.insert("visibility".to_string(), Value::String("list".to_string()));
    obj.insert("supported_in_api".to_string(), Value::Bool(true));
    obj.insert("priority".to_string(), json!(priority));
    obj.insert("prefer_websockets".to_string(), Value::Bool(false));
    obj.insert(
        "base_instructions".to_string(),
        Value::String(DEFAULT_CODEX_BASE_INSTRUCTIONS.to_string()),
    );
    obj.insert("input_modalities".to_string(), json!(["text", "image"]));
    obj.insert(
        "truncation_policy".to_string(),
        json!({"mode": "tokens", "limit": 10000}),
    );
    obj.insert(
        "apply_patch_tool_type".to_string(),
        Value::String("freeform".to_string()),
    );
    obj.insert(
        "web_search_tool_type".to_string(),
        Value::String("text_and_image".to_string()),
    );
    obj.insert("context_window".to_string(), json!(128_000));
    obj.insert("effective_context_window_percent".to_string(), json!(95));
    obj.insert("support_verbosity".to_string(), Value::Bool(true));
    obj.insert("default_verbosity".to_string(), Value::String("low".to_string()));
    obj.insert(
        "default_reasoning_summary".to_string(),
        Value::String("none".to_string()),
    );
    obj.insert("supports_parallel_tool_calls".to_string(), Value::Bool(true));
    obj.insert("experimental_supported_tools".to_string(), json!([]));
    Value::Object(obj)
}

pub fn append_byok_models_to_codex_catalog(
    paths: &AppPaths,
    catalog: &mut Value,
    fusion_prefix: bool,
) {
    let reg = load_plan_registry(paths);
    let byok_plans = active_appended_byok_plans(&reg);
    if byok_plans.is_empty() {
        return;
    }
    let Some(rows) = catalog.get_mut("models").and_then(Value::as_array_mut) else {
        return;
    };
    let mut seen: HashSet<String> = rows
        .iter()
        .filter_map(|r| r.get("slug").and_then(Value::as_str))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let mut next_prio = rows.len() + 100;
    for plan in byok_plans {
        for model_id in plan.advertised_models() {
            let wire = encode_byok_wire_model_id(&plan.id, &model_id);
            let slug = if fusion_prefix {
                format!("{TAKO_MODEL_PREFIX}{wire}")
            } else {
                wire
            };
            if !seen.insert(slug.to_ascii_lowercase()) {
                continue;
            }
            let display = byok_display_label(&plan.name, &model_id);
            rows.push(build_byok_codex_row(slug, display, &plan.name, next_prio));
            next_prio += 1;
        }
    }
}

pub fn append_byok_models_to_claude_catalog(paths: &AppPaths, catalog: &mut Value) {
    let reg = load_plan_registry(paths);
    let byok_plans = active_appended_byok_plans(&reg);
    if byok_plans.is_empty() {
        return;
    }
    let Some(arr) = catalog.get_mut("data").and_then(Value::as_array_mut) else {
        return;
    };
    let mut seen: HashSet<String> = arr
        .iter()
        .filter_map(|r| r.get("id").and_then(Value::as_str))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    for plan in byok_plans {
        for model_id in plan.advertised_models() {
            let wire = encode_byok_wire_model_id(&plan.id, &model_id);
            if !seen.insert(wire.to_ascii_lowercase()) {
                continue;
            }
            arr.push(json!({
                "id": wire,
                "type": "model",
                "display_name": byok_display_label(&plan.name, &model_id),
                "created_at": "2026-01-01T00:00:00Z",
                "max_input_tokens": 200_000,
                "max_tokens": 32_768,
            }));
        }
    }
}

pub fn build_claude_wire_catalog_for_dedicated_plan(
    plan: &ComputePlan,
    models: Vec<(String, String)>,
) -> Value {
    let mut arr: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut has_haiku_slot = false;

    for (id, display) in models {
        let clean = id.trim();
        if clean.is_empty() || !seen.insert(clean.to_ascii_lowercase()) {
            continue;
        }
        if clean.to_ascii_lowercase().starts_with("claude-haiku-") {
            has_haiku_slot = true;
        }
        arr.push(json!({
            "id": clean,
            "type": "model",
            "display_name": display,
            "created_at": "2026-01-01T00:00:00Z",
            "max_input_tokens": 200_000,
            "max_tokens": 32_768,
        }));
    }

    // Guarantee a native `claude-haiku-*` family tier entry for Claude Desktop subagents;
    // `plan.effective_model_mappings()` automatically maps `claude-haiku*` -> `haiku_model` / default.
    if !has_haiku_slot {
        if let Some(haiku_target) = plan
            .haiku_model
            .as_deref()
            .or_else(|| plan.effective_default_model())
        {
            arr.push(json!({
                "id": "claude-haiku-4-5",
                "type": "model",
                "display_name": format!("{haiku_target} (轻量快速档)"),
                "created_at": "2026-01-01T00:00:00Z",
                "max_input_tokens": 200_000,
                "max_tokens": 32_768,
            }));
        }
    }

    encode_claude_models_response_wire_ids(json!({
        "data": arr,
        "has_more": false,
    }))
}

pub fn append_byok_models_to_antigravity_catalog(paths: &AppPaths, body: &mut Value) {
    let reg = load_plan_registry(paths);
    let byok_plans = active_appended_byok_plans(&reg);
    if byok_plans.is_empty() {
        return;
    }
    let Some(models_arr) = body.get_mut("models").and_then(Value::as_array_mut) else {
        return;
    };

    let mut byok_entries: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = models_arr
        .iter()
        .filter_map(|m| m.get("name").and_then(Value::as_str))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();

    for plan in byok_plans {
        for model_id in plan.advertised_models() {
            let wire = encode_byok_wire_model_id(&plan.id, &model_id);
            let full_name = format!("models/{wire}");
            if !seen.insert(full_name.to_ascii_lowercase()) {
                continue;
            }
            byok_entries.push(json!({
                "name": full_name,
                "displayName": byok_display_label(&plan.name, &model_id),
                "description": format!("自带密钥 · {}", plan.name),
                "inputTokenLimit": 128_000,
                "outputTokenLimit": 32_768,
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
            }));
        }
    }
    if byok_entries.is_empty() {
        return;
    }

    let custom_count = models_arr
        .iter()
        .filter(|m| {
            let raw = m.get("name").and_then(Value::as_str).unwrap_or("");
            let bare = raw.strip_prefix("models/").unwrap_or(raw).to_ascii_lowercase();
            !is_antigravity_default_compatible_id(&bare)
        })
        .count();

    let max_byok = byok_entries.len().min(6);
    let free_slots = AGY_MAX_CUSTOM_PLACEHOLDERS.saturating_sub(custom_count);
    if free_slots < max_byok {
        let need_evict = max_byok - free_slots;
        let mut evicted = 0;
        for idx in (0..models_arr.len()).rev() {
            if evicted >= need_evict {
                break;
            }
            let raw = models_arr[idx]
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let bare = raw.strip_prefix("models/").unwrap_or(raw).to_ascii_lowercase();
            if !is_antigravity_default_compatible_id(&bare)
                && !bare.starts_with(BYOK_WIRE_MODEL_PREFIX)
            {
                models_arr.remove(idx);
                evicted += 1;
            }
        }
    }
    let final_free = AGY_MAX_CUSTOM_PLACEHOLDERS.saturating_sub(
        models_arr
            .iter()
            .filter(|m| {
                let raw = m.get("name").and_then(Value::as_str).unwrap_or("");
                let bare = raw.strip_prefix("models/").unwrap_or(raw).to_ascii_lowercase();
                !is_antigravity_default_compatible_id(&bare)
            })
            .count(),
    );
    models_arr.extend(byok_entries.into_iter().take(final_free));
}

pub fn try_build_byok_antigravity_model_info(
    paths: &AppPaths,
    requested_model: &str,
) -> Option<Value> {
    let (plan_id, real_model) = decode_byok_wire_model_id(requested_model)?;
    let reg = load_plan_registry(paths);
    let plan = reg.plans.iter().find(|p| p.id == plan_id && p.enabled)?;
    Some(json!({
        "name": format!("models/{}", requested_model.trim().trim_start_matches("models/")),
        "displayName": byok_display_label(&plan.name, &real_model),
        "description": format!("自带密钥 · {}", plan.name),
        "inputTokenLimit": 128_000,
        "outputTokenLimit": 32_768,
        "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
    }))
}

pub fn append_byok_models_to_workbuddy_specs(
    paths: &AppPaths,
    specs: &mut Vec<WorkBuddyModelEntrySpec>,
) {
    let reg = load_plan_registry(paths);
    let byok_plans = active_appended_byok_plans(&reg);
    if byok_plans.is_empty() {
        return;
    }
    let mut seen: HashSet<String> = specs.iter().map(|s| s.id.to_ascii_lowercase()).collect();
    for plan in byok_plans {
        for model_id in plan.advertised_models() {
            let wire = encode_byok_wire_model_id(&plan.id, &model_id);
            if !seen.insert(wire.to_ascii_lowercase()) {
                continue;
            }
            specs.push(WorkBuddyModelEntrySpec {
                id: wire,
                display_name: byok_display_label(&plan.name, &model_id),
                context_window: Some(128_000),
                supports_images: false,
                supports_reasoning: true,
                effort_levels: Vec::new(),
                default_reasoning_level: None,
            });
        }
    }
}

pub(super) fn try_rewrite_byok_request_body(
    reg: &PlanRegistry,
    path_and_query: &str,
    has_anthropic_header: bool,
    body: &[u8],
) -> Option<(ResolvedGatewayTarget, Bytes)> {
    let mut val: Value = serde_json::from_slice(body).ok()?;
    let obj = val.as_object_mut()?;
    let raw_model = obj.get("model")?.as_str()?;
    let (plan_id, real_model) = decode_byok_wire_model_id(raw_model)?;
    let target =
        resolve_explicit_plan_gateway_target(reg, &plan_id, path_and_query, has_anthropic_header)
            .ok()?;
    obj.insert("model".to_string(), Value::String(real_model));
    let rewritten = serde_json::to_vec(&val).ok()?;
    Some((target, Bytes::from(rewritten)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::catalog_options::{
        decode_claude_wire_model_id, encode_claude_wire_model_id, normalize_claude_request_body,
    };
    use crate::gateway::{prepare_upstream_request, resolve_gateway_target};
    use crate::plan_types::{PlanKind, ProtocolDialect};
    use crate::plans::{bind_client_plan, upsert_plan, UpsertPlanInput};

    #[test]
    fn byok_wire_slug_roundtrips_across_claude_codex_workbuddy_and_antigravity() {
        let wire = encode_byok_wire_model_id("plan_glm01", "anthropic/claude-3.7-sonnet");
        assert!(!wire.contains('/'));
        assert_eq!(
            decode_byok_wire_model_id(&wire),
            Some(("plan_glm01".into(), "anthropic/claude-3.7-sonnet".into()))
        );
        assert_eq!(
            decode_byok_wire_model_id(&format!("models/{wire}")),
            Some(("plan_glm01".into(), "anthropic/claude-3.7-sonnet".into()))
        );
        assert_eq!(
            decode_byok_wire_model_id(&format!("tako-{wire}")),
            Some(("plan_glm01".into(), "anthropic/claude-3.7-sonnet".into()))
        );
        assert_eq!(
            decode_byok_wire_model_id(&format!("custom-local:{wire}")),
            Some(("plan_glm01".into(), "anthropic/claude-3.7-sonnet".into()))
        );

        let claude_wire = encode_claude_wire_model_id(&wire);
        assert!(claude_wire.starts_with("claude-tako-"));
        assert_eq!(decode_claude_wire_model_id(&claude_wire).as_deref(), Some(wire.as_str()));
    }

    #[test]
    fn dual_channel_and_three_tier_slots_route_natively_and_append_menus() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let glm_plan = upsert_plan(
            &paths,
            UpsertPlanInput {
                id: Some("plan_glm".into()),
                name: "智谱 GLM Coding Plan".into(),
                kind: PlanKind::ThirdPartyTokenPlan,
                protocol: ProtocolDialect::OpenAiChat,
                base_url: "https://open.bigmodel.cn/api/paas/v4".into(),
                raw_api_key: Some("49d1secretkey1234e8a1".into()),
                append_to_menus: Some(true),
                models: vec!["glm-5".into(), "glm-4.5-air".into()],
                opus_model: Some("glm-5".into()),
                sonnet_model: Some("glm-5".into()),
                haiku_model: Some("glm-4.5-air".into()),
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();

        // Auto-inferred official Anthropic dual channel!
        assert_eq!(
            glm_plan.anthropic_base_url.as_deref(),
            Some("https://open.bigmodel.cn/api/anthropic")
        );

        // Bind ONLY Claude Code CLI to GLM, while Claude Desktop & Codex stay on Tako!
        let reg = bind_client_plan(&paths, "claude-code", true, Some("plan_glm")).unwrap();

        // 1. Claude Code CLI hits native Anthropic endpoint with zero dialect conversion and maps Haiku subagents -> glm-4.5-air!
        let cc_target = resolve_gateway_target(&reg, "/claude-code/v1/messages", true).unwrap();
        assert_eq!(cc_target.plan.id, "plan_glm");
        assert!(!cc_target.needs_dialect_conversion);
        assert_eq!(
            cc_target.upstream_url,
            "https://open.bigmodel.cn/api/anthropic/v1/messages"
        );
        let prepared = prepare_upstream_request(
            &reg,
            "/claude-code/v1/messages",
            true,
            Some(br#"{"model":"claude-haiku-4-5-20251001","messages":[]}"#),
            Some("49d1secretkey1234e8a1"),
        )
        .unwrap();
        assert_eq!(prepared.effective_model.as_deref(), Some("glm-4.5-air"));
        assert_eq!(prepared.headers.get("x-api-key").unwrap(), "49d1secretkey1234e8a1");

        // 2. Meanwhile Claude Desktop stays on Tako default, yet gets `[自带 · 智谱 GLM Coding Plan] glm-5` appended!
        let mut claude_cat = json!({
            "data": [{"id": "claude-sonnet-4-5", "type": "model", "display_name": "Claude Sonnet 4.5"}]
        });
        append_byok_models_to_claude_catalog(&paths, &mut claude_cat);
        let encoded_cat = encode_claude_models_response_wire_ids(claude_cat);
        let rows = encoded_cat["data"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        let glm_wire_id = rows[1]["id"].as_str().unwrap();
        assert!(glm_wire_id.starts_with("claude-tako-"));

        // Selecting that appended BYOK model inside Claude Desktop routes ONLY that request to Zhipu's native Anthropic endpoint!
        let claude_req = json!({ "model": glm_wire_id, "messages": [] }).to_string();
        let norm = normalize_claude_request_body(claude_req.as_bytes());
        let (byok_target, rewritten) =
            try_rewrite_byok_request_body(&reg, "/claude/v1/messages", true, &norm).unwrap();
        assert_eq!(byok_target.plan.id, "plan_glm");
        assert!(!byok_target.needs_dialect_conversion);
        assert_eq!(
            byok_target.upstream_url,
            "https://open.bigmodel.cn/api/anthropic/v1/messages"
        );
        let parsed_out: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(parsed_out["model"], "glm-5");
    }
}

