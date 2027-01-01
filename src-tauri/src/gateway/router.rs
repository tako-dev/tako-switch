use crate::adapters::AppId;
use crate::gateway::dialect::{is_inference_endpoint, target_endpoint_path};
use crate::plan_types::{ComputePlan, PlanKind, PlanRegistry, ProtocolDialect};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static IN_FLIGHT_STREAMS: AtomicUsize = AtomicUsize::new(0);
static LAST_GATEWAY_ACTIVITY_MS: AtomicU64 = AtomicU64::new(0);
static GATEWAY_BOOT_MS: OnceLock<u64> = OnceLock::new();

fn now_epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn boot_epoch_ms() -> u64 {
    *GATEWAY_BOOT_MS.get_or_init(now_epoch_ms)
}

pub fn touch_gateway_activity() {
    let _ = boot_epoch_ms();
    LAST_GATEWAY_ACTIVITY_MS.store(now_epoch_ms(), Ordering::Release);
}

pub fn in_flight_stream_count() -> usize {
    IN_FLIGHT_STREAMS.load(Ordering::Acquire)
}

/// Returns how long the gateway has been idle (`Duration::ZERO` while any stream is active).
pub fn gateway_idle_duration() -> Duration {
    if in_flight_stream_count() > 0 {
        return Duration::ZERO;
    }
    let last = LAST_GATEWAY_ACTIVITY_MS.load(Ordering::Acquire);
    let anchor = if last == 0 { boot_epoch_ms() } else { last };
    Duration::from_millis(now_epoch_ms().saturating_sub(anchor))
}

/// RAII guard incrementing/decrementing `IN_FLIGHT_STREAMS` and touching idle timestamp.
#[derive(Debug)]
pub struct InFlightStreamGuard {
    _private: (),
}

impl InFlightStreamGuard {
    pub fn acquire() -> Self {
        IN_FLIGHT_STREAMS.fetch_add(1, Ordering::AcqRel);
        touch_gateway_activity();
        Self { _private: () }
    }
}

impl Drop for InFlightStreamGuard {
    fn drop(&mut self) {
        let _ = IN_FLIGHT_STREAMS.fetch_update(Ordering::AcqRel, Ordering::Acquire, |c| {
            Some(c.saturating_sub(1))
        });
        touch_gateway_activity();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundRouteInfo {
    pub app_id: Option<AppId>,
    pub client_label: String,
    pub inbound_dialect: ProtocolDialect,
    pub stripped_path_and_query: String,
    pub explicit_plan_override: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGatewayTarget {
    pub inbound: InboundRouteInfo,
    pub plan: ComputePlan,
    pub needs_dialect_conversion: bool,
    pub upstream_url: String,
}

fn split_pq(pq: &str) -> (&str, Option<&str>) {
    pq.split_once('?').map_or((pq, None), |(p, q)| (p, Some(q)))
}

fn strip_prefix_keep_query(pq: &str, prefix: &str) -> String {
    let (path, query) = split_pq(pq);
    let rest = path.strip_prefix(prefix).unwrap_or(path);
    let norm = if rest.is_empty() { "/" } else { rest };
    match query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{norm}?{q}"),
        None => norm.to_string(),
    }
}

fn matches_prefix(path: &str, prefix: &str) -> bool {
    path == prefix || (path.starts_with(prefix) && path.as_bytes().get(prefix.len()) == Some(&b'/'))
}

fn infer_dialect(path: &str, fallback: ProtocolDialect, has_anthropic_header: bool) -> ProtocolDialect {
    if path.starts_with("/v1beta/models/") || (path.starts_with("/v1/models/") && path.contains(':')) {
        ProtocolDialect::GeminiNative
    } else if path.starts_with("/v1/messages") || path == "/messages" || has_anthropic_header {
        ProtocolDialect::AnthropicMessages
    } else if path.starts_with("/v1/responses") || path == "/responses" {
        ProtocolDialect::OpenAiResponses
    } else if path.starts_with("/v1/chat/completions") || path == "/chat/completions" {
        ProtocolDialect::OpenAiChat
    } else {
        fallback
    }
}

fn parse_explicit_plan_prefix(pq: &str) -> Option<(String, String)> {
    let (path, query) = split_pq(pq);
    let rest = path.strip_prefix("/plan/")?;
    let (plan_id, tail) = match rest.split_once('/') {
        Some((id, rem)) => (id, format!("/{rem}")),
        None => (rest, "/".to_string()),
    };
    if plan_id.is_empty() {
        return None;
    }
    let next = match query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{tail}?{q}"),
        None => tail,
    };
    Some((plan_id.to_string(), next))
}

fn parse_cli_tool_prefix(pq: &str) -> Option<(String, String)> {
    let (path, query) = split_pq(pq);
    let rest = path.strip_prefix("/cli/")?;
    let (tool_id, tail) = match rest.split_once('/') {
        Some((id, rem)) => (id, format!("/{rem}")),
        None => (rest, "/".to_string()),
    };
    if tool_id.is_empty() {
        return None;
    }
    let next = match query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{tail}?{q}"),
        None => tail,
    };
    Some((tool_id.to_string(), next))
}

