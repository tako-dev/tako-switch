pub mod dialect;
pub mod dialect_tools;
pub mod model_mapper;
pub mod router;
pub mod sse_tap;

pub use dialect::{
    convert_non_stream_response, convert_request_if_needed, is_inference_endpoint,
    is_passthrough_dialect, target_endpoint_path, ConvertedRequest, DialectSseAdapter,
};
pub use model_mapper::{
    apply_model_mapping_to_gemini_path, apply_model_mapping_to_json, map_model_id,
};
pub use router::{
    classify_inbound_request, gateway_idle_duration, in_flight_stream_count, join_upstream_url,
    resolve_explicit_plan_gateway_target, resolve_gateway_target, touch_gateway_activity,
    InFlightStreamGuard, InboundRouteInfo, ResolvedGatewayTarget,
};
pub use sse_tap::{
    SseUsageTapStream, UsageMetrics, UsageTapContext, ZeroContentUsageAccumulator,
    MAX_SSE_TAP_LINE_BYTES,
};

use crate::plan_types::{PlanRegistry, ProtocolDialect};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION};
use std::collections::BTreeMap;

/// Builds upstream auth and static non-secret headers for a `ComputePlan`.
pub fn build_plan_auth_headers(
    dialect: ProtocolDialect,
    raw_secret: Option<&str>,
    extra_headers: &BTreeMap<String, String>,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let secret = raw_secret.map(str::trim).filter(|s| !s.is_empty());

    match dialect {
        ProtocolDialect::OpenAiChat | ProtocolDialect::OpenAiResponses => {
            if let Some(tok) = secret.and_then(|t| HeaderValue::from_str(&format!("Bearer {t}")).ok()) {
                headers.insert(AUTHORIZATION, tok);
            }
        }
        ProtocolDialect::AnthropicMessages => {
            headers.insert(HeaderName::from_static("anthropic-version"), HeaderValue::from_static("2023-06-01"));
            if let Some(tok) = secret.and_then(|t| HeaderValue::from_str(t).ok()) {
                headers.insert(HeaderName::from_static("x-api-key"), tok);
            }
        }
        ProtocolDialect::GeminiNative => {
            if let Some(tok) = secret.and_then(|t| HeaderValue::from_str(t).ok()) {
                headers.insert(HeaderName::from_static("x-goog-api-key"), tok);
            }
        }
    }

    for (k, v) in extra_headers {
        let (key, val_str) = (k.trim(), v.trim());
        if !key.is_empty() && !val_str.is_empty() {
            if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(key.as_bytes()), HeaderValue::from_str(val_str)) {
                headers.entry(name).or_insert(val);
            }
        }
    }
    headers
}

/// Output of Stages 1 -> 2 -> 3 ready for upstream dispatch + Stage 4 SSE tapping.
#[derive(Debug, Clone)]
pub struct PreparedUpstreamRequest {
    pub target: ResolvedGatewayTarget,
    pub upstream_url: String,
    pub headers: HeaderMap,
    /// `None` means zero-rewrite raw streaming passthrough of the inbound body.
    pub body: Option<Vec<u8>>,
    pub effective_model: Option<String>,
    pub is_stream: bool,
}

fn extract_gemini_url_model(path_and_query: &str) -> Option<&str> {
    let path = path_and_query.split('?').next()?;
    let rest = path.strip_prefix("/v1beta/models/").or_else(|| path.strip_prefix("/v1/models/"))?;
    rest.split_once(':').map(|(m, _)| m).filter(|m| !m.is_empty())
}

/// Executes Stages 1 -> 2 -> 3 and constructs upstream URL, body, and auth headers.
pub fn prepare_upstream_request(
    reg: &PlanRegistry,
    path_and_query: &str,
    has_anthropic_header: bool,
    raw_body: Option<&[u8]>,
    raw_secret: Option<&str>,
) -> Result<PreparedUpstreamRequest, String> {
    let target = resolve_gateway_target(reg, path_and_query, has_anthropic_header)?;
    prepare_upstream_request_for_target(target, raw_body, raw_secret)
}

