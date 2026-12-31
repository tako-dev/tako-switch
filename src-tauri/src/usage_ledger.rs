//! Zero-content SQLite ring-buffer usage ledger & local Mode-B quota computation engine.

use crate::config::AppPaths;
use crate::plan_types::{BudgetWindowKind, UsageEventRecord};
use crate::plans::PlanQuotaStatus;
use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{mpsc::{self, SyncSender}, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_LEDGER_BYTES: u64 = 18 * 1024 * 1024;
pub const MAX_LEDGER_ROWS: i64 = 50_000;
const MAX_LABEL_CHARS: usize = 128;
const ASYNC_QUEUE_CAP: usize = 2048;

pub fn ledger_db_path(paths: &AppPaths) -> PathBuf {
    paths.switch_dir().join("usage_ledger.sqlite")
}

fn now_epoch_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
fn u64_col(r: &Row<'_>, idx: usize) -> rusqlite::Result<u64> { Ok(r.get::<_, i64>(idx)?.max(0) as u64) }
fn opt_f64_to_u64(v: Option<f64>) -> Option<u64> { v.filter(|x| x.is_finite() && *x >= 0.0).map(|x| x.round() as u64) }
fn clamp_i64(v: u64) -> i64 { v.min(i64::MAX as u64) as i64 }

#[cfg(unix)]
fn enforce_db_permissions(db_path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(db_path) {
        let mut perms = meta.permissions();
        if perms.mode() & 0o777 != 0o600 {
            perms.set_mode(0o600);
            let _ = fs::set_permissions(db_path, perms);
        }
    }
}
#[cfg(not(unix))]
fn enforce_db_permissions(_db_path: &Path) {}

fn quarantine_corrupt_db(db_path: &Path) {
    let ts = now_epoch_ms().max(0);
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let bak = parent.join(format!("usage_ledger.corrupt.{ts}.bak"));
    if db_path.exists() { let _ = fs::rename(db_path, &bak); }
    for sfx in ["-wal", "-shm"] {
        let src = PathBuf::from(format!("{}{sfx}", db_path.display()));
        if src.exists() {
            let dst = PathBuf::from(format!("{}{sfx}", bak.display()));
            let _ = fs::rename(&src, &dst);
        }
    }
}

fn open_and_init_fresh(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建账本目录 {} 失败: {e}", parent.display()))?;
    }
    let conn = Connection::open(db_path).map_err(|e| format!("打开用量账本 {} 失败: {e}", db_path.display()))?;
    conn.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         CREATE TABLE IF NOT EXISTS usage_events (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             ts_ms INTEGER NOT NULL,
             client_id TEXT NOT NULL,
             plan_id TEXT NOT NULL,
             plan_name TEXT NOT NULL,
             model TEXT NOT NULL,
             input_tokens INTEGER NOT NULL,
             output_tokens INTEGER NOT NULL,
             cache_read_tokens INTEGER NOT NULL,
             cache_write_tokens INTEGER NOT NULL,
             ttft_ms INTEGER,
             duration_ms INTEGER NOT NULL,
             status_code INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_usage_events_ts ON usage_events (ts_ms DESC);
         CREATE INDEX IF NOT EXISTS idx_usage_events_plan_ts ON usage_events (plan_id, ts_ms DESC);
         CREATE INDEX IF NOT EXISTS idx_usage_events_client_ts ON usage_events (client_id, ts_ms DESC);",
    ).map_err(|e| format!("初始化用量账本表结构失败: {e}"))?;
    enforce_db_permissions(db_path);
    Ok(conn)
}

fn init_conn_at(db_path: &Path) -> Result<Connection, String> {
    match open_and_init_fresh(db_path) {
        Ok(c) => Ok(c),
        Err(_) => {
            quarantine_corrupt_db(db_path);
            open_and_init_fresh(db_path)
        }
    }
}

fn init_conn(paths: &AppPaths) -> Result<Connection, String> {
    init_conn_at(&ledger_db_path(paths))
}

fn sanitize_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("bearer ") || lower.contains("sk-") { return "[redacted]".to_string(); }
    trimmed.chars().take(MAX_LABEL_CHARS).collect()
}

fn db_size_bytes(conn: &Connection) -> Result<u64, String> {
    let pages: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0)).map_err(|e| format!("读取 page_count 失败: {e}"))?;
    let psize: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0)).map_err(|e| format!("读取 page_size 失败: {e}"))?;
    Ok((pages.max(0) as u64).saturating_mul(psize.max(0) as u64))
}

