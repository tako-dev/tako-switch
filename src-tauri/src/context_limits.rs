use crate::agy_proxy::{
    apply_user_max_context_window, model_context_window, parse_pricing_metadata, ClientModelOption,
};
use crate::config::{
    catalog_cred_tag_for_main_key, read_any_persisted_catalog_body, AppPaths, SwitchState,
    MAX_USER_MAX_CONTEXT_WINDOW, MIN_USER_MAX_CONTEXT_WINDOW,
};
use serde::Serialize;
use std::collections::BTreeMap;

type Overrides = BTreeMap<String, u64>;

fn family_name(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

pub(crate) fn series(id: &str) -> &'static str {
    let name = family_name(id);
    if name.starts_with("gpt-") || name.starts_with("codex") || name.starts_with("chatgpt-") {
        "codex"
    } else if ["claude", "opus", "sonnet", "haiku"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        "claude"
    } else {
        "other"
    }
}

fn is_verified_gemini_4(name: &str) -> bool {
    ["gemini-4-neon", "gemini-4-hydrogen"].iter().any(|prefix| {
        name == *prefix
            || name
                .strip_prefix(prefix)
                .is_some_and(|suffix| suffix.starts_with('-'))
    })
}

pub(crate) fn safety_cap(id: &str) -> u64 {
    let lower = id.trim().to_ascii_lowercase();
    let name = family_name(&lower);
    if is_verified_gemini_4(name) {
        650_000
    } else if name.starts_with("gemini-4") {
        400_000
    } else if ["gpt-5.4", "gpt-5.5", "gpt-5.6"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|suffix| !suffix.starts_with(|ch: char| ch.is_ascii_digit()))
    }) {
        272_000
    } else {
        MAX_USER_MAX_CONTEXT_WINDOW
    }
}

