use crate::adapters::AppId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Standard wire protocol dialect spoken by an upstream `ComputePlan` or inbound client route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolDialect {
    #[default]
    OpenAiChat,
    OpenAiResponses,
    AnthropicMessages,
    GeminiNative,
}

/// First-class compute source category (`L1` / `L4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Official,
    #[default]
    TakoPayg,
    CloudSeats,
    ThirdPartyTokenPlan,
}

/// Rolling or calendar budget window for local quota tracking (`L4` Mode B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BudgetWindowKind {
    Rolling5h,
    Daily,
    Weekly,
    #[default]
    Monthly30d,
}

/// Dual-mode quota tracking specification (`L4`):
/// - `HttpProbe`: Declarative same-origin read-only HTTPS GET probe extracting balance fields via dot-paths.
/// - `LocalBudget`: Local periodic deduction against `usage_ledger.sqlite` when provider has no balance API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum QuotaTrackerSpec {
    #[default]
    None,
    HttpProbe {
        /// Same-origin path (e.g. `"/v1/dashboard/billing/credit_grants"` or `"/api/user/self"`).
        endpoint_path: String,
        /// Dot-path to remaining numeric balance (e.g. `"data.quota"` or `"total_available"`).
        remain_json_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total_json_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        used_json_path: Option<String>,
        /// Optional divisor/multiplier to convert raw numeric field into display currency/credits (default 1.0).
        #[serde(default = "default_unit_scale")]
        unit_scale: f64,
        #[serde(default = "default_currency_label")]
        currency_label: String,
    },
    LocalBudget {
        window: BudgetWindowKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_total_tokens: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_requests: Option<u64>,
        /// Anchor epoch seconds for window calculation (0 = rolling / UTC boundary).
        #[serde(default)]
        anchor_epoch_secs: u64,
    },
}

fn default_unit_scale() -> f64 {
    1.0
}

fn default_currency_label() -> String {
    "USD".to_string()
}

/// First-class compute plan metadata persisted in `~/.tako/switch/plans.json`.
/// Raw API keys are NEVER stored here or serialized to the frontend; `secret_handle` references
/// an entry in `0600` `~/.tako/switch/plan_secrets.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputePlan {
    pub id: String,
    pub name: String,
    pub kind: PlanKind,
    pub protocol: ProtocolDialect,
    /// Upstream base URL (e.g. `https://openrouter.ai/api` or `https://api.anthropic.com`).
    pub base_url: String,
    /// Optional official native Anthropic endpoint for dual-channel vendors
    /// (e.g. `https://open.bigmodel.cn/api/anthropic`, `https://api.deepseek.com/anthropic`).
    /// When set and an inbound client speaks `AnthropicMessages`, the gateway routes natively
    /// without lossy protocol translation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_base_url: Option<String>,
    /// Opaque Rust-managed secret handle (e.g. `sec_...`); empty for `Official` / `CloudSeats`.
    #[serde(default)]
    pub secret_handle: String,
    /// Redacted preview for UI display (e.g. `sk-or-•••9a2f`).
    #[serde(default)]
    pub masked_key: String,
    /// Whether this 3rd-party plan's models should be appended into desktop apps' model menus
    /// while Tako remains the primary default engine.
    #[serde(default = "default_append_to_menus")]
    pub append_to_menus: bool,
    /// Curated or discovered upstream model IDs offered by this plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// Visual 3-tier slot alignment (replaces manual regex rules for Opus / Sonnet / Haiku).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opus_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sonnet_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haiku_model: Option<String>,
    /// Config-driven model mapping rules (`inbound_pattern` -> `upstream_model_id`).
    /// Supports exact match and trailing `*` prefix match; zero hardcoded model names.
    #[serde(default)]
    pub model_mappings: BTreeMap<String, String>,
    /// Optional fallback upstream model when inbound model is unmapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_upstream_model: Option<String>,
    /// Optional extra static non-secret headers (e.g. `HTTP-Referer`, `X-Title`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub quota_tracker: QuotaTrackerSpec,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub updated_at_ms: u64,
}

fn default_enabled() -> bool {
    true
}

fn default_append_to_menus() -> bool {
    true
}

pub const BYOK_WIRE_MODEL_PREFIX: &str = "byok--";
const BYOK_SLASH_TOKEN: &str = "__slash__";

/// Encodes an appended 3rd-party model ID into a collision-free wire slug (`byok--<plan_id>--<model>`)
/// safe across Gemini URL paths, OpenAI/Codex slugs, WorkBuddy `custom-local:`, and Claude hex wire IDs.
pub fn encode_byok_wire_model_id(plan_id: &str, model_id: &str) -> String {
    let clean_plan = plan_id.trim();
    let clean_model = model_id.trim().replace('/', BYOK_SLASH_TOKEN);
    format!("{BYOK_WIRE_MODEL_PREFIX}{clean_plan}--{clean_model}")
}