fn enforce_ring_buffer_cap(conn: &Connection, max_rows: i64, max_bytes: u64) -> Result<usize, String> {
    let mut total_deleted = 0usize;
    for _ in 0..16 {
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM usage_events", [], |r| r.get(0))
            .map_err(|e| format!("统计账本行数失败: {e}"))?;
        let bytes = db_size_bytes(conn)?;
        if count <= 0 || (count <= max_rows && bytes <= max_bytes) { break; }
        let ten_pct = ((count as f64) * 0.10).ceil() as i64;
        let to_delete = ten_pct.max((count - max_rows).max(0)).max(1).min(count);
        let deleted = conn.execute(
            "DELETE FROM usage_events WHERE id IN (SELECT id FROM usage_events ORDER BY ts_ms ASC, id ASC LIMIT ?1)",
            params![to_delete],
        ).map_err(|e| format!("环形淘汰旧用量记录失败: {e}"))?;
        let _ = conn.execute_batch("PRAGMA incremental_vacuum(256);");
        total_deleted += deleted;
        if deleted == 0 { break; }
    }
    Ok(total_deleted)
}

fn writer_queue() -> &'static SyncSender<(PathBuf, UsageEventRecord)> {
    static TX: OnceLock<SyncSender<(PathBuf, UsageEventRecord)>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<(PathBuf, UsageEventRecord)>(ASYNC_QUEUE_CAP);
        let _ = std::thread::Builder::new().name("usage-ledger-writer".into()).spawn(move || {
            let mut cached: Option<(PathBuf, Connection)> = None;
            while let Ok((db_path, ev)) = rx.recv() {
                let reuse = cached.as_ref().is_some_and(|(p, _)| *p == db_path) && db_path.exists();
                if !reuse { cached = init_conn_at(&db_path).ok().map(|c| (db_path.clone(), c)); }
                let failed = match cached.as_ref() {
                    Some((_, c)) => insert_event_with_cap(c, &ev, MAX_LEDGER_ROWS, MAX_LEDGER_BYTES).is_err(),
                    None => true,
                };
                if failed {
                    cached = None;
                    if let Ok(c) = init_conn_at(&db_path) {
                        let _ = insert_event_with_cap(&c, &ev, MAX_LEDGER_ROWS, MAX_LEDGER_BYTES);
                        cached = Some((db_path, c));
                    }
                }
            }
        });
        tx
    })
}

/// Non-blocking O(1) enqueue safe inside Tokio `Stream::poll_next` and `Drop`.
pub fn enqueue_usage_event(paths: &AppPaths, ev: UsageEventRecord) {
    let _ = writer_queue().try_send((ledger_db_path(paths), ev));
}

pub fn record_usage_event(paths: &AppPaths, ev: &UsageEventRecord) -> Result<(), String> {
    let conn = init_conn(paths)?;
    insert_event_with_cap(&conn, ev, MAX_LEDGER_ROWS, MAX_LEDGER_BYTES)
}

fn insert_event_with_cap(conn: &Connection, ev: &UsageEventRecord, max_rows: i64, max_bytes: u64) -> Result<(), String> {
    let ts_ms = if ev.ts_ms > 0 { ev.ts_ms } else { now_epoch_ms() };
    conn.execute(
        "INSERT INTO usage_events (ts_ms, client_id, plan_id, plan_name, model,
            input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
            ttft_ms, duration_ms, status_code)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            ts_ms, sanitize_label(&ev.client_id), sanitize_label(&ev.plan_id),
            sanitize_label(&ev.plan_name), sanitize_label(&ev.model),
            clamp_i64(ev.input_tokens), clamp_i64(ev.output_tokens),
            clamp_i64(ev.cache_read_tokens), clamp_i64(ev.cache_write_tokens),
            ev.ttft_ms.map(clamp_i64), clamp_i64(ev.duration_ms), ev.status_code as i64,
        ],
    ).map_err(|e| format!("写入用量记录失败: {e}"))?;
    let _ = enforce_ring_buffer_cap(conn, max_rows, max_bytes)?;
    Ok(())
}