impl SwitchState {
    pub(crate) fn context_preference(&self, id: &str) -> Option<u64> {
        let key = id.trim().to_ascii_lowercase();
        self.model_overrides
            .get(&key)
            .or_else(|| self.series_overrides.get(series(&key)))
            .copied()
            .or(self.max_context_window)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContextModel {
    id: String,
    family: String,
    display_name: String,
    series: &'static str,
    default_window: u64,
    max_window: u64,
}

pub(crate) fn options(models: Vec<ClientModelOption>) -> Vec<ContextModel> {
    models
        .into_iter()
        .filter_map(|model| {
            if !matches!(
                model.primary_capability.as_deref(),
                None | Some("chat" | "router")
            ) {
                return None;
            }
            let id = model.id.trim().to_ascii_lowercase();
            let base = model
                .context_window
                .unwrap_or_else(|| model_context_window(&id));
            let physical = model.max_context_window;
            let max_window = apply_user_max_context_window(
                &id,
                base,
                physical,
                Some(MAX_USER_MAX_CONTEXT_WINDOW),
            );
            Some(ContextModel {
                series: series(&id),
                default_window: base.min(max_window),
                max_window,
                display_name: model.display_name,
                family: model.family,
                id,
            })
        })
        .collect()
}

pub(crate) fn apply_overrides(
    paths: &AppPaths,
    state: &mut SwitchState,
    series_patch: Option<Overrides>,
    model_patch: Option<Overrides>,
) -> Result<(), String> {
    let valid = MIN_USER_MAX_CONTEXT_WINDOW..=MAX_USER_MAX_CONTEXT_WINDOW;
    if let Some(values) = series_patch {
        if values.iter().any(|(key, tokens)| {
            !matches!(key.as_str(), "codex" | "claude" | "other") || !valid.contains(tokens)
        }) {
            return Err("系列无效或上下文长度超出 32K 至 1M 范围".into());
        }
        state.series_overrides = values;
    }
    if let Some(values) = model_patch {
        let catalog = read_any_persisted_catalog_body(
            paths,
            &state.normalized_base_url(),
            catalog_cred_tag_for_main_key(paths).as_deref(),
        )
        .map(|body| parse_pricing_metadata(&body));
        let mut normalized = Overrides::new();
        for (raw, tokens) in values {
            let id = raw.trim().to_ascii_lowercase();
            if id.is_empty()
                || id.len() > 256
                || id.chars().any(char::is_control)
                || !valid.contains(&tokens)
                || normalized.contains_key(&id)
            {
                return Err("模型无效或上下文长度超出 32K 至 1M 范围".into());
            }
            if state.model_overrides.get(&id) != Some(&tokens) {
                let info = catalog.as_ref().and_then(|cache| cache.prices.get(&id));
                let base = info
                    .and_then(|entry| entry.context_window)
                    .unwrap_or_else(|| model_context_window(&id));
                let physical = info.and_then(|entry| entry.max_context_window);
                if apply_user_max_context_window(&id, base, physical, Some(tokens)) < tokens {
                    return Err("超出该模型支持的上下文上限，请刷新后重试".into());
                }
            }
            normalized.insert(id, tokens);
        }
        state.model_overrides = normalized;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy_proxy::build_plaza_model_options;
    use crate::config::read_switch_state;
    use crate::{apply_settings_patch_for_paths, SettingsPatch};
    use serde_json::json;

    #[test]
    fn legacy_state_and_partial_patches_keep_unrelated_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut legacy = serde_json::to_value(SwitchState::default_for(&paths)).unwrap();
        assert!(legacy.get("seriesOverrides").is_none());
        assert!(legacy.get("modelOverrides").is_none());
        legacy["maxContextWindow"] = json!(600_000);
        let state: SwitchState = serde_json::from_value(legacy).unwrap();
        assert_eq!(state.context_preference("claude-opus"), Some(600_000));

        let patch = |input| {
            let patch: SettingsPatch = serde_json::from_value(input).unwrap();
            apply_settings_patch_for_paths(&paths, patch)
        };
        patch(json!({"maxContextWindow": 600000, "seriesOverrides": {"claude": 200000, "codex": 128000}})).unwrap();
        patch(json!({"modelOverrides": {" CLAUDE-OPUS ": 32000}})).unwrap();
        let saved = read_switch_state(&paths);
        assert_eq!(saved.context_preference("Claude-Opus"), Some(32_000));
        for id in ["anthropic/claude-sonnet", "opus-4", "Haiku", "sonnet-5"] {
            assert_eq!(saved.context_preference(id), Some(200_000));
        }
        for id in ["openai/gpt-5.5", "codex-mini", "GPT-6"] {
            assert_eq!(saved.context_preference(id), Some(128_000));
        }
        assert_eq!(saved.context_preference("deepseek"), Some(600_000));
        for invalid in [
            json!({"seriesOverrides": {"unknown": 200000}}),
            json!({"seriesOverrides": {"other": 31999}}),
            json!({"modelOverrides": {" ": 200000}}),
            json!({"modelOverrides": {"model": 1000001}}),
            json!({"modelOverrides": {"gpt-5.4": 272001}}),
            json!({"modelOverrides": {"model": 200000, "MODEL": 128000}}),
            json!({"seriesOverrides": {}, "modelOverrides": {"gemini-4-pro": 600000}}),
        ] {
            assert!(patch(invalid).is_err());
            assert_eq!(
                read_switch_state(&paths).series_overrides,
                saved.series_overrides
            );
            assert_eq!(
                read_switch_state(&paths).model_overrides,
                saved.model_overrides
            );
        }
        let cleared = patch(json!({"modelOverrides": {}})).unwrap();
        assert_eq!(cleared.context_preference("claude-opus"), Some(200_000));
        let global = patch(json!({"seriesOverrides": {}})).unwrap();
        assert_eq!(global.context_preference("claude-opus"), Some(600_000));
        let auto = patch(json!({"maxContextWindow": null})).unwrap();
        assert_eq!(auto.context_preference("claude-opus"), None);
    }

    #[test]
    fn limits_apply_to_auto_and_explicit_preferences_including_catalog_aliases() {
        for (model, cap) in [
            ("models/Gemini-4-pro", 400_000),
            ("models/Gemini-4-carbon", 400_000),
            ("gemini-4-neon", 650_000),
            ("models/gemini-4-neon-high", 650_000),
            ("gemini-4-hydrogen", 650_000),
            ("GPT-5.4", 272_000),
            ("openai/gpt-5.5-codex", 272_000),
            ("gpt-5.6-mini", 272_000),
            ("gpt-5.60", 1_000_000),
        ] {
            for pref in [None, Some(1_000_000)] {
                assert_eq!(
                    apply_user_max_context_window(model, 1_000_000, Some(1_048_576), pref),
                    cap
                );
                assert_eq!(
                    apply_user_max_context_window(model, 400_000, Some(128_000), pref),
                    128_000
                );
            }
            assert_eq!(
                apply_user_max_context_window(model, 200_000, None, Some(600_000)),
                200_000
            );
        }
        let catalog = build_plaza_model_options(
            &json!({"models": [
                {"id":"gpt-5.5", "capability":"chat", "context_window":400000, "max_context_window":1000000},
                {"id":"claude-opus", "capability":"chat", "context_window":200000},
                {"id":"image-only", "capability":"image"}
            ]}),
            &Default::default(),
        );
        let rows = options(catalog.models);
        assert_eq!(rows.len(), 2);
        let gpt = rows.iter().find(|item| item.id == "gpt-5.5").unwrap();
        assert_eq!(
            (gpt.series, gpt.max_window, gpt.default_window),
            ("codex", 272_000, 272_000)
        );
        assert_eq!(
            rows.iter()
                .find(|item| item.id == "claude-opus")
                .unwrap()
                .max_window,
            200_000
        );
    }
}
