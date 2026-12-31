use serde_json::Value;
use std::collections::BTreeMap;

/// Maps an inbound model identifier purely from `ComputePlan` configuration.
///
/// Resolution priority (zero hardcoded model names):
/// 1. Exact match in `mappings`.
/// 2. Longest prefix wildcard match (`pattern` ending with `*`); if replacement also ends
///    with `*`, the matched suffix is substituted into the replacement.
/// 3. Non-empty `default_fallback`.
/// 4. Unchanged `raw_model`.
pub fn map_model_id(
    raw_model: &str,
    mappings: &BTreeMap<String, String>,
    default_fallback: Option<&str>,
) -> String {
    if let Some(exact) = mappings.get(raw_model) {
        let trimmed = exact.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let mut best_match: Option<(usize, &str, &str)> = None;
    for (pattern, replacement) in mappings {
        let Some(prefix) = pattern.strip_suffix('*') else {
            continue;
        };
        if !raw_model.starts_with(prefix) {
            continue;
        }
        let rep = replacement.trim();
        if rep.is_empty() {
            continue;
        }
        let replace_better = match best_match {
            None => true,
            Some((best_len, _, _)) => prefix.len() > best_len,
        };
        if replace_better {
            best_match = Some((prefix.len(), prefix, rep));
        }
    }

    if let Some((prefix_len, _, rep)) = best_match {
        if let Some(rep_prefix) = rep.strip_suffix('*') {
            let suffix = &raw_model[prefix_len..];
            return format!("{rep_prefix}{suffix}");
        }
        return rep.to_string();
    }

    if let Some(fb) = default_fallback.map(str::trim).filter(|s| !s.is_empty()) {
        return fb.to_string();
    }

    raw_model.to_string()
}

/// Applies config-driven model mapping to a JSON request body's top-level `"model"` field.
/// Returns `(Some(rewritten_bytes), Some(effective_model))` only when the model actually changed,
/// or `(None, Some(original_model))` for zero-re-serialization passthrough when unchanged.
pub fn apply_model_mapping_to_json(
    body: &[u8],
    mappings: &BTreeMap<String, String>,
    default_fallback: Option<&str>,
) -> (Option<Vec<u8>>, Option<String>) {
    let Ok(mut val) = serde_json::from_slice::<Value>(body) else {
        return (None, None);
    };
    let Some(obj) = val.as_object_mut() else {
        return (None, None);
    };
    let Some(orig_model) = obj.get("model").and_then(Value::as_str).map(str::to_string) else {
        return (None, None);
    };
    let mapped = map_model_id(&orig_model, mappings, default_fallback);
    if mapped == orig_model {
        return (None, Some(orig_model));
    }
    obj.insert("model".to_string(), Value::String(mapped.clone()));
    match serde_json::to_vec(&val) {
        Ok(bytes) => (Some(bytes), Some(mapped)),
        Err(_) => (None, Some(orig_model)),
    }
}

/// Detects `/v1beta/models/<model>:<action>` (with optional `?query`), applies config-driven
/// mapping to `<model>`, and returns `(updated_path_and_query, Some(effective_model))`.
pub fn apply_model_mapping_to_gemini_path(
    path_and_query: &str,
    mappings: &BTreeMap<String, String>,
    default_fallback: Option<&str>,
) -> (String, Option<String>) {
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };
    let prefix = if path.starts_with("/v1beta/models/") {
        "/v1beta/models/"
    } else if path.starts_with("/v1/models/") {
        "/v1/models/"
    } else {
        return (path_and_query.to_string(), None);
    };
    let rest = &path[prefix.len()..];
    let Some((raw_model, action)) = rest.split_once(':') else {
        return (path_and_query.to_string(), None);
    };
    if raw_model.is_empty() || action.is_empty() {
        return (path_and_query.to_string(), None);
    }
    let mapped = map_model_id(raw_model, mappings, default_fallback);
    if mapped == raw_model {
        return (path_and_query.to_string(), Some(mapped));
    }
    let updated = match query {
        Some(q) if !q.is_empty() => format!("{prefix}{mapped}:{action}?{q}"),
        _ => format!("{prefix}{mapped}:{action}"),
    };
    (updated, Some(mapped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_match_beats_wildcard_and_fallback() {
        let mut m = BTreeMap::new();
        m.insert("*".to_string(), "catch-all".to_string());
        m.insert("acme-*".to_string(), "prefix-match".to_string());
        m.insert("acme-pro".to_string(), "exact-target".to_string());

        assert_eq!(map_model_id("acme-pro", &m, Some("fallback")), "exact-target");
    }

    #[test]
    fn longest_prefix_wildcard_and_suffix_substitution_work() {
        let mut m = BTreeMap::new();
        m.insert("*".to_string(), "vendor-x/*".to_string());
        m.insert("family-a-*".to_string(), "upstream-a/*".to_string());
        m.insert("family-a-mini-*".to_string(), "fixed-small".to_string());

        assert_eq!(
            map_model_id("family-a-mini-v2", &m, None),
            "fixed-small"
        );
        assert_eq!(
            map_model_id("family-a-large", &m, None),
            "upstream-a/large"
        );
        assert_eq!(
            map_model_id("other-model", &m, None),
            "vendor-x/other-model"
        );
    }

    #[test]
    fn fallback_and_passthrough_behavior() {
        let empty = BTreeMap::new();
        assert_eq!(map_model_id("m-orig", &empty, Some("m-default")), "m-default");
        assert_eq!(map_model_id("m-orig", &empty, Some("  ")), "m-orig");
        assert_eq!(map_model_id("m-orig", &empty, None), "m-orig");
    }

    #[test]
    fn json_mapping_avoids_reserialization_when_unchanged() {
        let mut m = BTreeMap::new();
        m.insert("m-in".to_string(), "m-out".to_string());

        let unchanged_raw = br#"{"model": "m-same", "stream": true}"#;
        let (rewritten, model) = apply_model_mapping_to_json(unchanged_raw, &m, None);
        assert!(rewritten.is_none());
        assert_eq!(model.as_deref(), Some("m-same"));

        let changed_raw = br#"{"model": "m-in", "stream": true}"#;
        let (rewritten2, model2) = apply_model_mapping_to_json(changed_raw, &m, None);
        assert_eq!(model2.as_deref(), Some("m-out"));
        let parsed: Value = serde_json::from_slice(&rewritten2.unwrap()).unwrap();
        assert_eq!(parsed["model"], Value::String("m-out".to_string()));
        assert_eq!(parsed["stream"], Value::Bool(true));
    }

    #[test]
    fn gemini_action_path_mapping_preserves_action_and_query() {
        let mut m = BTreeMap::new();
        m.insert("tier-*".to_string(), "upstream-tier-*".to_string());

        let (updated, model) = apply_model_mapping_to_gemini_path(
            "/v1beta/models/tier-fast:streamGenerateContent?alt=sse",
            &m,
            None,
        );
        assert_eq!(
            updated,
            "/v1beta/models/upstream-tier-fast:streamGenerateContent?alt=sse"
        );
        assert_eq!(model.as_deref(), Some("upstream-tier-fast"));

        let (untouched, none_model) =
            apply_model_mapping_to_gemini_path("/v1/chat/completions", &m, None);
        assert_eq!(untouched, "/v1/chat/completions");
        assert!(none_model.is_none());
    }
}