fn verify_conn_integrity(conn: &Connection) -> Result<(), String> {
    let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))
        .map_err(|e| format!("账本完整性校验失败: {e}"))?;
    if !check.eq_ignore_ascii_case("ok") { return Err(format!("账本 quick_check 异常: {check}")); }
    let mut stmt = conn.prepare("PRAGMA table_info(usage_events)").map_err(|e| format!("读取表结构失败: {e}"))?;
    let cols: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| format!("遍历表字段失败: {e}"))?.filter_map(Result::ok).collect();
    for forbidden in ["prompt", "content", "body", "response", "messages", "error_text"] {
        if cols.iter().any(|c| c.eq_ignore_ascii_case(forbidden)) {
            return Err(format!("检测到违规内容列: {forbidden}"));
        }
    }
    for required in ["ts_ms", "client_id", "plan_id", "model", "input_tokens", "output_tokens"] {
        if !cols.iter().any(|c| c == required) { return Err(format!("缺少必要列: {required}")); }
    }
    Ok(())
}

pub fn self_check(paths: &AppPaths) -> Result<(), String> {
    let db_path = ledger_db_path(paths);
    match init_conn_at(&db_path).and_then(|c| verify_conn_integrity(&c)) {
        Ok(()) => Ok(()),
        Err(_) => {
            quarantine_corrupt_db(&db_path);
            let conn = open_and_init_fresh(&db_path)?;
            verify_conn_integrity(&conn)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanUsageBreakdown {
    pub plan_id: String, pub plan_name: String, pub requests: u64, pub success_requests: u64,
    pub input_tokens: u64, pub output_tokens: u64, pub cache_read_tokens: u64,
    pub cache_write_tokens: u64, pub avg_ttft_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientUsageBreakdown {
    pub client_id: String, pub requests: u64, pub success_requests: u64,
    pub input_tokens: u64, pub output_tokens: u64, pub cache_read_tokens: u64,
    pub cache_write_tokens: u64, pub avg_ttft_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTimeBucket {
    #[serde(rename = "bucketTsMs")]
    pub bucket_start_ms: i64, pub label: String, pub requests: u64,
    pub input_tokens: u64, pub output_tokens: u64, pub cache_read_tokens: u64, pub cache_write_tokens: u64,
}

fn format_bucket_label(bucket_ms: i64, window_hours: u32) -> String {
    let secs = (bucket_ms / 1000).max(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    if window_hours <= 24 { return format!("{:02}:00", rem / 3_600); }
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{month:02}-{day:02}")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerSummary {
    pub window_hours: u32, pub total_requests: u64, pub success_requests: u64,
    pub input_tokens: u64, pub output_tokens: u64, pub cache_read_tokens: u64,
    pub cache_write_tokens: u64, pub avg_ttft_ms: Option<u64>,
    pub by_plan: Vec<PlanUsageBreakdown>, pub by_client: Vec<ClientUsageBreakdown>, pub series: Vec<UsageTimeBucket>,
}

pub fn query_usage_summary(
    paths: &AppPaths, window_hours: u32, plan_filter: Option<&str>, client_filter: Option<&str>,
) -> Result<LedgerSummary, String> {
    let conn = init_conn(paths)?;
    let hours = window_hours.max(1);
    let cutoff_ms = now_epoch_ms().saturating_sub((hours as i64) * 3_600_000);
    let pf = plan_filter.map(str::trim).filter(|s| !s.is_empty());
    let cf = client_filter.map(str::trim).filter(|s| !s.is_empty());

    let (total_req, ok_req, in_tok, out_tok, cr_tok, cw_tok, avg_ttft) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status_code>=200 AND status_code<400 THEN 1 ELSE 0 END),0),
                COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0), AVG(ttft_ms)
         FROM usage_events WHERE ts_ms>=?1 AND (?2 IS NULL OR plan_id=?2) AND (?3 IS NULL OR client_id=?3)",
        params![cutoff_ms, pf, cf],
        |r| Ok((u64_col(r,0)?, u64_col(r,1)?, u64_col(r,2)?, u64_col(r,3)?, u64_col(r,4)?, u64_col(r,5)?, opt_f64_to_u64(r.get(6)?))),
    ).map_err(|e| format!("查询用量汇总失败: {e}"))?;

    let mut ps = conn.prepare(
        "SELECT plan_id, MAX(plan_name), COUNT(*),
                COALESCE(SUM(CASE WHEN status_code>=200 AND status_code<400 THEN 1 ELSE 0 END),0),
                COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0), AVG(ttft_ms)
         FROM usage_events WHERE ts_ms>=?1 AND (?2 IS NULL OR plan_id=?2) AND (?3 IS NULL OR client_id=?3)
         GROUP BY plan_id ORDER BY SUM(input_tokens + output_tokens) DESC",
    ).map_err(|e| format!("准备套餐分组查询失败: {e}"))?;
    let by_plan = ps.query_map(params![cutoff_ms, pf, cf], |r| Ok(PlanUsageBreakdown {
        plan_id: r.get(0)?, plan_name: r.get(1)?, requests: u64_col(r,2)?, success_requests: u64_col(r,3)?,
        input_tokens: u64_col(r,4)?, output_tokens: u64_col(r,5)?, cache_read_tokens: u64_col(r,6)?,
        cache_write_tokens: u64_col(r,7)?, avg_ttft_ms: opt_f64_to_u64(r.get(8)?),
    })).map_err(|e| format!("执行套餐分组查询失败: {e}"))?.filter_map(Result::ok).collect();

    let mut cs = conn.prepare(
        "SELECT client_id, COUNT(*),
                COALESCE(SUM(CASE WHEN status_code>=200 AND status_code<400 THEN 1 ELSE 0 END),0),
                COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0),
                COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0), AVG(ttft_ms)
         FROM usage_events WHERE ts_ms>=?1 AND (?2 IS NULL OR plan_id=?2) AND (?3 IS NULL OR client_id=?3)
         GROUP BY client_id ORDER BY COUNT(*) DESC",
    ).map_err(|e| format!("准备客户端分组查询失败: {e}"))?;
    let by_client = cs.query_map(params![cutoff_ms, pf, cf], |r| Ok(ClientUsageBreakdown {
        client_id: r.get(0)?, requests: u64_col(r,1)?, success_requests: u64_col(r,2)?,
        input_tokens: u64_col(r,3)?, output_tokens: u64_col(r,4)?, cache_read_tokens: u64_col(r,5)?,
        cache_write_tokens: u64_col(r,6)?, avg_ttft_ms: opt_f64_to_u64(r.get(7)?),
    })).map_err(|e| format!("执行客户端分组查询失败: {e}"))?.filter_map(Result::ok).collect();

    let bucket_ms: i64 = if hours <= 24 { 3_600_000 } else if hours <= 168 { 6 * 3_600_000 } else { 24 * 3_600_000 };
    let mut ss = conn.prepare(
        "SELECT (ts_ms / ?4) * ?4 AS bucket, COUNT(*), COALESCE(SUM(input_tokens),0),
                COALESCE(SUM(output_tokens),0), COALESCE(SUM(cache_read_tokens),0), COALESCE(SUM(cache_write_tokens),0)
         FROM usage_events WHERE ts_ms>=?1 AND (?2 IS NULL OR plan_id=?2) AND (?3 IS NULL OR client_id=?3)
         GROUP BY bucket ORDER BY bucket ASC",
    ).map_err(|e| format!("准备时序查询失败: {e}"))?;
    let series = ss.query_map(params![cutoff_ms, pf, cf, bucket_ms], |r| {
        let b_ms: i64 = r.get(0)?;
        Ok(UsageTimeBucket {
            bucket_start_ms: b_ms, label: format_bucket_label(b_ms, hours), requests: u64_col(r, 1)?,
            input_tokens: u64_col(r, 2)?, output_tokens: u64_col(r, 3)?,
            cache_read_tokens: u64_col(r, 4)?, cache_write_tokens: u64_col(r, 5)?,
        })
    }).map_err(|e| format!("执行时序查询失败: {e}"))?.filter_map(Result::ok).collect();

    Ok(LedgerSummary {
        window_hours: hours, total_requests: total_req, success_requests: ok_req,
        input_tokens: in_tok, output_tokens: out_tok, cache_read_tokens: cr_tok,
        cache_write_tokens: cw_tok, avg_ttft_ms: avg_ttft, by_plan, by_client, series,
    })
}

