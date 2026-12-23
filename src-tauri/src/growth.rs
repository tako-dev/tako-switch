use crate::auth::{build_http_client, mask_api_key, open_external_url, read_balance_cache};
use crate::config::{
    key_profile_id, read_main_api_id, read_main_api_key, read_switch_auth, read_switch_state,
    write_atomic, AppPaths,
};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GROWTH_HTTP_TIMEOUT_SECS: u64 = 8;
const SUMMARY_CACHE_TTL_SECS: u64 = 600;
const MAX_CACHED_ACCOUNTS: usize = 8;
const MAX_POSTER_BYTES: usize = 8 * 1024 * 1024;
const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const SHANGHAI_OFFSET_SECS: u64 = 8 * 3600;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageAccount {
    #[serde(default)]
    pub remain_quota: i64,
    #[serde(default)]
    pub used_quota: i64,
    #[serde(default)]
    pub remain_usd: f64,
    #[serde(default)]
    pub used_usd: f64,
    #[serde(default)]
    pub plan_name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub period_unit: String,
    #[serde(default)]
    pub period_value: f64,
    #[serde(default)]
    pub limit_usd: f64,
    #[serde(default)]
    pub used_usd: f64,
    #[serde(default)]
    pub percent: f64,
    #[serde(default)]
    pub reset_time: i64,
    #[serde(default)]
    pub exceeded: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageMainQuota {
    #[serde(default)]
    pub limit_usd: f64,
    #[serde(default)]
    pub used_usd: f64,
    #[serde(default)]
    pub percent: f64,
    #[serde(default)]
    pub reset_time: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageRange {
    #[serde(default)]
    pub days: u32,
    #[serde(default)]
    pub start: i64,
    #[serde(default)]
    pub end: i64,
    #[serde(default)]
    pub day_bucket: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageDaily {
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub consume_usd: f64,
    #[serde(default)]
    pub credit_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummary {
    #[serde(default)]
    pub total_consume_usd: f64,
    #[serde(default)]
    pub requests: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageModel {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub requests: i64,
    #[serde(default)]
    pub prompt_tokens: i64,
    #[serde(default)]
    pub completion_tokens: i64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub share: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageToken {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub unlimited_quota: bool,
    #[serde(default)]
    pub remain_quota: i64,
    #[serde(default)]
    pub used_quota: i64,
    #[serde(default)]
    pub remain_usd: f64,
    #[serde(default)]
    pub used_usd: f64,
    #[serde(default)]
    pub expired_time: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUsage {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub account_mode: String,
    #[serde(default)]
    pub usage_scope: String,
    #[serde(default)]
    pub generated_at: i64,
    #[serde(default)]
    pub quota_per_unit: f64,
    #[serde(default)]
    pub account: UsageAccount,
    #[serde(default)]
    pub token: Option<UsageToken>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    #[serde(default)]
    pub main_quota: Option<UsageMainQuota>,
    #[serde(default)]
    pub range: UsageRange,
    #[serde(default)]
    pub today_consume_usd: f64,
    #[serde(default)]
    pub daily: Vec<UsageDaily>,
    #[serde(default)]
    pub summary: UsageSummary,
    #[serde(default)]
    pub top_models: Vec<UsageModel>,
    #[serde(default)]
    pub top_models_truncated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReferralProgram {
    #[serde(default)]
    pub trial_active: bool,
    #[serde(default)]
    pub trial_usd: String,
    #[serde(default)]
    pub rebate_rate_bps: i32,
    #[serde(default)]
    pub senior_inviter: bool,
    #[serde(default)]
    pub senior_rebate_rate_bps: i32,
    #[serde(default)]
    pub available_slots: i64,
    #[serde(default)]
    pub slot_expiring_at: i64,
    #[serde(default)]
    pub rewarded_invite_limit: i32,
    #[serde(default)]
    pub rewarded_invites_used: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReferralStats {
    #[serde(default)]
    pub invitee_total: i64,
    #[serde(default)]
    pub indirect_invitee_total: i64,
    #[serde(default)]
    pub current_month_rebate_quota: i64,
    #[serde(default)]
    pub current_month_rebate_usd: f64,
    #[serde(default)]
    pub current_month_senior_rebate_usd: f64,
    #[serde(default)]
    pub total_rebate_quota: i64,
    #[serde(default)]
    pub total_rebate_usd: f64,
    #[serde(default)]
    pub total_senior_rebate_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReferralInvite {
    #[serde(default)]
    pub invitee_key: String,
    #[serde(default)]
    pub masked_username: String,
    #[serde(default)]
    pub registered_at: i64,
    #[serde(default)]
    pub trial_usd: f64,
    #[serde(default)]
    pub reward_eligible: bool,
    #[serde(default)]
    pub ineligible_reason: String,
    #[serde(default)]
    pub paid: bool,
    #[serde(default)]
    pub subscription_active: bool,
    #[serde(default)]
    pub net_rebate_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopReferral {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub restricted: bool,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub sign_up_path: String,
    #[serde(default)]
    pub rewards_frozen: bool,
    #[serde(default)]
    pub inviter_bound: bool,
    #[serde(default)]
    pub can_claim_late_trial: bool,
    #[serde(default)]
    pub program: ReferralProgram,
    #[serde(default)]
    pub stats: ReferralStats,
    #[serde(default)]
    pub invites: Vec<ReferralInvite>,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GrowthSnapshot {
    #[serde(default)]
    pub supported: bool,
    #[serde(default)]
    pub account_key: Option<String>,
    #[serde(default)]
    pub account_mode: Option<String>,
    #[serde(default)]
    pub usage_scope: Option<String>,
    #[serde(default)]
    pub fetched_at_unix: u64,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub usage: Option<DesktopUsage>,
    #[serde(default)]
    pub referral: Option<DesktopReferral>,
    #[serde(default)]
    pub last_bind_trial_usd: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

// --- Wire structs (snake_case from tako-src API) ---

#[derive(Debug, Deserialize)]
struct ApiEnvelope<T> {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    data: Option<T>,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageAccount {
    #[serde(default)]
    remain_quota: i64,
    #[serde(default)]
    used_quota: i64,
    #[serde(default)]
    remain_usd: f64,
    #[serde(default)]
    used_usd: f64,
    #[serde(default)]
    plan_name: String,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageWindow {
    #[serde(default)]
    name: String,
    #[serde(default)]
    period_unit: String,
    #[serde(default)]
    period_value: f64,
    #[serde(default)]
    limit_usd: f64,
    #[serde(default)]
    used_usd: f64,
    #[serde(default)]
    percent: f64,
    #[serde(default)]
    reset_time: i64,
    #[serde(default)]
    exceeded: bool,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageMainQuota {
    #[serde(default)]
    limit_usd: f64,
    #[serde(default)]
    used_usd: f64,
    #[serde(default)]
    percent: f64,
    #[serde(default)]
    reset_time: i64,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageRange {
    #[serde(default)]
    days: u32,
    #[serde(default)]
    start: i64,
    #[serde(default)]
    end: i64,
    #[serde(default)]
    day_bucket: String,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageDaily {
    #[serde(default)]
    date: String,
    #[serde(default)]
    consume_usd: f64,
    #[serde(default)]
    credit_usd: f64,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageSummary {
    #[serde(default)]
    total_consume_usd: f64,
    #[serde(default)]
    requests: i64,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageModel {
    #[serde(default)]
    model: String,
    #[serde(default)]
    requests: i64,
    #[serde(default)]
    prompt_tokens: i64,
    #[serde(default)]
    completion_tokens: i64,
    #[serde(default)]
    cost_usd: f64,
    #[serde(default)]
    share: f64,
}

#[derive(Debug, Default, Deserialize)]
struct WireUsageToken {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    unlimited_quota: bool,
    #[serde(default)]
    remain_quota: i64,
    #[serde(default)]
    used_quota: i64,
    #[serde(default)]
    remain_usd: f64,
    #[serde(default)]
    used_usd: f64,
    #[serde(default)]
    expired_time: i64,
}

#[derive(Debug, Default, Deserialize)]
struct WireDesktopUsage {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    account_mode: String,
    #[serde(default)]
    usage_scope: String,
    #[serde(default)]
    generated_at: i64,
    #[serde(default)]
    quota_per_unit: f64,
    #[serde(default)]
    account: WireUsageAccount,
    #[serde(default)]
    token: Option<WireUsageToken>,
    #[serde(default)]
    windows: Vec<WireUsageWindow>,
    #[serde(default)]
    main_quota: Option<WireUsageMainQuota>,
    #[serde(default)]
    range: WireUsageRange,
    #[serde(default)]
    today_consume_usd: f64,
    #[serde(default)]
    daily: Vec<WireUsageDaily>,
    #[serde(default)]
    summary: WireUsageSummary,
    #[serde(default)]
    top_models: Vec<WireUsageModel>,
    #[serde(default)]
    top_models_truncated: bool,
}

impl From<WireDesktopUsage> for DesktopUsage {
    fn from(w: WireDesktopUsage) -> Self {
        Self {
            schema_version: w.schema_version,
            account_mode: w.account_mode,
            usage_scope: w.usage_scope,
            generated_at: w.generated_at,
            quota_per_unit: w.quota_per_unit,
            account: UsageAccount {
                remain_quota: w.account.remain_quota,
                used_quota: w.account.used_quota,
                remain_usd: w.account.remain_usd,
                used_usd: w.account.used_usd,
                plan_name: w.account.plan_name,
            },
            token: w.token.map(|t| UsageToken {
                id: t.id,
                name: t.name,
                unlimited_quota: t.unlimited_quota,
                remain_quota: t.remain_quota,
                used_quota: t.used_quota,
                remain_usd: t.remain_usd,
                used_usd: t.used_usd,
                expired_time: t.expired_time,
            }),
            windows: w
                .windows
                .into_iter()
                .map(|win| UsageWindow {
                    name: win.name,
                    period_unit: win.period_unit,
                    period_value: win.period_value,
                    limit_usd: win.limit_usd,
                    used_usd: win.used_usd,
                    percent: win.percent,
                    reset_time: win.reset_time,
                    exceeded: win.exceeded,
                })
                .collect(),
            main_quota: w.main_quota.map(|mq| UsageMainQuota {
                limit_usd: mq.limit_usd,
                used_usd: mq.used_usd,
                percent: mq.percent,
                reset_time: mq.reset_time,
            }),
            range: UsageRange {
                days: w.range.days,
                start: w.range.start,
                end: w.range.end,
                day_bucket: w.range.day_bucket,
            },
            today_consume_usd: w.today_consume_usd,
            daily: w
                .daily
                .into_iter()
                .map(|d| UsageDaily {
                    date: d.date,
                    consume_usd: d.consume_usd,
                    credit_usd: d.credit_usd,
                })
                .collect(),
            summary: UsageSummary {
                total_consume_usd: w.summary.total_consume_usd,
                requests: w.summary.requests,
            },
            top_models: w
                .top_models
                .into_iter()
                .map(|m| UsageModel {
                    model: m.model,
                    requests: m.requests,
                    prompt_tokens: m.prompt_tokens,
                    completion_tokens: m.completion_tokens,
                    cost_usd: m.cost_usd,
                    share: m.share,
                })
                .collect(),
            top_models_truncated: w.top_models_truncated,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct WireReferralProgram {
    #[serde(default)]
    trial_active: bool,
    #[serde(default)]
    trial_usd: String,
    #[serde(default)]
    rebate_rate_bps: i32,
    #[serde(default)]
    senior_inviter: bool,
    #[serde(default)]
    senior_rebate_rate_bps: i32,
    #[serde(default)]
    available_slots: i64,
    #[serde(default)]
    slot_expiring_at: i64,
    #[serde(default)]
    rewarded_invite_limit: i32,
    #[serde(default)]
    rewarded_invites_used: i32,
}

#[derive(Debug, Default, Deserialize)]
struct WireReferralStats {
    #[serde(default)]
    invitee_total: i64,
    #[serde(default)]
    indirect_invitee_total: i64,
    #[serde(default)]
    current_month_rebate_quota: i64,
    #[serde(default)]
    current_month_rebate_usd: f64,
    #[serde(default)]
    current_month_senior_rebate_usd: f64,
    #[serde(default)]
    total_rebate_quota: i64,
    #[serde(default)]
    total_rebate_usd: f64,
    #[serde(default)]
    total_senior_rebate_usd: f64,
}

#[derive(Debug, Default, Deserialize)]
struct WireReferralInvite {
    #[serde(default)]
    invitee_key: String,
    #[serde(default)]
    masked_username: String,
    #[serde(default)]
    registered_at: i64,
    #[serde(default)]
    trial_usd: f64,
    #[serde(default)]
    reward_eligible: bool,
    #[serde(default)]
    ineligible_reason: String,
    #[serde(default)]
    paid: bool,
    #[serde(default)]
    subscription_active: bool,
    #[serde(default)]
    net_rebate_usd: f64,
}

#[derive(Debug, Default, Deserialize)]
struct WireDesktopReferral {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    restricted: bool,
    #[serde(default)]
    code: String,
    #[serde(default)]
    sign_up_path: String,
    #[serde(default)]
    rewards_frozen: bool,
    #[serde(default)]
    inviter_bound: bool,
    #[serde(default)]
    can_claim_late_trial: bool,
    #[serde(default)]
    program: WireReferralProgram,
    #[serde(default)]
    stats: WireReferralStats,
    #[serde(default)]
    invites: Vec<WireReferralInvite>,
    #[serde(default)]
    has_more: bool,
}

impl From<WireDesktopReferral> for DesktopReferral {
    fn from(w: WireDesktopReferral) -> Self {
        Self {
            schema_version: w.schema_version,
            restricted: w.restricted,
            code: w.code,
            sign_up_path: w.sign_up_path,
            rewards_frozen: w.rewards_frozen,
            inviter_bound: w.inviter_bound,
            can_claim_late_trial: w.can_claim_late_trial,
            program: ReferralProgram {
                trial_active: w.program.trial_active,
                trial_usd: w.program.trial_usd,
                rebate_rate_bps: w.program.rebate_rate_bps,
                senior_inviter: w.program.senior_inviter,
                senior_rebate_rate_bps: w.program.senior_rebate_rate_bps,
                available_slots: w.program.available_slots,
                slot_expiring_at: w.program.slot_expiring_at,
                rewarded_invite_limit: w.program.rewarded_invite_limit,
                rewarded_invites_used: w.program.rewarded_invites_used,
            },
            stats: ReferralStats {
                invitee_total: w.stats.invitee_total,
                indirect_invitee_total: w.stats.indirect_invitee_total,
                current_month_rebate_quota: w.stats.current_month_rebate_quota,
                current_month_rebate_usd: w.stats.current_month_rebate_usd,
                current_month_senior_rebate_usd: w.stats.current_month_senior_rebate_usd,
                total_rebate_quota: w.stats.total_rebate_quota,
                total_rebate_usd: w.stats.total_rebate_usd,
                total_senior_rebate_usd: w.stats.total_senior_rebate_usd,
            },
            invites: w
                .invites
                .into_iter()
                .map(|inv| ReferralInvite {
                    invitee_key: inv.invitee_key,
                    masked_username: inv.masked_username,
                    registered_at: inv.registered_at,
                    trial_usd: inv.trial_usd,
                    reward_eligible: inv.reward_eligible,
                    ineligible_reason: inv.ineligible_reason,
                    paid: inv.paid,
                    subscription_active: inv.subscription_active,
                    net_rebate_usd: inv.net_rebate_usd,
                })
                .collect(),
            has_more: w.has_more,
        }
    }
}

// --- Per-account disk cache ---

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountGrowthCache {
    #[serde(default)]
    last_used_unix: u64,
    #[serde(default)]
    days7: Option<GrowthSnapshot>,
    #[serde(default)]
    days30: Option<GrowthSnapshot>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrowthCacheFile {
    #[serde(default)]
    accounts: BTreeMap<String, AccountGrowthCache>,
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn normalize_days(days: u32) -> u32 {
    if days == 30 {
        30
    } else {
        7
    }
}

fn is_loopback_base_url(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    lower.starts_with("http://127.0.0.1")
        || lower.starts_with("http://localhost")
        || lower.starts_with("http://[::1]")
}

fn read_growth_cache_file(paths: &AppPaths) -> GrowthCacheFile {
    let Ok(raw) = std::fs::read_to_string(paths.growth_cache_path()) else {
        return GrowthCacheFile::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_growth_cache_file(paths: &AppPaths, cache: &mut GrowthCacheFile) {
    while cache.accounts.len() > MAX_CACHED_ACCOUNTS {
        let oldest = cache
            .accounts
            .iter()
            .min_by_key(|(_, entry)| entry.last_used_unix)
            .map(|(k, _)| k.clone());
        if let Some(key) = oldest {
            cache.accounts.remove(&key);
        } else {
            break;
        }
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(cache) {
        let _ = write_atomic(&paths.growth_cache_path(), &bytes, true);
    }
}

fn read_cached_snapshot(paths: &AppPaths, account_key: &str, days: u32) -> Option<GrowthSnapshot> {
    let cache = read_growth_cache_file(paths);
    let bucket = cache.accounts.get(account_key)?;
    if normalize_days(days) == 30 {
        bucket.days30.clone()
    } else {
        bucket.days7.clone()
    }
}

fn write_cached_snapshot(paths: &AppPaths, account_key: &str, days: u32, snap: &GrowthSnapshot) {
    let mut cache = read_growth_cache_file(paths);
    let now = unix_now_secs();
    let entry = cache.accounts.entry(account_key.to_string()).or_default();
    entry.last_used_unix = now;
    if normalize_days(days) == 30 {
        entry.days30 = Some(snap.clone());
    } else {
        entry.days7 = Some(snap.clone());
    }
    write_growth_cache_file(paths, &mut cache);
}

fn mark_cached_inviter_bound(paths: &AppPaths, account_key: &str) {
    let mut cache = read_growth_cache_file(paths);
    if let Some(entry) = cache.accounts.get_mut(account_key) {
        if let Some(ref mut d7) = entry.days7 {
            if let Some(ref mut r) = d7.referral {
                r.inviter_bound = true;
            }
        }
        if let Some(ref mut d30) = entry.days30 {
            if let Some(ref mut r) = d30.referral {
                r.inviter_bound = true;
            }
        }
        write_growth_cache_file(paths, &mut cache);
    }
}

/// Remove cached growth buckets for accounts that no longer have any saved or active key.
pub fn prune_orphan_cache_buckets(paths: &AppPaths) {
    let auth = read_switch_auth(paths);
    let mut valid_keys: HashSet<String> = HashSet::new();
    if let Some(id) = auth
        .api_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        valid_keys.insert(id.to_string());
    }
    if let Some(key) = auth
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let pid = key_profile_id(key);
        valid_keys.insert(mask_api_key(key));
        valid_keys.insert(pid.clone());
        if let Some(id) = auth
            .api_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            valid_keys.insert(format!("{id}:{pid}"));
        }
    }
    for saved in &auth.saved_keys {
        valid_keys.insert(saved.id.clone());
        if let Some(id) = saved
            .api_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            valid_keys.insert(id.to_string());
            valid_keys.insert(format!("{id}:{}", saved.id));
        }
        valid_keys.insert(mask_api_key(&saved.api_key));
    }

    let mut cache = read_growth_cache_file(paths);
    let before = cache.accounts.len();
    cache.accounts.retain(|k, _| valid_keys.contains(k));
    if cache.accounts.len() != before {
        write_growth_cache_file(paths, &mut cache);
    }
}

fn resolve_account_key(paths: &AppPaths, api_key: &str) -> String {
    let pid = key_profile_id(api_key);
    match read_main_api_id(paths)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        Some(id) => format!("{id}:{pid}"),
        None => pid,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityState {
    Supported,
    Unsupported,
    Unknown,
}

fn cached_growth_capability(paths: &AppPaths, api_key: &str) -> CapabilityState {
    let Some(cache) = read_balance_cache(paths) else {
        return CapabilityState::Unknown;
    };
    let masked = mask_api_key(api_key);
    if !cache.status.logged_in || cache.status.masked_key.as_deref() != Some(masked.as_str()) {
        return CapabilityState::Unknown;
    }
    if cache.status.growth_supported {
        CapabilityState::Supported
    } else {
        CapabilityState::Unsupported
    }
}

fn cached_enterprise_mode(paths: &AppPaths, api_key: &str) -> Option<bool> {
    let cache = read_balance_cache(paths)?;
    let masked = mask_api_key(api_key);
    if !cache.status.logged_in || cache.status.masked_key.as_deref() != Some(masked.as_str()) {
        return None;
    }
    if cache.status.account_mode.is_none() && cache.status.referral_enabled {
        return None;
    }
    Some(cache.status.is_enterprise_mode())
}

#[derive(Debug)]
enum FetchError {
    Unsupported,
    Unauthorized(String),
    Transient(String),
}

async fn probe_growth_capability(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
) -> Result<(bool, bool), String> {
    let resp = client
        .get(format!("{base_url}/api/desktop/me"))
        .header("Authorization", format!("Bearer {api_key}"))
        .timeout(Duration::from_secs(GROWTH_HTTP_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| format!("探测服务端能力失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("服务端返回状态 {}", resp.status()));
    }
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析服务端响应失败: {e}"))?;
    let usage_v = val
        .pointer("/data/features/usage")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let referral_v = val
        .pointer("/data/features/referral")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let is_enterprise = val
        .pointer("/data/account_mode")
        .or_else(|| val.pointer("/data/features/account_mode"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().eq_ignore_ascii_case("enterprise"))
        .unwrap_or(false)
        || val
            .pointer("/data/features/referral_enabled")
            .and_then(|v| v.as_bool())
            == Some(false);
    Ok((usage_v >= 1 && (referral_v >= 1 || is_enterprise), is_enterprise))
}

async fn fetch_desktop_usage(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    days: u32,
) -> Result<DesktopUsage, FetchError> {
    let resp = client
        .get(format!("{base_url}/api/desktop/usage?days={days}"))
        .header("Authorization", format!("Bearer {api_key}"))
        .timeout(Duration::from_secs(GROWTH_HTTP_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| FetchError::Transient(format!("拉取用量失败: {e}")))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(FetchError::Unsupported);
    }
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(FetchError::Unauthorized(
            "当前密钥不可用，请切换可用密钥".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(FetchError::Transient(format!(
            "拉取用量失败 (HTTP {})",
            status.as_u16()
        )));
    }
    let env: ApiEnvelope<WireDesktopUsage> = resp
        .json()
        .await
        .map_err(|_| FetchError::Unsupported)?;
    if !env.success {
        return Err(FetchError::Transient(
            env.message.unwrap_or_else(|| "拉取用量失败".to_string()),
        ));
    }
    env.data
        .map(DesktopUsage::from)
        .ok_or_else(|| FetchError::Transient("用量响应缺少数据".to_string()))
}

async fn fetch_desktop_referral(
    client: &reqwest::Client,
    base_url: &str,
    api_key: &str,
    limit: u32,
) -> Result<DesktopReferral, FetchError> {
    let resp = client
        .get(format!("{base_url}/api/desktop/referral?limit={limit}"))
        .header("Authorization", format!("Bearer {api_key}"))
        .timeout(Duration::from_secs(GROWTH_HTTP_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| FetchError::Transient(format!("拉取邀请数据失败: {e}")))?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(FetchError::Unsupported);
    }
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return Err(FetchError::Unauthorized(
            "当前密钥不可用，请切换可用密钥".to_string(),
        ));
    }
    if !status.is_success() {
        return Err(FetchError::Transient(format!(
            "拉取邀请数据失败 (HTTP {})",
            status.as_u16()
        )));
    }
    let env: ApiEnvelope<WireDesktopReferral> = resp
        .json()
        .await
        .map_err(|_| FetchError::Unsupported)?;
    if !env.success {
        return Err(FetchError::Transient(
            env.message
                .unwrap_or_else(|| "拉取邀请数据失败".to_string()),
        ));
    }
    env.data
        .map(DesktopReferral::from)
        .ok_or_else(|| FetchError::Transient("邀请响应缺少数据".to_string()))
}

fn stale_fallback(
    cached: Option<GrowthSnapshot>,
    account_key: String,
    err_msg: String,
) -> GrowthSnapshot {
    if let Some(mut prev) = cached {
        prev.stale = true;
        prev.error = Some(err_msg);
        prev
    } else {
        GrowthSnapshot {
            supported: true,
            account_key: Some(account_key),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: true,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: Some(err_msg),
        }
    }
}

fn normalized_mode_from_usage(usage: &DesktopUsage, referral: Option<&DesktopReferral>) -> (String, String, bool) {
    let is_enterprise = usage.account_mode.eq_ignore_ascii_case("enterprise")
        || referral.map(|r| r.restricted).unwrap_or(false);
    let account_mode = if is_enterprise {
        "enterprise".to_string()
    } else {
        "personal".to_string()
    };
    let usage_scope = if is_enterprise || usage.usage_scope.eq_ignore_ascii_case("token") {
        "token".to_string()
    } else {
        "account".to_string()
    };
    (account_mode, usage_scope, is_enterprise)
}

pub async fn get_growth_snapshot_for_paths(
    paths: &AppPaths,
    refresh: bool,
    days: u32,
) -> GrowthSnapshot {
    let days = normalize_days(days);
    let Some(api_key) = read_main_api_key(paths) else {
        return GrowthSnapshot {
            supported: true,
            account_key: None,
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        };
    };

    let account_key = resolve_account_key(paths, &api_key);
    let cached = read_cached_snapshot(paths, &account_key, days);
    let cap = cached_growth_capability(paths, &api_key);
    let mut known_enterprise = cached_enterprise_mode(paths, &api_key);

    if cap == CapabilityState::Unsupported {
        return GrowthSnapshot {
            supported: false,
            account_key: Some(account_key),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        };
    }

    if !refresh {
        if let Some(mut snap) = cached {
            let mode_matches = match known_enterprise {
                Some(ent) => (snap.account_mode.as_deref() == Some("enterprise")) == ent,
                None => true,
            };
            if mode_matches {
                snap.account_key = Some(account_key);
                return snap;
            }
        }
        return GrowthSnapshot {
            supported: true,
            account_key: Some(account_key),
            account_mode: known_enterprise.map(|e| {
                if e {
                    "enterprise".to_string()
                } else {
                    "personal".to_string()
                }
            }),
            usage_scope: known_enterprise.map(|e| {
                if e {
                    "token".to_string()
                } else {
                    "account".to_string()
                }
            }),
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        };
    }

    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    if paths.is_test && !is_loopback_base_url(&base_url) {
        return stale_fallback(
            cached,
            account_key,
            "测试模式下禁止访问外网".to_string(),
        );
    }

    let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
    let client = match build_http_client(bypass) {
        Ok(c) => c,
        Err(e) => return stale_fallback(cached, account_key, e),
    };

    if cap == CapabilityState::Unknown {
        match probe_growth_capability(&client, &base_url, &api_key).await {
            Ok((false, _)) => {
                return GrowthSnapshot {
                    supported: false,
                    account_key: Some(account_key),
                    account_mode: None,
                    usage_scope: None,
                    fetched_at_unix: 0,
                    stale: false,
                    usage: None,
                    referral: None,
                    last_bind_trial_usd: None,
                    error: None,
                };
            }
            Ok((true, probed_enterprise)) => {
                known_enterprise = Some(probed_enterprise);
            }
            Err(e) => return stale_fallback(cached, account_key, e),
        }
    }

    if known_enterprise == Some(true) {
        match fetch_desktop_usage(&client, &base_url, &api_key, days).await {
            Ok(usage) => {
                let (account_mode, usage_scope, is_enterprise) =
                    normalized_mode_from_usage(&usage, None);
                if is_enterprise {
                    let snap = GrowthSnapshot {
                        supported: true,
                        account_key: Some(account_key.clone()),
                        account_mode: Some(account_mode),
                        usage_scope: Some(usage_scope),
                        fetched_at_unix: unix_now_secs(),
                        stale: false,
                        usage: Some(usage),
                        referral: None,
                        last_bind_trial_usd: None,
                        error: None,
                    };
                    write_cached_snapshot(paths, &account_key, days, &snap);
                    return snap;
                }
                // Account switched back to personal on Web; fetch referral now.
                match fetch_desktop_referral(&client, &base_url, &api_key, 10).await {
                    Ok(referral) => {
                        let (account_mode, usage_scope, still_ent) =
                            normalized_mode_from_usage(&usage, Some(&referral));
                        let snap = GrowthSnapshot {
                            supported: true,
                            account_key: Some(account_key.clone()),
                            account_mode: Some(account_mode),
                            usage_scope: Some(usage_scope),
                            fetched_at_unix: unix_now_secs(),
                            stale: false,
                            usage: Some(usage),
                            referral: if still_ent { None } else { Some(referral) },
                            last_bind_trial_usd: None,
                            error: None,
                        };
                        write_cached_snapshot(paths, &account_key, days, &snap);
                        return snap;
                    }
                    Err(FetchError::Unsupported) => {
                        return GrowthSnapshot {
                            supported: false,
                            account_key: Some(account_key),
                            account_mode: None,
                            usage_scope: None,
                            fetched_at_unix: 0,
                            stale: false,
                            usage: None,
                            referral: None,
                            last_bind_trial_usd: None,
                            error: None,
                        };
                    }
                    Err(FetchError::Unauthorized(msg)) => {
                        return GrowthSnapshot {
                            supported: true,
                            account_key: Some(account_key),
                            account_mode: None,
                            usage_scope: None,
                            fetched_at_unix: 0,
                            stale: false,
                            usage: None,
                            referral: None,
                            last_bind_trial_usd: None,
                            error: Some(msg),
                        };
                    }
                    Err(FetchError::Transient(msg)) => {
                        return stale_fallback(cached, account_key, msg);
                    }
                }
            }
            Err(FetchError::Unsupported) => {
                return GrowthSnapshot {
                    supported: false,
                    account_key: Some(account_key),
                    account_mode: None,
                    usage_scope: None,
                    fetched_at_unix: 0,
                    stale: false,
                    usage: None,
                    referral: None,
                    last_bind_trial_usd: None,
                    error: None,
                };
            }
            Err(FetchError::Unauthorized(msg)) => {
                return GrowthSnapshot {
                    supported: true,
                    account_key: Some(account_key),
                    account_mode: None,
                    usage_scope: None,
                    fetched_at_unix: 0,
                    stale: false,
                    usage: None,
                    referral: None,
                    last_bind_trial_usd: None,
                    error: Some(msg),
                };
            }
            Err(FetchError::Transient(msg)) => {
                return stale_fallback(cached, account_key, msg);
            }
        }
    }

    let (usage_res, referral_res) = tokio::join!(
        fetch_desktop_usage(&client, &base_url, &api_key, days),
        fetch_desktop_referral(&client, &base_url, &api_key, 10)
    );

    match (usage_res, referral_res) {
        (Ok(usage), Ok(referral)) => {
            let (account_mode, usage_scope, is_enterprise) =
                normalized_mode_from_usage(&usage, Some(&referral));
            let snap = GrowthSnapshot {
                supported: true,
                account_key: Some(account_key.clone()),
                account_mode: Some(account_mode),
                usage_scope: Some(usage_scope),
                fetched_at_unix: unix_now_secs(),
                stale: false,
                usage: Some(usage),
                referral: if is_enterprise { None } else { Some(referral) },
                last_bind_trial_usd: None,
                error: None,
            };
            write_cached_snapshot(paths, &account_key, days, &snap);
            snap
        }
        (Ok(usage), _) if usage.account_mode.eq_ignore_ascii_case("enterprise") => {
            let snap = GrowthSnapshot {
                supported: true,
                account_key: Some(account_key.clone()),
                account_mode: Some("enterprise".to_string()),
                usage_scope: Some("token".to_string()),
                fetched_at_unix: unix_now_secs(),
                stale: false,
                usage: Some(usage),
                referral: None,
                last_bind_trial_usd: None,
                error: None,
            };
            write_cached_snapshot(paths, &account_key, days, &snap);
            snap
        }
        (Err(FetchError::Unsupported), _) | (_, Err(FetchError::Unsupported)) => GrowthSnapshot {
            supported: false,
            account_key: Some(account_key),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        },
        (Err(FetchError::Unauthorized(msg)), _) | (_, Err(FetchError::Unauthorized(msg))) => {
            GrowthSnapshot {
                supported: true,
                account_key: Some(account_key),
                account_mode: None,
                usage_scope: None,
                fetched_at_unix: 0,
                stale: false,
                usage: None,
                referral: None,
                last_bind_trial_usd: None,
                error: Some(msg),
            }
        }
        (Err(FetchError::Transient(msg)), _) | (_, Err(FetchError::Transient(msg))) => {
            stale_fallback(cached, account_key, msg)
        }
    }
}

pub async fn get_growth_summary_for_paths(paths: &AppPaths) -> GrowthSnapshot {
    let Some(api_key) = read_main_api_key(paths) else {
        return GrowthSnapshot {
            supported: true,
            account_key: None,
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        };
    };

    let account_key = resolve_account_key(paths, &api_key);
    if cached_growth_capability(paths, &api_key) == CapabilityState::Unsupported {
        return GrowthSnapshot {
            supported: false,
            account_key: Some(account_key),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 0,
            stale: false,
            usage: None,
            referral: None,
            last_bind_trial_usd: None,
            error: None,
        };
    }

    let known_enterprise = cached_enterprise_mode(paths, &api_key);
    let now = unix_now_secs();
    if let Some(cached) = read_cached_snapshot(paths, &account_key, 7) {
        let cached_is_ent = cached.account_mode.as_deref() == Some("enterprise");
        let mode_matches = match known_enterprise {
            Some(ent) => cached_is_ent == ent,
            None => true,
        };
        if mode_matches
            && cached.usage.is_some()
            && (cached_is_ent || cached.referral.is_some())
            && now.saturating_sub(cached.fetched_at_unix) < SUMMARY_CACHE_TTL_SECS
        {
            return cached;
        }
    }

    get_growth_snapshot_for_paths(paths, true, 7).await
}

pub async fn bind_referral_inviter_for_paths(
    paths: &AppPaths,
    code: &str,
) -> Result<GrowthSnapshot, String> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err("请输入好友的邀请码或邀请链接".to_string());
    }
    let Some(api_key) = read_main_api_key(paths) else {
        return Err("请先登录 Tako 账号".to_string());
    };
    let account_key = resolve_account_key(paths, &api_key);
    let state = read_switch_state(paths);
    let base_url = state.normalized_base_url();
    if paths.is_test && !is_loopback_base_url(&base_url) {
        return Err("测试模式下禁止访问外网".to_string());
    }
    let bypass = crate::network::resolve_bypass_for_state(paths, &state).await;
    let client = build_http_client(bypass)?;

    let resp = client
        .post(format!("{base_url}/api/desktop/referral/bind-inviter"))
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&serde_json::json!({ "aff_code": trimmed }))
        .timeout(Duration::from_secs(GROWTH_HTTP_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| format!("提交邀请码失败: {e}"))?;

    if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("操作过于频繁，请稍后再试".to_string());
    }
    if resp.status() == reqwest::StatusCode::FORBIDDEN {
        if let Ok(env) = resp.json::<ApiEnvelope<serde_json::Value>>().await {
            if env.error.as_deref() == Some("enterprise_mode_restricted") {
                return Err(env
                    .message
                    .unwrap_or_else(|| "企业模式下不支持通过 API Key 绑定邀请人".to_string()));
            }
        }
        return Err("当前密钥不可用，请切换可用密钥后再试".to_string());
    }
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err("当前密钥不可用，请切换可用密钥后再试".to_string());
    }
    if !resp.status().is_success() {
        return Err(format!("提交邀请码失败 (HTTP {})", resp.status().as_u16()));
    }

    let env: ApiEnvelope<serde_json::Value> = resp
        .json()
        .await
        .map_err(|e| format!("解析服务端响应失败: {e}"))?;

    if !env.success {
        let mapped = match env.error.as_deref() {
            Some("invalid_code") => "邀请码无效或已停用，请核对后再试",
            Some("already_bound") => "当前账号已绑定过邀请人，无法重复绑定",
            Some("self_invite") => "不能填写自己的邀请码",
            Some("invalid_token") => "当前密钥不可用或额度已耗尽，请切换可用密钥后再试",
            _ => env.message.as_deref().unwrap_or("补填邀请码失败"),
        };
        return Err(mapped.to_string());
    }

    let granted_trial_usd = env
        .data
        .as_ref()
        .filter(|d| d.get("trial_granted").and_then(|v| v.as_bool()) == Some(true))
        .and_then(|d| d.get("trial_usd"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0")
        .map(ToString::to_string);

    mark_cached_inviter_bound(paths, &account_key);
    let mut snapshot = get_growth_snapshot_for_paths(paths, true, 7).await;
    snapshot.last_bind_trial_usd = granted_trial_usd;
    Ok(snapshot)
}

fn format_shanghai_filename_stamp(unix_secs: u64) -> String {
    let shanghai = unix_secs.saturating_add(SHANGHAI_OFFSET_SECS);
    let secs_of_day = shanghai % 86400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01).
    let z = (shanghai / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}")
}

pub fn save_share_poster_in_dir(downloads_dir: &Path, png_base64: &str) -> Result<String, String> {
    let trimmed = png_base64.trim();
    let raw_b64 = trimmed
        .strip_prefix("data:image/png;base64,")
        .unwrap_or(trimmed);
    if raw_b64.is_empty() {
        return Err("图片内容为空".to_string());
    }
    // Quick base64 length pre-check to avoid decoding oversized buffers.
    if raw_b64.len() > (MAX_POSTER_BYTES / 3 + 2) * 4 {
        return Err("分享图片超过 8 MiB 上限".to_string());
    }
    let bytes = BASE64_STANDARD
        .decode(raw_b64)
        .map_err(|_| "分享图片 Base64 格式无效".to_string())?;
    if bytes.len() > MAX_POSTER_BYTES {
        return Err("分享图片超过 8 MiB 上限".to_string());
    }
    if bytes.len() < PNG_MAGIC.len() || bytes[..PNG_MAGIC.len()] != PNG_MAGIC {
        return Err("只允许保存合法的 PNG 图片".to_string());
    }

    std::fs::create_dir_all(downloads_dir)
        .map_err(|e| format!("无法创建下载目录 {}: {e}", downloads_dir.display()))?;

    let stamp = format_shanghai_filename_stamp(unix_now_secs());
    let mut target = downloads_dir.join(format!("tako-share-{stamp}.png"));
    let mut suffix = 1u32;
    while target.exists() {
        target = downloads_dir.join(format!("tako-share-{stamp}-{suffix}.png"));
        suffix = suffix.saturating_add(1);
    }

    write_atomic(&target, &bytes, false)?;
    Ok(target.to_string_lossy().to_string())
}

pub fn save_share_poster(png_base64: &str) -> Result<String, String> {
    let downloads_dir = dirs::download_dir().ok_or_else(|| "无法定位系统下载目录".to_string())?;
    save_share_poster_in_dir(&downloads_dir, png_base64)
}

pub fn validate_reveal_path_in_dir(downloads_dir: &Path, path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("路径不能为空".to_string());
    }
    let canon_downloads = std::fs::canonicalize(downloads_dir)
        .map_err(|e| format!("无法访问下载目录: {e}"))?;
    let canon_target = std::fs::canonicalize(Path::new(trimmed))
        .map_err(|e| format!("目标文件不存在或无法访问: {e}"))?;
    if !canon_target.starts_with(&canon_downloads) {
        return Err("只允许打开下载目录内的文件".to_string());
    }
    Ok(canon_target)
}

pub fn reveal_path(path: &str) -> Result<(), String> {
    let downloads_dir = dirs::download_dir().ok_or_else(|| "无法定位系统下载目录".to_string())?;
    let canon_target = validate_reveal_path_in_dir(&downloads_dir, path)?;
    let dir_to_open = if canon_target.is_dir() {
        canon_target
    } else {
        canon_target
            .parent()
            .ok_or_else(|| "无法解析父目录".to_string())?
            .to_path_buf()
    };
    open_external_url(&dir_to_open.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{write_balance_cache, AccountStatus, BalanceCache};
    use crate::config::{save_switch_auth, save_switch_state, SwitchState};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_server(
        handler: impl Fn(String) -> (u16, String) + Send + Sync + 'static,
    ) -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let count_bg = Arc::clone(&count);
        let handler = Arc::new(handler);

        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = Arc::clone(&handler);
                let count_inner = Arc::clone(&count_bg);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    count_inner.fetch_add(1, Ordering::SeqCst);
                    let (status, body) = handler(path);
                    let reason = if status == 200 { "OK" } else { "ERR" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}"), count, handle)
    }

    fn setup_test_paths(base_url: &str, api_key: &str, api_id: &str) -> (tempfile::TempDir, AppPaths) {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let mut st = SwitchState::default_for(&paths);
        st.base_url = base_url.to_string();
        save_switch_state(&paths, &st).unwrap();
        save_switch_auth(&paths, Some(api_key), Some(api_id), Some("oauth")).unwrap();
        (tmp, paths)
    }

    fn sample_usage_json() -> String {
        serde_json::json!({
            "success": true,
            "data": {
                "schema_version": 1,
                "generated_at": 1764565200,
                "quota_per_unit": 500000,
                "account": {
                    "remain_quota": 6170000,
                    "used_quota": 44050000,
                    "remain_usd": 12.34,
                    "used_usd": 88.10,
                    "plan_name": "Pro"
                },
                "windows": [],
                "main_quota": null,
                "range": { "days": 7, "start": 1764000000, "end": 1764565200, "day_bucket": "Asia/Shanghai" },
                "today_consume_usd": 0.84,
                "daily": [{ "date": "2026-12-01", "consume_usd": 0.84, "credit_usd": 0.0 }],
                "summary": { "total_consume_usd": 5.12, "requests": 128 },
                "top_models": [{ "model": "claude-sonnet-5-5", "requests": 90, "prompt_tokens": 1000, "completion_tokens": 500, "cost_usd": 3.5, "share": 0.68 }],
                "top_models_truncated": false
            }
        })
        .to_string()
    }

    fn sample_referral_json(code: &str) -> String {
        serde_json::json!({
            "success": true,
            "data": {
                "schema_version": 1,
                "code": code,
                "sign_up_path": "/sign-up?aff=",
                "rewards_frozen": false,
                "inviter_bound": false,
                "program": {
                    "trial_active": true,
                    "trial_usd": "5",
                    "rebate_rate_bps": 500,
                    "available_slots": 2,
                    "slot_expiring_at": 1765180800,
                    "rewarded_invite_limit": 0,
                    "rewarded_invites_used": 0
                },
                "stats": {
                    "invitee_total": 3,
                    "current_month_rebate_quota": 600000,
                    "current_month_rebate_usd": 1.2,
                    "total_rebate_quota": 2400000,
                    "total_rebate_usd": 4.8
                },
                "invites": [],
                "has_more": false
            }
        })
        .to_string()
    }

    #[tokio::test]
    async fn r1_skips_growth_requests_when_features_missing() {
        let growth_hits = Arc::new(AtomicUsize::new(0));
        let hits_bg = Arc::clone(&growth_hits);
        let (url, _, handle) = spawn_mock_server(move |path| {
            if path.starts_with("/api/desktop/me") {
                return (
                    200,
                    r#"{"success":true,"data":{"user":{"id":"1","name":"Alice"},"quota":{"remain":100,"used":0}}}"#.to_string(),
                );
            }
            hits_bg.fetch_add(1, Ordering::SeqCst);
            (404, r#"{"success":false}"#.to_string())
        })
        .await;

        let (_tmp, paths) = setup_test_paths(&url, "cr_test_key_r1_123456", "1");
        let snap = get_growth_snapshot_for_paths(&paths, true, 7).await;
        assert!(!snap.supported);
        assert_eq!(growth_hits.load(Ordering::SeqCst), 0);
        handle.abort();
    }

    #[tokio::test]
    async fn r2_returns_stale_cache_on_network_failure() {
        let (url, _, handle) = spawn_mock_server(move |path| {
            if path.starts_with("/api/desktop/me") {
                return (
                    200,
                    r#"{"success":true,"data":{"features":{"usage":1,"referral":1}}}"#.to_string(),
                );
            }
            if path.starts_with("/api/desktop/usage") {
                return (200, sample_usage_json());
            }
            (200, sample_referral_json("CODE_R2_12345678901234"))
        })
        .await;

        let (_tmp, paths) = setup_test_paths(&url, "cr_test_key_r2_123456", "2");
        let live = get_growth_snapshot_for_paths(&paths, true, 7).await;
        assert!(live.supported);
        assert!(!live.stale);
        assert_eq!(
            live.referral.as_ref().map(|r| r.code.as_str()),
            Some("CODE_R2_12345678901234")
        );

        // Shut down mock server & seed cached capability=true so we hit network failure
        handle.abort();
        let mut st = read_switch_state(&paths);
        st.base_url = "http://127.0.0.1:1".to_string();
        save_switch_state(&paths, &st).unwrap();
        write_balance_cache(
            &paths,
            &AccountStatus {
                logged_in: true,
                base_url: st.base_url,
                masked_key: Some(mask_api_key("cr_test_key_r2_123456")),
                user_name: Some("Alice".to_string()),
                key_name: None,
                active_key_id: None,
                active_key_alias: None,
                display_label: None,
                saved_keys: Vec::new(),
                plan_name: None,
                wallet_remain: None,
                wallet_used: None,
                wallet_remain_usd: None,
                wallet_used_usd: None,
                quota: None,
                growth_supported: true,
                account_mode: None,
                usage_scope: None,
                referral_enabled: true,
                token_quota: None,
                error: None,
            },
        );

        let fallback = get_growth_snapshot_for_paths(&paths, true, 7).await;
        assert!(fallback.stale);
        assert!(fallback.error.is_some());
        assert_eq!(
            fallback.referral.as_ref().map(|r| r.code.as_str()),
            Some("CODE_R2_12345678901234")
        );
    }

    #[test]
    fn r3_account_cache_buckets_are_isolated() {
        let tmp = tempfile::TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());

        let snap_a = GrowthSnapshot {
            supported: true,
            account_key: Some("101".to_string()),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 1000,
            stale: false,
            usage: None,
            referral: Some(DesktopReferral {
                code: "CODE_ACCOUNT_A".to_string(),
                ..Default::default()
            }),
            last_bind_trial_usd: None,
            error: None,
        };
        let snap_b = GrowthSnapshot {
            supported: true,
            account_key: Some("202".to_string()),
            account_mode: None,
            usage_scope: None,
            fetched_at_unix: 2000,
            stale: false,
            usage: None,
            referral: Some(DesktopReferral {
                code: "CODE_ACCOUNT_B".to_string(),
                ..Default::default()
            }),
            last_bind_trial_usd: None,
            error: None,
        };

        write_cached_snapshot(&paths, "101", 7, &snap_a);
        write_cached_snapshot(&paths, "202", 7, &snap_b);

        assert_eq!(
            read_cached_snapshot(&paths, "101", 7)
                .and_then(|s| s.referral)
                .map(|r| r.code),
            Some("CODE_ACCOUNT_A".to_string())
        );
        assert_eq!(
            read_cached_snapshot(&paths, "202", 7)
                .and_then(|s| s.referral)
                .map(|r| r.code),
            Some("CODE_ACCOUNT_B".to_string())
        );
    }

    #[test]
    fn r4_save_share_poster_validates_png_magic_and_size() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dl = tmp.path().join("Downloads");

        // Reject non-PNG
        let not_png = BASE64_STANDARD.encode(b"hello world not a png");
        assert!(save_share_poster_in_dir(&dl, &not_png).is_err());

        // Reject > 8 MiB
        let mut huge = Vec::with_capacity(MAX_POSTER_BYTES + 16);
        huge.extend_from_slice(&PNG_MAGIC);
        huge.resize(MAX_POSTER_BYTES + 1, 0);
        let huge_b64 = BASE64_STANDARD.encode(&huge);
        assert!(save_share_poster_in_dir(&dl, &huge_b64).is_err());

        // Accept valid PNG with data URL prefix
        let mut valid = Vec::from(PNG_MAGIC);
        valid.extend_from_slice(&[0u8; 16]);
        let valid_b64 = format!("data:image/png;base64,{}", BASE64_STANDARD.encode(&valid));
        let saved = save_share_poster_in_dir(&dl, &valid_b64).unwrap();
        assert!(Path::new(&saved).exists());
        assert_eq!(std::fs::read(&saved).unwrap(), valid);
    }

    #[test]
    fn r5_reveal_path_rejects_paths_outside_downloads() {
        let tmp = tempfile::TempDir::new().unwrap();
        let dl = tmp.path().join("Downloads");
        let outside = tmp.path().join("secret.txt");
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(&outside, "nope").unwrap();
        let inside = dl.join("ok.png");
        std::fs::write(&inside, PNG_MAGIC).unwrap();

        assert!(validate_reveal_path_in_dir(&dl, &outside.to_string_lossy()).is_err());
        let traversal = dl.join("..").join("secret.txt");
        assert!(validate_reveal_path_in_dir(&dl, &traversal.to_string_lossy()).is_err());
        assert!(validate_reveal_path_in_dir(&dl, &inside.to_string_lossy()).is_ok());
    }

    #[test]
    fn r6_legacy_balance_cache_deserializes_without_growth_supported() {
        let legacy_json = r#"{
            "cachedAtUnix": 1700000000,
            "status": {
                "loggedIn": true,
                "baseUrl": "https://tako.shiroha.tech",
                "maskedKey": "cr_1234…abcd",
                "userName": "Alice",
                "planName": "Pro",
                "walletRemain": 500000,
                "walletUsed": 100000,
                "quota": null,
                "error": null
            }
        }"#;
        let parsed: BalanceCache = serde_json::from_str(legacy_json).unwrap();
        assert!(parsed.status.logged_in);
        assert!(!parsed.status.growth_supported);
        assert!(parsed.status.referral_enabled);
        assert!(!parsed.status.is_enterprise_mode());
    }

    #[tokio::test]
    async fn r7_enterprise_mode_skips_referral_and_isolates_same_user_keys() {
        let referral_hits = Arc::new(AtomicUsize::new(0));
        let referral_hits_srv = Arc::clone(&referral_hits);
        let usage_hits = Arc::new(AtomicUsize::new(0));
        let usage_hits_srv = Arc::clone(&usage_hits);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let referral_hits = Arc::clone(&referral_hits_srv);
                let usage_hits = Arc::clone(&usage_hits_srv);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    let is_key_b = req.contains("Bearer cr_ent_key_b_999999");

                    let (status, body) = if path.starts_with("/api/desktop/me") {
                        (
                            200,
                            serde_json::json!({
                                "success": true,
                                "data": {
                                    "account_mode": "enterprise",
                                    "usage_scope": "token",
                                    "features": {
                                        "usage": 1,
                                        "referral": 1,
                                        "referral_enabled": false,
                                        "account_mode": "enterprise"
                                    }
                                }
                            })
                            .to_string(),
                        )
                    } else if path.starts_with("/api/desktop/usage") {
                        usage_hits.fetch_add(1, Ordering::SeqCst);
                        let today = if is_key_b { 7.77 } else { 1.25 };
                        let token_id = if is_key_b { 202 } else { 101 };
                        let token_name = if is_key_b { "研发B" } else { "研发A" };
                        (
                            200,
                            serde_json::json!({
                                "success": true,
                                "data": {
                                    "schema_version": 1,
                                    "account_mode": "enterprise",
                                    "usage_scope": "token",
                                    "generated_at": 1764565200,
                                    "quota_per_unit": 500000,
                                    "account": {
                                        "remain_quota": 5000000,
                                        "used_quota": 1250000,
                                        "remain_usd": 10.0,
                                        "used_usd": 2.5,
                                        "plan_name": ""
                                    },
                                    "token": {
                                        "id": token_id,
                                        "name": token_name,
                                        "unlimited_quota": false,
                                        "remain_quota": 5000000,
                                        "used_quota": 1250000,
                                        "remain_usd": 10.0,
                                        "used_usd": 2.5,
                                        "expired_time": 0
                                    },
                                    "windows": [],
                                    "main_quota": null,
                                    "range": { "days": 7, "start": 1764000000, "end": 1764565200, "day_bucket": "Asia/Shanghai" },
                                    "today_consume_usd": today,
                                    "daily": [{ "date": "2026-12-01", "consume_usd": today, "credit_usd": 0.0 }],
                                    "summary": { "total_consume_usd": today, "requests": 10 },
                                    "top_models": [],
                                    "top_models_truncated": false
                                }
                            })
                            .to_string(),
                        )
                    } else if path.starts_with("/api/desktop/referral") {
                        referral_hits.fetch_add(1, Ordering::SeqCst);
                        (200, r#"{"success":true,"data":{"restricted":true}}"#.to_string())
                    } else {
                        (404, r#"{"success":false}"#.to_string())
                    };

                    let reason = if status == 200 { "OK" } else { "ERR" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        let url = format!("http://{addr}");
        let (_tmp, paths) = setup_test_paths(&url, "cr_ent_key_a_111111", "42");

        let snap_a = get_growth_snapshot_for_paths(&paths, true, 7).await;
        assert!(snap_a.supported);
        assert_eq!(snap_a.account_mode.as_deref(), Some("enterprise"));
        assert_eq!(snap_a.usage_scope.as_deref(), Some("token"));
        assert!(snap_a.referral.is_none());
        assert_eq!(
            snap_a.usage.as_ref().map(|u| u.today_consume_usd),
            Some(1.25)
        );
        assert_eq!(
            referral_hits.load(Ordering::SeqCst),
            0,
            "enterprise mode must not request /api/desktop/referral"
        );

        // Summary call within TTL must hit cache even when referral is None
        let hits_before_summary = usage_hits.load(Ordering::SeqCst);
        let summary_a = get_growth_summary_for_paths(&paths).await;
        assert_eq!(usage_hits.load(Ordering::SeqCst), hits_before_summary);
        assert_eq!(
            summary_a.usage.as_ref().map(|u| u.today_consume_usd),
            Some(1.25)
        );

        // Switch to another key under the SAME enterprise user id "42": cache must stay isolated!
        save_switch_auth(&paths, Some("cr_ent_key_b_999999"), Some("42"), Some("manual")).unwrap();
        let cached_b = get_growth_snapshot_for_paths(&paths, false, 7).await;
        assert!(
            cached_b.usage.is_none(),
            "different key under same user_id must not read previous key's cached usage"
        );
        let live_b = get_growth_snapshot_for_paths(&paths, true, 7).await;
        assert_eq!(
            live_b.usage.as_ref().map(|u| u.today_consume_usd),
            Some(7.77)
        );
        assert_ne!(snap_a.account_key, live_b.account_key);

        handle.abort();
    }

    #[tokio::test]
    async fn r8_bind_inviter_surfaces_enterprise_mode_restricted_message() {
        let (url, _, handle) = spawn_mock_server(move |path| {
            if path.starts_with("/api/desktop/referral/bind-inviter") {
                return (
                    403,
                    r#"{"success":false,"error":"enterprise_mode_restricted","message":"企业模式下不支持通过 API Key 绑定邀请人"}"#
                        .to_string(),
                );
            }
            (404, r#"{"success":false}"#.to_string())
        })
        .await;

        let (_tmp, paths) = setup_test_paths(&url, "cr_ent_bind_test_1234", "42");
        let err = bind_referral_inviter_for_paths(&paths, "FRIEND123")
            .await
            .unwrap_err();
        assert_eq!(err, "企业模式下不支持通过 API Key 绑定邀请人");
        handle.abort();
    }
}