/// Decodes a `byok--<plan_id>--<model>` wire slug (ignoring client prefixes like `models/`, `tako-`,
/// `custom:`, or `custom-local:`) back to `(plan_id, real_upstream_model_id)`.
pub fn decode_byok_wire_model_id(wire_id: &str) -> Option<(String, String)> {
    let mut s = wire_id.trim();
    for prefix in ["models/", "custom-local:", "custom:", "tako-"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
        }
    }
    let rest = s.strip_prefix(BYOK_WIRE_MODEL_PREFIX)?;
    let (plan_id, raw_model) = rest.split_once("--")?;
    let clean_plan = plan_id.trim();
    let clean_model = raw_model.trim().replace(BYOK_SLASH_TOKEN, "/");
    if clean_plan.is_empty() || clean_model.is_empty() {
        return None;
    }
    Some((clean_plan.to_string(), clean_model))
}

impl ComputePlan {
    /// Picks the native Anthropic channel when available for `AnthropicMessages` inbound traffic.
    pub fn effective_protocol_and_base_url(
        &self,
        inbound_dialect: ProtocolDialect,
    ) -> (ProtocolDialect, &str) {
        if self.kind == PlanKind::ThirdPartyTokenPlan
            && inbound_dialect == ProtocolDialect::AnthropicMessages
        {
            if let Some(anth) = self
                .anthropic_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return (ProtocolDialect::AnthropicMessages, anth);
            }
        }
        (self.protocol, self.base_url.as_str())
    }

    /// Combines visual 3-tier slot alignment (`opus_model` / `sonnet_model` / `haiku_model`)
    /// with explicit `model_mappings` (explicit rules win).
    pub fn effective_model_mappings(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut insert_tier = |needle: &str, target: &Option<String>| {
            if let Some(m) = target.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                out.insert(format!("claude-{needle}*"), m.to_string());
                out.insert(format!("claude-3-{needle}*"), m.to_string());
                out.insert(format!("claude-3-5-{needle}*"), m.to_string());
                out.insert(format!("claude-3-7-{needle}*"), m.to_string());
                out.insert(format!("claude-4-{needle}*"), m.to_string());
                out.insert(needle.to_string(), m.to_string());
            }
        };
        insert_tier("opus", &self.opus_model);
        insert_tier("sonnet", &self.sonnet_model);
        insert_tier("haiku", &self.haiku_model);
        for (k, v) in &self.model_mappings {
            let kt = k.trim();
            let vt = v.trim();
            if !kt.is_empty() && !vt.is_empty() {
                out.insert(kt.to_string(), vt.to_string());
            }
        }
        out
    }

    pub fn effective_default_model(&self) -> Option<&str> {
        self.default_upstream_model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.sonnet_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                self.opus_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                self.models
                    .iter()
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty())
            })
    }

    /// Deduplicated ordered list of concrete upstream model IDs offered by this plan.
    pub fn advertised_models(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut push_unique = |raw: &str| {
            let clean = raw.trim();
            if clean.is_empty() || clean.contains('*') {
                return;
            }
            if !out.iter().any(|existing| existing.eq_ignore_ascii_case(clean)) {
                out.push(clean.to_string());
            }
        };
        for m in &self.models {
            push_unique(m);
        }
        for tier in [&self.sonnet_model, &self.opus_model, &self.haiku_model, &self.default_upstream_model] {
            if let Some(m) = tier.as_deref() {
                push_unique(m);
            }
        }
        for (pat, target) in &self.model_mappings {
            if pat.contains('*') {
                push_unique(target);
            } else {
                push_unique(target);
            }
        }
        out
    }
}

/// Complete persisted multi-Plan registry & per-client routing matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanRegistry {
    pub schema_version: u32,
    pub default_plan_id: String,
    /// Per-desktop-client independent `Plan` binding (`AppId::as_str()` -> `plan_id`).
    #[serde(default)]
    pub client_bindings: BTreeMap<String, String>,
    /// Per-CLI-tool independent `Plan` binding (`cli_tool_id` -> `plan_id`).
    #[serde(default)]
    pub cli_bindings: BTreeMap<String, String>,
    pub plans: Vec<ComputePlan>,
}

impl PlanRegistry {
    pub fn resolve_plan_for_app(&self, app_id: AppId) -> Option<&ComputePlan> {
        let target_id = self
            .client_bindings
            .get(app_id.as_str())
            .map(String::as_str)
            .unwrap_or(self.default_plan_id.as_str());
        self.plans
            .iter()
            .find(|p| p.id == target_id && p.enabled)
            .or_else(|| {
                self.plans
                    .iter()
                    .find(|p| p.id == self.default_plan_id && p.enabled)
            })
    }
}

/// Zero-content telemetry record written to `~/.tako/switch/usage_ledger.sqlite`.
/// NEVER includes prompt bodies, completion bodies, tool arguments, or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageEventRecord {
    pub ts_ms: i64,
    pub client_id: String,
    pub plan_id: String,
    pub plan_name: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub ttft_ms: Option<u64>,
    pub duration_ms: u64,
    pub status_code: u16,
}