fn cli_tool_defaults(tool_id: &str) -> (Option<AppId>, ProtocolDialect) {
    match tool_id {
        "claude-cli" => (Some(AppId::Claude), ProtocolDialect::AnthropicMessages),
        "codex-cli" => (Some(AppId::Codex), ProtocolDialect::OpenAiResponses),
        "agy-cli" => (Some(AppId::Antigravity), ProtocolDialect::GeminiNative),
        "traex" => (None, ProtocolDialect::OpenAiResponses),
        "pi-cli" | "grok-cli" => (None, ProtocolDialect::OpenAiChat),
        _ => (None, ProtocolDialect::OpenAiChat),
    }
}

/// Classifies an inbound local gateway route into client identity and protocol dialect.
pub fn classify_inbound_request(path_and_query: &str, has_anthropic_header: bool) -> InboundRouteInfo {
    if let Some((plan_id, inner_pq)) = parse_explicit_plan_prefix(path_and_query) {
        let mut info = classify_inbound_request(&inner_pq, has_anthropic_header);
        info.explicit_plan_override = Some(plan_id);
        return info;
    }

    if let Some((tool_id, stripped)) = parse_cli_tool_prefix(path_and_query) {
        let (app_id, default_dialect) = cli_tool_defaults(&tool_id);
        let (sp, _) = split_pq(&stripped);
        return InboundRouteInfo {
            app_id,
            client_label: tool_id,
            inbound_dialect: infer_dialect(sp, default_dialect, has_anthropic_header),
            stripped_path_and_query: stripped,
            explicit_plan_override: None,
        };
    }

    let (path, _) = split_pq(path_and_query);
    let prefixed: [(&str, AppId, &str, ProtocolDialect); 5] = [
        ("/codex-managed", AppId::Codex, "codex-managed", ProtocolDialect::OpenAiResponses),
        ("/codex", AppId::Codex, "codex", ProtocolDialect::OpenAiResponses),
        ("/claude-code", AppId::Claude, "claude-code", ProtocolDialect::AnthropicMessages),
        ("/claude", AppId::Claude, "claude", ProtocolDialect::AnthropicMessages),
        ("/workbuddy", AppId::WorkBuddy, "workbuddy", ProtocolDialect::OpenAiChat),
    ];

    for (prefix, app, label, default_dialect) in prefixed {
        if matches_prefix(path, prefix) {
            let mut stripped = strip_prefix_keep_query(path_and_query, prefix);
            if prefix == "/workbuddy" {
                let (sp, q) = split_pq(&stripped);
                if sp == "/chat/completions" {
                    stripped = match q.filter(|s| !s.is_empty()) {
                        Some(qs) => format!("/v1/chat/completions?{qs}"),
                        None => "/v1/chat/completions".to_string(),
                    };
                }
            }
            let (sp, _) = split_pq(&stripped);
            return InboundRouteInfo {
                app_id: Some(app),
                client_label: label.to_string(),
                inbound_dialect: infer_dialect(sp, default_dialect, has_anthropic_header),
                stripped_path_and_query: stripped,
                explicit_plan_override: None,
            };
        }
    }

    let (app_id, client_label, inbound_dialect) =
        if path.starts_with("/v1/messages") || has_anthropic_header {
            (Some(AppId::Claude), "claude", ProtocolDialect::AnthropicMessages)
        } else if path.starts_with("/v1beta/models/") {
            (Some(AppId::Antigravity), "antigravity", ProtocolDialect::GeminiNative)
        } else if path.starts_with("/v1/responses") {
            (None, "openai-responses", ProtocolDialect::OpenAiResponses)
        } else if path.starts_with("/v1/chat/completions") {
            (None, "openai-chat", ProtocolDialect::OpenAiChat)
        } else {
            (Some(AppId::Antigravity), "antigravity", ProtocolDialect::GeminiNative)
        };

    InboundRouteInfo {
        app_id,
        client_label: client_label.to_string(),
        inbound_dialect,
        stripped_path_and_query: path_and_query.to_string(),
        explicit_plan_override: None,
    }
}

