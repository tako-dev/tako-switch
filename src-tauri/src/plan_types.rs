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
    /// Opaque Rust-managed secret handle (e.g. `sec_...`); empty for `Official` / `CloudSeats`.
    #[serde(default)]
    pub secret_handle: String,
    /// Redacted preview for UI display (e.g. `sk-or-•••9a2f`).
    #[serde(default)]
    pub masked_key: String,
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