pub fn query_recent_events(
    paths: &AppPaths, limit: usize, offset: usize, plan_filter: Option<&str>, client_filter: Option<&str>,
) -> Result<Vec<UsageEventRecord>, String> {
    let conn = init_conn(paths)?;
    let (lim, off) = (limit.clamp(1, 500) as i64, offset.min(100_000) as i64);
    let pf = plan_filter.map(str::trim).filter(|s| !s.is_empty());
    let cf = client_filter.map(str::trim).filter(|s| !s.is_empty());
    let mut stmt = conn.prepare(
        "SELECT ts_ms, client_id, plan_id, plan_name, model,
                input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                ttft_ms, duration_ms, status_code
         FROM usage_events WHERE (?1 IS NULL OR plan_id=?1) AND (?2 IS NULL OR client_id=?2)
         ORDER BY ts_ms DESC, id DESC LIMIT ?3 OFFSET ?4",
    ).map_err(|e| format!("准备明细查询失败: {e}"))?;
    let rows = stmt.query_map(params![pf, cf, lim, off], |r| Ok(UsageEventRecord {
        ts_ms: r.get(0)?, client_id: r.get(1)?, plan_id: r.get(2)?, plan_name: r.get(3)?, model: r.get(4)?,
        input_tokens: u64_col(r,5)?, output_tokens: u64_col(r,6)?,
        cache_read_tokens: u64_col(r,7)?, cache_write_tokens: u64_col(r,8)?,
        ttft_ms: r.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64), duration_ms: u64_col(r,10)?,
        status_code: r.get::<_, i64>(11)?.clamp(0, u16::MAX as i64) as u16,
    })).map_err(|e| format!("执行明细查询失败: {e}"))?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn clear_usage_ledger(paths: &AppPaths) -> Result<(), String> {
    let conn = init_conn(paths)?;
    conn.execute("DELETE FROM usage_events", []).map_err(|e| format!("清空用量账本失败: {e}"))?;
    let _ = conn.execute_batch("PRAGMA incremental_vacuum(0);");
    Ok(())
}