/// Joins upstream `base_url` + endpoint path without duplicate `/v1/v1` or `/v1beta/v1beta`.
pub fn join_upstream_url(base_url: &str, endpoint_path_and_query: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let trimmed = endpoint_path_and_query.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return base.to_string();
    }
    let normalized = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    let (ep_path, ep_query) = split_pq(&normalized);
    let dedup = if base.ends_with("/v1") && (ep_path == "/v1" || ep_path.starts_with("/v1/")) {
        ep_path.strip_prefix("/v1").unwrap_or(ep_path)
    } else if base.ends_with("/v1beta")
        && (ep_path == "/v1beta" || ep_path.starts_with("/v1beta/"))
    {
        ep_path.strip_prefix("/v1beta").unwrap_or(ep_path)
    } else {
        ep_path
    };
    match ep_query.filter(|q| !q.is_empty()) {
        Some(q) => format!("{base}{dedup}?{q}"),
        None => format!("{base}{dedup}"),
    }
}

fn finalize_gateway_target(
    inbound: InboundRouteInfo,
    plan: ComputePlan,
) -> ResolvedGatewayTarget {
    let is_inference = is_inference_endpoint(&inbound.stripped_path_and_query);
    let (effective_protocol, effective_base_url) =
        plan.effective_protocol_and_base_url(inbound.inbound_dialect);
    let needs_dialect_conversion = is_inference
        && inbound.inbound_dialect != effective_protocol
        && plan.kind == PlanKind::ThirdPartyTokenPlan;

    let endpoint = if needs_dialect_conversion {
        let model_hint = plan.effective_default_model().unwrap_or("default");
        target_endpoint_path(effective_protocol, model_hint, false)
    } else {
        inbound.stripped_path_and_query.clone()
    };
    let upstream_url = join_upstream_url(effective_base_url, &endpoint);

    ResolvedGatewayTarget {
        inbound,
        plan,
        needs_dialect_conversion,
        upstream_url,
    }
}

/// Builds a `ResolvedGatewayTarget` explicitly targeting `plan_id` (used for `byok--<plan_id>--<model>`
/// appended-menu model routing while Tako remains the client's default engine).
pub fn resolve_explicit_plan_gateway_target(
    reg: &PlanRegistry,
    plan_id: &str,
    path_and_query: &str,
    has_anthropic_header: bool,
) -> Result<ResolvedGatewayTarget, String> {
    let mut inbound = classify_inbound_request(path_and_query, has_anthropic_header);
    if inbound.client_label == "codex-managed" {
        inbound.client_label = "codex".to_string();
    }
    inbound.explicit_plan_override = Some(plan_id.to_string());
    let plan = reg
        .plans
        .iter()
        .find(|p| p.id == plan_id && p.enabled && p.kind == PlanKind::ThirdPartyTokenPlan)
        .ok_or_else(|| format!("自带密钥算力计划不存在或未启用: {plan_id}"))?
        .clone();
    Ok(finalize_gateway_target(inbound, plan))
}