/// Executes Stages 2 -> 3 for an already-resolved `ResolvedGatewayTarget` (including `byok--`
/// appended-menu model routing and dual-channel native Anthropic selection).
pub fn prepare_upstream_request_for_target(
    target: ResolvedGatewayTarget,
    raw_body: Option<&[u8]>,
    raw_secret: Option<&str>,
) -> Result<PreparedUpstreamRequest, String> {
    let plan = &target.plan;
    let (effective_protocol, effective_base_url) =
        plan.effective_protocol_and_base_url(target.inbound.inbound_dialect);
    let effective_mappings = plan.effective_model_mappings();
    let effective_default = plan.effective_default_model();

    let url_stream = target.inbound.stripped_path_and_query.contains("streamGenerateContent");
    let url_model = extract_gemini_url_model(&target.inbound.stripped_path_and_query);

    let mut path_after_dialect = target.inbound.stripped_path_and_query.clone();
    let mut working_body: Option<Vec<u8>> = None;
    let mut is_stream = url_stream;
    let mut effective_model: Option<String> = url_model.map(str::to_string);

    let is_inference = is_inference_endpoint(&target.inbound.stripped_path_and_query);
    if target.needs_dialect_conversion && is_inference {
        if let Some(raw) = raw_body {
            if let Some(conv) = convert_request_if_needed(
                target.inbound.inbound_dialect,
                effective_protocol,
                raw,
                url_model,
                url_stream,
            )? {
                path_after_dialect = conv.new_path_and_query;
                is_stream = conv.is_stream;
                if !conv.model.is_empty() {
                    effective_model = Some(conv.model);
                }
                working_body = Some(conv.body);
            }
        }
    }

    let final_path = if !is_inference {
        path_after_dialect
    } else if effective_protocol == ProtocolDialect::GeminiNative {
        let (mapped_path, mapped_model) = apply_model_mapping_to_gemini_path(
            &path_after_dialect,
            &effective_mappings,
            effective_default,
        );
        if mapped_model.is_some() {
            effective_model = mapped_model;
        }
        mapped_path
    } else {
        if let Some(slice) = working_body.as_deref().or(raw_body) {
            let (rewritten, mapped_model) =
                apply_model_mapping_to_json(slice, &effective_mappings, effective_default);
            if mapped_model.is_some() {
                effective_model = mapped_model;
            }
            if let Some(new_bytes) = rewritten {
                working_body = Some(new_bytes);
            }
        }
        path_after_dialect
    };

    let upstream_url = join_upstream_url(effective_base_url, &final_path);
    let headers = build_plan_auth_headers(effective_protocol, raw_secret, &plan.extra_headers);
    Ok(PreparedUpstreamRequest {
        target,
        upstream_url,
        headers,
        body: working_body,
        effective_model,
        is_stream,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_dialect_specific_auth_and_extra_headers() {
        let mut extra = BTreeMap::new();
        extra.insert("X-Title".into(), "Tako".into());
        let oai = build_plan_auth_headers(ProtocolDialect::OpenAiChat, Some("sk-test"), &extra);
        assert_eq!(oai.get(AUTHORIZATION).unwrap(), "Bearer sk-test");
        assert_eq!(oai.get("x-title").unwrap(), "Tako");
        let anth = build_plan_auth_headers(ProtocolDialect::AnthropicMessages, Some("ak-test"), &extra);
        assert_eq!(anth.get("x-api-key").unwrap(), "ak-test");
        assert_eq!(anth.get("anthropic-version").unwrap(), "2023-06-01");
        let gem = build_plan_auth_headers(ProtocolDialect::GeminiNative, Some("gk-test"), &extra);
        assert_eq!(gem.get("x-goog-api-key").unwrap(), "gk-test");
    }
}