fn aligned_window_start_ms(now_ms: i64, anchor_epoch_secs: u64, period_secs: i64) -> i64 {
    let (now_secs, anchor) = (now_ms / 1000, anchor_epoch_secs as i64);
    if anchor > 0 && now_secs >= anchor {
        return (anchor + ((now_secs - anchor) / period_secs) * period_secs) * 1000;
    }
    now_ms.saturating_sub(period_secs * 1000)
}

pub fn compute_local_budget_quota(
    paths: &AppPaths, plan_id: &str, window: BudgetWindowKind,
    max_total_tokens: Option<u64>, max_requests: Option<u64>, anchor_epoch_secs: u64, now_ms: i64,
) -> Result<PlanQuotaStatus, String> {
    let conn = init_conn(paths)?;
    let window_start_ms = match window {
        BudgetWindowKind::Rolling5h => now_ms.saturating_sub(5 * 3_600_000),
        BudgetWindowKind::Daily => if anchor_epoch_secs > 0 { aligned_window_start_ms(now_ms, anchor_epoch_secs, 86_400) }
            else { ((now_ms / 1000) / 86_400) * 86_400 * 1000 },
        BudgetWindowKind::Weekly => if anchor_epoch_secs > 0 { aligned_window_start_ms(now_ms, anchor_epoch_secs, 7 * 86_400) }
            else { let w = 7 * 86_400; ((((now_ms / 1000) + 3 * 86_400) / w) * w - 3 * 86_400).max(0) * 1000 },
        BudgetWindowKind::Monthly30d => aligned_window_start_ms(now_ms, anchor_epoch_secs, 30 * 86_400),
    };
    let (used_reqs, used_tokens): (u64, u64) = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(input_tokens + output_tokens + cache_read_tokens + cache_write_tokens), 0)
         FROM usage_events WHERE plan_id=?1 AND ts_ms>=?2 AND ts_ms<=?3",
        params![plan_id, window_start_ms, now_ms],
        |r| Ok((u64_col(r, 0)?, u64_col(r, 1)?)),
    ).map_err(|e| format!("计算本地周期额度失败: {e}"))?;

    let (tok_cap, req_cap) = (max_total_tokens.filter(|c| *c > 0), max_requests.filter(|c| *c > 0));
    let tok_pct = tok_cap.map(|c| ((c.saturating_sub(used_tokens) as f64) / (c as f64) * 100.0).clamp(0.0, 100.0));
    let req_pct = req_cap.map(|c| ((c.saturating_sub(used_reqs) as f64) / (c as f64) * 100.0).clamp(0.0, 100.0));
    let (remaining, total, used, currency_label) = match (tok_cap, req_cap) {
        (Some(c), _) => (Some(c.saturating_sub(used_tokens) as f64), Some(c as f64), Some(used_tokens as f64), "tokens".into()),
        (None, Some(c)) => (Some(c.saturating_sub(used_reqs) as f64), Some(c as f64), Some(used_reqs as f64), "requests".into()),
        (None, None) => (None, None, Some(used_tokens as f64), "tokens".into()),
    };
    let remaining_pct = match (tok_pct, req_pct) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) };
    Ok(PlanQuotaStatus {
        plan_id: plan_id.to_string(), mode: "local_budget".into(),
        remaining, total, used, remaining_pct, currency_label,
        checked_at_ms: now_ms.max(0) as u64, error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_event(ts_ms: i64, client: &str, plan: &str, inp: u64, out: u64) -> UsageEventRecord {
        UsageEventRecord {
            ts_ms, client_id: client.into(), plan_id: plan.into(), plan_name: format!("Plan {plan}"),
            model: "claude-sonnet-4".into(), input_tokens: inp, output_tokens: out,
            cache_read_tokens: 10, cache_write_tokens: 5, ttft_ms: Some(120), duration_ms: 450, status_code: 200,
        }
    }

    #[test]
    fn wal_schema_zero_content_and_self_check_recovers_corrupt_db() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let db = ledger_db_path(&paths);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::write(&db, b"CORRUPT_GARBAGE").unwrap();
        self_check(&paths).unwrap();
        let has_bak = fs::read_dir(db.parent().unwrap()).unwrap().flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("usage_ledger.corrupt."));
        assert!(has_bak, "corrupt db must be quarantined to .bak");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&db).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let conn = init_conn(&paths).unwrap();
        let jm: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(jm.to_ascii_lowercase(), "wal");
    }

    #[test]
    fn ring_buffer_prunes_and_nonblocking_enqueue_persists() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let conn = init_conn(&paths).unwrap();
        for i in 1..=25i64 {
            let mut ev = mk_event(1_700_000_000_000 + i * 1000, "claude", "p1", 100, 50);
            if i == 25 { ev.model = "Bearer sk-leak-secret".into(); }
            insert_event_with_cap(&conn, &ev, 20, MAX_LEDGER_BYTES).unwrap();
        }
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM usage_events", [], |r| r.get(0)).unwrap();
        assert!(count <= 20);
        assert_eq!(query_recent_events(&paths, 1, 0, None, None).unwrap()[0].model, "[redacted]");
        assert!(enforce_ring_buffer_cap(&conn, 1000, 1024).unwrap() > 0);
        clear_usage_ledger(&paths).unwrap();
        enqueue_usage_event(&paths, mk_event(now_epoch_ms(), "codex", "async-p", 77, 33));
        for _ in 0..40 {
            if !query_recent_events(&paths, 5, 0, Some("async-p"), None).unwrap().is_empty() { break; }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert_eq!(query_recent_events(&paths, 5, 0, Some("async-p"), None).unwrap()[0].input_tokens, 77);
    }

    #[test]
    fn summary_timeseries_and_local_budget_windows() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let now = now_epoch_ms();
        record_usage_event(&paths, &mk_event(now - 7 * 3_600_000, "claude", "plan-a", 1000, 500)).unwrap();
        record_usage_event(&paths, &mk_event(now - 2 * 3_600_000, "claude", "plan-a", 400, 100)).unwrap();
        record_usage_event(&paths, &mk_event(now - 1_000_000, "codex", "plan-b", 300, 200)).unwrap();
        let summary = query_usage_summary(&paths, 24, None, None).unwrap();
        assert_eq!((summary.total_requests, summary.input_tokens, summary.by_plan.len(), summary.by_client.len()), (3, 1700, 2, 2));
        assert!(!summary.series.is_empty());
        let q5h = compute_local_budget_quota(&paths, "plan-a", BudgetWindowKind::Rolling5h, Some(1000), None, 0, now).unwrap();
        assert_eq!((q5h.used, q5h.remaining), (Some(515.0), Some(485.0)));
        let q30d = compute_local_budget_quota(&paths, "plan-a", BudgetWindowKind::Monthly30d, Some(5000), None, 0, now).unwrap();
        assert_eq!((q30d.used, q30d.remaining), (Some(2030.0), Some(2970.0)));
        clear_usage_ledger(&paths).unwrap();
        assert!(query_recent_events(&paths, 10, 0, None, None).unwrap().is_empty());
    }
}