/// Resolves the target `ComputePlan`, dialect-conversion flag, and upstream URL.
pub fn resolve_gateway_target(
    reg: &PlanRegistry,
    path_and_query: &str,
    has_anthropic_header: bool,
) -> Result<ResolvedGatewayTarget, String> {
    let mut inbound = classify_inbound_request(path_and_query, has_anthropic_header);
    let find_enabled = |id: &str| reg.plans.iter().find(|p| p.id == id && p.enabled);

    let plan = if let Some(ref plan_id) = inbound.explicit_plan_override {
        find_enabled(plan_id).ok_or_else(|| format!("指定的算力计划不存在或未启用: {plan_id}"))?
    } else if inbound.client_label == "claude-code" {
        if let Some(cli_plan_id) = reg
            .cli_bindings
            .get("claude-code")
            .or_else(|| reg.cli_bindings.get("claude-cli"))
        {
            find_enabled(cli_plan_id)
                .or_else(|| reg.resolve_plan_for_app(AppId::Claude))
                .ok_or_else(|| format!("CLI 绑定的算力计划不可用: {cli_plan_id}"))?
        } else {
            reg.resolve_plan_for_app(AppId::Claude)
                .ok_or_else(|| "未找到客户端 claude 可用的算力计划".to_string())?
        }
    } else if inbound.client_label == "codex-managed" {
        inbound.client_label = "codex".to_string();
        if let Some(app_plan_id) = reg.client_bindings.get("codex") {
            find_enabled(app_plan_id)
                .or_else(|| reg.resolve_plan_for_app(AppId::Codex))
                .ok_or_else(|| format!("客户端 codex 绑定的算力计划不可用: {app_plan_id}"))?
        } else if let Some(cli_plan_id) = reg.cli_bindings.get("codex-cli") {
            find_enabled(cli_plan_id)
                .or_else(|| reg.resolve_plan_for_app(AppId::Codex))
                .ok_or_else(|| format!("CLI 绑定的算力计划不可用: {cli_plan_id}"))?
        } else {
            reg.resolve_plan_for_app(AppId::Codex)
                .ok_or_else(|| "未找到客户端 codex 可用的算力计划".to_string())?
        }
    } else if let Some(cli_plan_id) = reg.cli_bindings.get(&inbound.client_label) {
        find_enabled(cli_plan_id)
            .or_else(|| inbound.app_id.and_then(|app| reg.resolve_plan_for_app(app)))
            .ok_or_else(|| format!("CLI 绑定的算力计划不可用: {cli_plan_id}"))?
    } else if let Some(app_id) = inbound.app_id {
        reg.resolve_plan_for_app(app_id)
            .ok_or_else(|| format!("未找到客户端 {} 可用的算力计划", app_id.as_str()))?
    } else {
        find_enabled(&reg.default_plan_id)
            .ok_or_else(|| format!("默认算力计划不可用: {}", reg.default_plan_id))?
    }
    .clone();

    Ok(finalize_gateway_target(inbound, plan))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_types::QuotaTrackerSpec;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn plan(id: &str, kind: PlanKind, protocol: ProtocolDialect, base_url: &str) -> ComputePlan {
        ComputePlan {
            id: id.into(),
            name: id.into(),
            kind,
            protocol,
            base_url: base_url.into(),
            anthropic_base_url: None,
            secret_handle: String::new(),
            masked_key: String::new(),
            append_to_menus: kind == PlanKind::ThirdPartyTokenPlan,
            models: Vec::new(),
            opus_model: None,
            sonnet_model: None,
            haiku_model: None,
            model_mappings: BTreeMap::new(),
            default_upstream_model: None,
            extra_headers: BTreeMap::new(),
            quota_tracker: QuotaTrackerSpec::None,
            enabled: true,
            updated_at_ms: 0,
        }
    }

    fn registry() -> PlanRegistry {
        let mut client_bindings = BTreeMap::new();
        client_bindings.insert("codex".into(), "plan-oai".into());
        client_bindings.insert("claude".into(), "plan-or".into());
        client_bindings.insert("workbuddy".into(), "plan-tako".into());
        client_bindings.insert("antigravity".into(), "plan-gem".into());
        let mut cli_bindings = BTreeMap::new();
        cli_bindings.insert("claude-code".into(), "plan-anth".into());
        PlanRegistry {
            schema_version: 1,
            default_plan_id: "plan-tako".into(),
            client_bindings,
            cli_bindings,
            plans: vec![
                plan("plan-tako", PlanKind::TakoPayg, ProtocolDialect::OpenAiChat, "https://tako.example.com"),
                plan("plan-oai", PlanKind::ThirdPartyTokenPlan, ProtocolDialect::OpenAiResponses, "https://api.provider-a.test/v1"),
                plan("plan-or", PlanKind::ThirdPartyTokenPlan, ProtocolDialect::OpenAiChat, "https://openrouter.ai/api/v1"),
                plan("plan-anth", PlanKind::ThirdPartyTokenPlan, ProtocolDialect::AnthropicMessages, "https://api.provider-b.test"),
                plan("plan-gem", PlanKind::ThirdPartyTokenPlan, ProtocolDialect::GeminiNative, "https://gem.provider-c.test/v1beta"),
            ],
        }
    }

    #[test]
    fn classifies_all_client_prefixes_and_explicit_plan_routes() {
        let r1 = classify_inbound_request("/codex/v1/responses", false);
        assert_eq!((r1.app_id, r1.inbound_dialect), (Some(AppId::Codex), ProtocolDialect::OpenAiResponses));
        assert_eq!(r1.stripped_path_and_query, "/v1/responses");

        let r2 = classify_inbound_request("/codex-managed/v1/chat/completions", false);
        assert_eq!((r2.app_id, r2.inbound_dialect), (Some(AppId::Codex), ProtocolDialect::OpenAiChat));

        let r3 = classify_inbound_request("/claude-code/v1/messages?beta=true", false);
        assert_eq!(r3.client_label, "claude-code");
        assert_eq!(r3.stripped_path_and_query, "/v1/messages?beta=true");

        let r4 = classify_inbound_request("/workbuddy/chat/completions", false);
        assert_eq!((r4.app_id, r4.stripped_path_and_query.as_str()), (Some(AppId::WorkBuddy), "/v1/chat/completions"));

        let r5 = classify_inbound_request("/v1beta/models/model-x:streamGenerateContent?alt=sse", false);
        assert_eq!((r5.app_id, r5.inbound_dialect), (Some(AppId::Antigravity), ProtocolDialect::GeminiNative));

        let r6 = classify_inbound_request("/plan/plan-anth/v1/messages", true);
        assert_eq!(r6.explicit_plan_override.as_deref(), Some("plan-anth"));
        assert_eq!(r6.inbound_dialect, ProtocolDialect::AnthropicMessages);
    }

    #[test]
    fn joins_urls_without_duplicate_version_prefix() {
        assert_eq!(
            join_upstream_url("https://openrouter.ai/api/v1", "/v1/chat/completions"),
            "https://openrouter.ai/api/v1/chat/completions"
        );
        assert_eq!(
            join_upstream_url("https://gem.test/v1beta/", "/v1beta/models/m1:generateContent?alt=sse"),
            "https://gem.test/v1beta/models/m1:generateContent?alt=sse"
        );
    }

    #[test]
    fn isolates_heterogeneous_plans_concurrently() {
        let reg = Arc::new(registry());
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let reg = Arc::clone(&reg);
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        match i % 4 {
                            0 => {
                                let t = resolve_gateway_target(&reg, "/claude/v1/messages", true).unwrap();
                                assert_eq!(t.plan.id, "plan-or");
                                assert!(t.needs_dialect_conversion);
                                assert_eq!(t.upstream_url, "https://openrouter.ai/api/v1/chat/completions");
                            }
                            1 => {
                                let t = resolve_gateway_target(&reg, "/codex/v1/responses", false).unwrap();
                                assert_eq!(t.plan.id, "plan-oai");
                                assert!(!t.needs_dialect_conversion);
                                assert_eq!(t.upstream_url, "https://api.provider-a.test/v1/responses");
                            }
                            2 => {
                                let t = resolve_gateway_target(&reg, "/claude-code/v1/messages", false).unwrap();
                                assert_eq!(t.plan.id, "plan-anth");
                                assert!(!t.needs_dialect_conversion);
                            }
                            _ => {
                                let t = resolve_gateway_target(&reg, "/plan/plan-gem/v1beta/models/m1:generateContent", false).unwrap();
                                assert_eq!(t.plan.id, "plan-gem");
                                assert_eq!(t.upstream_url, "https://gem.provider-c.test/v1beta/models/m1:generateContent");
                            }
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
    }

    #[test]
    fn tracks_in_flight_streams_and_idle_timer() {
        let before = in_flight_stream_count();
        let guard = InFlightStreamGuard::acquire();
        assert_eq!(in_flight_stream_count(), before + 1);
        assert_eq!(gateway_idle_duration(), Duration::ZERO);
        drop(guard);
        assert_eq!(in_flight_stream_count(), before);
        std::thread::sleep(Duration::from_millis(15));
        if in_flight_stream_count() == 0 {
            assert!(gateway_idle_duration() >= Duration::from_millis(10));
        }
    }
}
