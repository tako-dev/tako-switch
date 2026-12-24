use crate::config::write_atomic;
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

pub const MAX_FILE_BYTES: usize = 64 * 1024;
pub const MAX_FILES_PER_DIR: usize = 500;
pub const MAX_META_BYTES: usize = 160;
pub const MAX_META_CHARS: usize = 160;
pub const SYNC_BATCH_ENTRIES_LIMIT: usize = 50;
pub const SYNC_BATCH_DELETED_LIMIT: usize = 100;
pub const DEBOUNCE_DURATION: Duration = Duration::from_secs(3);
pub const DEFAULT_SYNC_SOURCE_ID: &str = "docs";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncEntryPayload {
    pub local_ref: String,
    pub category: String,
    pub modality: String,
    pub title: String,
    pub body: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncEntriesRequest {
    pub source_id: String,
    pub entries: Vec<SyncEntryPayload>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_local_refs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncIndexState {
    #[serde(default)]
    pub hashes: BTreeMap<String, String>,
    /// Unix 秒时间戳，与 W3 DeviceSummary / DeviceTask 保持一致。
    #[serde(default)]
    pub last_sync_at: i64,
    #[serde(default)]
    pub item_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanDelta {
    pub upserts: Vec<(SyncEntryPayload, String)>,
    pub deleted_local_refs: Vec<String>,
    pub current_hashes: BTreeMap<String, String>,
    pub total_files: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncSummary {
    pub upserted: usize,
    pub unchanged: usize,
    pub deleted: usize,
    pub total_files: usize,
    pub last_sync_at: i64,
}

#[derive(Debug, Clone)]
pub enum SyncOutcome {
    Synced(SyncSummary),
    GrayNotAllowed,
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn load_sync_index(path: &Path) -> SyncIndexState {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => SyncIndexState::default(),
    }
}

pub fn save_sync_index(path: &Path, state: &SyncIndexState) -> Result<(), String> {
    let serialized = serde_json::to_vec_pretty(state)
        .map_err(|e| format!("序列化本地同步索引失败: {e}"))?;
    write_atomic(path, &serialized, true)
}

/// 严格过滤相对受控目录路径中的 `.git`、`node_modules`、`.env*`、`*secret*`、`*key*`。
/// 注意：调用方必须仅传入相对于受控根目录的 `rel_path`，避免误杀绝对路径祖先目录。
pub fn is_excluded_path(rel_path: &Path) -> bool {
    for comp in rel_path.components() {
        if let Component::Normal(os_name) = comp {
            let name = os_name.to_string_lossy().to_ascii_lowercase();
            if name == ".git" || name == "node_modules" {
                return true;
            }
            if name == ".env" || name.starts_with(".env.") {
                return true;
            }
            if name.contains("secret") || name.contains("key") {
                return true;
            }
        }
    }
    false
}

fn is_supported_extension(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("md") | Some("txt")
    )
}

fn normalize_dir_prefix(dir: &Path) -> String {
    let norm = dir.to_string_lossy().replace('\\', "/");
    let trimmed = norm.trim_end_matches('/');
    format!("{trimmed}/")
}

fn make_local_ref(abs_path: &Path) -> String {
    let raw = abs_path.to_string_lossy().replace('\\', "/");
    if raw.len() <= 512 {
        raw
    } else {
        let digest = Sha256::digest(raw.as_bytes());
        format!("sha256:{}", hex::encode(digest))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// 按 UTF-8 字符边界安全截断，确保同时满足 `<= max_bytes` 字节且 `<= max_chars` 字符。
pub fn truncate_utf8_bytes_and_chars(s: &str, max_bytes: usize, max_chars: usize) -> String {
    let mut byte_len = 0usize;
    let mut end = 0usize;
    for (char_count, ch) in s.chars().enumerate() {
        let ch_len = ch.len_utf8();
        if char_count + 1 > max_chars || byte_len + ch_len > max_bytes {
            break;
        }
        byte_len += ch_len;
        end = byte_len;
    }
    s[..end].to_string()
}

fn derive_title(path: &Path, body: &str) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("# ") {
            let t = heading.trim();
            if !t.is_empty() {
                return truncate_utf8_bytes_and_chars(t, MAX_META_BYTES, MAX_META_CHARS);
            }
        }
    }
    path.file_stem()
        .map(|s| {
            truncate_utf8_bytes_and_chars(
                &s.to_string_lossy(),
                MAX_META_BYTES,
                MAX_META_CHARS,
            )
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled Note".to_string())
}

fn collect_candidate_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<PathBuf>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    if let Ok(rel_dir) = dir.strip_prefix(root) {
        if !rel_dir.as_os_str().is_empty() && is_excluded_path(rel_dir) {
            return;
        }
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        if out.len() >= limit {
            break;
        }
        let path = entry.path();
        let rel = match path.strip_prefix(root) {
            Ok(r) => r,
            Err(_) => continue,
        };
        if is_excluded_path(rel) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_candidate_files(root, &path, out, limit);
        } else if file_type.is_file() && is_supported_extension(&path) {
            if let Ok(meta) = entry.metadata() {
                if (meta.len() as usize) <= MAX_FILE_BYTES {
                    out.push(path);
                }
            }
        }
    }
}

/// 扫描全部用户显式添加的目录，计算 SHA-256 增量变更与 `deleted_local_refs`。
/// 对临时不可访问/未挂载的目录（`!dir.is_dir()`），保留其在 `prev_hashes` 中的记录，绝不误发删除。
pub fn scan_directories(dirs: &[PathBuf], prev_hashes: &BTreeMap<String, String>) -> ScanDelta {
    let mut upserts = Vec::new();
    let mut current_hashes = BTreeMap::new();
    let mut seen_refs = HashSet::new();
    let mut unavailable_prefixes = Vec::new();

    for dir in dirs {
        if !dir.is_dir() {
            // 目录暂时不存在/不可挂载：保留其历史哈希，不误报云端删除
            unavailable_prefixes.push(normalize_dir_prefix(dir));
            continue;
        }
        let canonical_dir = fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
        let dir_label = canonical_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "local".to_string());

        let mut files = Vec::new();
        collect_candidate_files(&canonical_dir, &canonical_dir, &mut files, MAX_FILES_PER_DIR);

        for file in files {
            let Ok(bytes) = fs::read(&file) else {
                continue;
            };
            if bytes.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(body) = String::from_utf8(bytes.clone()) else {
                continue;
            };
            let local_ref = make_local_ref(&file);
            if !seen_refs.insert(local_ref.clone()) {
                continue;
            }
            let hash = sha256_hex(&bytes);
            current_hashes.insert(local_ref.clone(), hash.clone());

            if prev_hashes.get(&local_ref) == Some(&hash) {
                continue;
            }

            let title = derive_title(&file, &body);
            let rel = file
                .strip_prefix(&canonical_dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| {
                    file.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            let source = truncate_utf8_bytes_and_chars(
                &format!("{dir_label}/{rel}"),
                MAX_META_BYTES,
                MAX_META_CHARS,
            );

            upserts.push((
                SyncEntryPayload {
                    local_ref,
                    category: "material".to_string(),
                    modality: "text".to_string(),
                    title,
                    body,
                    source,
                },
                hash,
            ));
        }
    }

    // 保留临时不可访问目录下的旧哈希，避免误删云端记忆
    if !unavailable_prefixes.is_empty() {
        for (k, v) in prev_hashes {
            if !current_hashes.contains_key(k)
                && unavailable_prefixes.iter().any(|p| k.starts_with(p))
            {
                current_hashes.insert(k.clone(), v.clone());
            }
        }
    }

    let deleted_local_refs: Vec<String> = prev_hashes
        .keys()
        .filter(|k| !current_hashes.contains_key(*k))
        .cloned()
        .collect();
    let total_files = current_hashes.len();

    ScanDelta {
        upserts,
        deleted_local_refs,
        current_hashes,
        total_files,
    }
}

/// 分批调用 `POST /api/desktop/device/sync/entries` 上报增量与删除记录，成功后写回索引哈希表。
/// 遇到 HTTP 403 `gray_required` 时静默返回 `Ok(SyncOutcome::GrayNotAllowed)`，不覆写本地索引。
pub async fn sync_directories_once(
    client: &Client,
    base_url: &str,
    device_id: &str,
    device_secret: &str,
    source_id: &str,
    dirs: &[PathBuf],
    index_path: &Path,
) -> Result<SyncOutcome, String> {
    let prev = load_sync_index(index_path);
    let delta = scan_directories(dirs, &prev.hashes);

    let endpoint = format!(
        "{}/api/desktop/device/sync/entries",
        base_url.trim_end_matches('/')
    );

    let total_upserts = delta.upserts.len();
    let unchanged = delta.total_files.saturating_sub(total_upserts);

    let mut reported_upserted = 0usize;
    let mut reported_deleted = 0usize;

    let entry_chunks: Vec<&[(SyncEntryPayload, String)]> = if delta.upserts.is_empty() {
        Vec::new()
    } else {
        delta.upserts.chunks(SYNC_BATCH_ENTRIES_LIMIT).collect()
    };
    let delete_chunks: Vec<&[String]> = if delta.deleted_local_refs.is_empty() {
        Vec::new()
    } else {
        delta
            .deleted_local_refs
            .chunks(SYNC_BATCH_DELETED_LIMIT)
            .collect()
    };

    let batches = entry_chunks.len().max(delete_chunks.len());
    for i in 0..batches {
        let entries = entry_chunks
            .get(i)
            .map(|c| c.iter().map(|(e, _)| e.clone()).collect())
            .unwrap_or_default();
        let deleted_local_refs = delete_chunks
            .get(i)
            .map(|c| c.to_vec())
            .unwrap_or_default();

        let payload = SyncEntriesRequest {
            source_id: source_id.to_string(),
            entries,
            deleted_local_refs,
        };

        let resp = client
            .post(&endpoint)
            .header("X-Tako-Device-Id", device_id)
            .header("X-Tako-Device-Secret", device_secret)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("同步本地目录请求失败: {e}"))?;

        let status = resp.status();
        let body: serde_json::Value = resp
            .json()
            .await
            .unwrap_or_else(|_| serde_json::json!({}));

        if status.as_u16() == 403 && crate::remote_bridge::is_gray_required_payload(&body) {
            return Ok(SyncOutcome::GrayNotAllowed);
        }

        let biz_failed = body.get("success").and_then(|v| v.as_bool()) == Some(false);
        if !status.is_success() || biz_failed {
            let msg = body
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("服务端拒绝同步请求");
            return Err(format!("本地目录同步失败 (HTTP {status}): {msg}"));
        }

        if let Some(data) = body.get("data") {
            reported_upserted += data
                .get("upserted")
                .and_then(|v| v.as_u64())
                .unwrap_or(payload.entries.len() as u64) as usize;
            reported_deleted += data
                .get("deleted")
                .and_then(|v| v.as_u64())
                .unwrap_or(payload.deleted_local_refs.len() as u64) as usize;
        } else {
            reported_upserted += payload.entries.len();
            reported_deleted += payload.deleted_local_refs.len();
        }
    }

    let now = unix_now_secs();
    let new_state = SyncIndexState {
        hashes: delta.current_hashes,
        last_sync_at: now,
        item_count: delta.total_files,
    };
    save_sync_index(index_path, &new_state)?;

    Ok(SyncOutcome::Synced(SyncSummary {
        upserted: reported_upserted,
        unchanged,
        deleted: reported_deleted,
        total_files: delta.total_files,
        last_sync_at: now,
    }))
}

fn is_event_path_relevant(kind: &EventKind, path: &Path, roots: &[PathBuf]) -> bool {
    let rel = roots.iter().find_map(|r| path.strip_prefix(r).ok());
    if let Some(rel_path) = rel {
        if !rel_path.as_os_str().is_empty() && is_excluded_path(rel_path) {
            return false;
        }
    }
    // Remove / Rename 事件放行触发，避免删除整个子目录时因 path 已不存在而漏同步
    if matches!(
        kind,
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    ) {
        return true;
    }
    path.is_dir() || is_supported_extension(path)
}

/// 启动 `notify` 文件监听 + 3s 防抖通道，返回 watcher handle（drop 即停止）和防抖触发接收端。
pub fn start_debounced_watcher(
    dirs: &[PathBuf],
) -> Result<(RecommendedWatcher, mpsc::Receiver<()>), String> {
    let (raw_tx, mut raw_rx) = mpsc::channel::<()>(64);
    let (debounced_tx, debounced_rx) = mpsc::channel::<()>(8);

    let watch_roots: Vec<PathBuf> = dirs
        .iter()
        .filter(|d| d.is_dir())
        .map(|d| fs::canonicalize(d).unwrap_or_else(|_| d.clone()))
        .collect();
    let roots_for_cb = watch_roots.clone();

    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        if let Ok(event) = res {
            let relevant = event
                .paths
                .iter()
                .any(|p| is_event_path_relevant(&event.kind, p, &roots_for_cb));
            if relevant {
                let _ = raw_tx.try_send(());
            }
        }
    })
    .map_err(|e| format!("初始化目录监听器失败: {e}"))?;

    for dir in &watch_roots {
        watcher
            .watch(dir, RecursiveMode::Recursive)
            .map_err(|e| format!("监听目录 {} 失败: {e}", dir.display()))?;
    }

    tokio::spawn(async move {
        while raw_rx.recv().await.is_some() {
            loop {
                tokio::select! {
                    maybe_more = raw_rx.recv() => {
                        if maybe_more.is_none() {
                            return;
                        }
                    }
                    _ = tokio::time::sleep(DEBOUNCE_DURATION) => {
                        let _ = debounced_tx.try_send(());
                        break;
                    }
                }
            }
        }
    });

    Ok((watcher, debounced_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_sensitive_files_only_on_relative_paths() {
        let tmp = tempfile::tempdir().unwrap();
        // 故意在祖先目录名中包含 "secret" 和 "key"，模拟真实用户目录不被误杀
        let root = tmp.path().join("my-key-secret-workspace/notes");
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(root.join("sub")).unwrap();

        fs::write(root.join("keep.md"), "# Hello\nWorld\n").unwrap();
        fs::write(root.join("sub/plain.txt"), "plain note").unwrap();
        fs::write(root.join("skip.rs"), "fn main() {}").unwrap();
        fs::write(root.join(".git/config.md"), "git internal").unwrap();
        fs::write(root.join("node_modules/pkg/README.md"), "dep readme").unwrap();
        fs::write(root.join(".env"), "TOKEN=abc").unwrap();
        fs::write(root.join(".env.prod.txt"), "TOKEN=abc").unwrap();
        fs::write(root.join("my-secret.md"), "top secret").unwrap();
        fs::write(root.join("api_key_backup.txt"), "sk-123").unwrap();
        fs::write(root.join("huge.md"), vec![b'a'; MAX_FILE_BYTES + 1]).unwrap();

        let delta = scan_directories(std::slice::from_ref(&root), &BTreeMap::new());
        assert_eq!(delta.total_files, 2);
        let titles: Vec<_> = delta.upserts.iter().map(|(e, _)| e.title.as_str()).collect();
        assert!(titles.contains(&"Hello"));
        assert!(titles.contains(&"plain"));
    }

    #[test]
    fn sha256_incremental_dedup_and_deletion_detection() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("vault");
        fs::create_dir_all(&root).unwrap();
        let a = root.join("a.md");
        let b = root.join("b.txt");
        fs::write(&a, "# A\nfirst").unwrap();
        fs::write(&b, "B content").unwrap();

        let d1 = scan_directories(std::slice::from_ref(&root), &BTreeMap::new());
        assert_eq!(d1.upserts.len(), 2);
        assert!(d1.deleted_local_refs.is_empty());

        let d2 = scan_directories(std::slice::from_ref(&root), &d1.current_hashes);
        assert!(d2.upserts.is_empty());
        assert!(d2.deleted_local_refs.is_empty());

        fs::write(&a, "# A\nupdated").unwrap();
        fs::remove_file(&b).unwrap();
        let d3 = scan_directories(std::slice::from_ref(&root), &d2.current_hashes);
        assert_eq!(d3.upserts.len(), 1);
        assert_eq!(d3.deleted_local_refs.len(), 1);
        assert!(d3.deleted_local_refs[0].ends_with("/b.txt"));
        assert!(d3.upserts[0].0.body.contains("updated"));
    }

    #[test]
    fn missing_directory_preserves_hashes_and_does_not_emit_false_deletions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("removable-drive");
        fs::create_dir_all(&root).unwrap();
        let f = root.join("note.md");
        fs::write(&f, "# Mounted\ncontent").unwrap();
        let canonical_root = fs::canonicalize(&root).unwrap();

        let d1 = scan_directories(std::slice::from_ref(&canonical_root), &BTreeMap::new());
        assert_eq!(d1.total_files, 1);

        // 模拟移动硬盘拔出/目录暂时不可访问：仍在 dirs 中，应保留旧哈希且不发 deleted_local_refs
        fs::remove_dir_all(&root).unwrap();
        let d2 = scan_directories(std::slice::from_ref(&canonical_root), &d1.current_hashes);
        assert!(d2.deleted_local_refs.is_empty());
        assert_eq!(d2.total_files, 1);

        // 模拟用户从 sync_dirs 显式移除目录：空 dirs 列表应立即产出 deleted_local_refs
        let d3 = scan_directories(&[], &d2.current_hashes);
        assert_eq!(d3.deleted_local_refs.len(), 1);
        assert_eq!(d3.total_files, 0);
    }

    #[test]
    fn title_and_source_truncate_strictly_by_utf8_bytes_and_chars() {
        let long_cn = "中文标题测试".repeat(40);
        let truncated = truncate_utf8_bytes_and_chars(&long_cn, MAX_META_BYTES, MAX_META_CHARS);
        assert!(truncated.len() <= MAX_META_BYTES);
        assert!(truncated.chars().count() <= MAX_META_CHARS);
    }

    #[test]
    fn watcher_allows_remove_and_rename_events_for_directories() {
        let root = PathBuf::from("/tmp/vault");
        let deleted_subdir = PathBuf::from("/tmp/vault/old-folder");
        assert!(is_event_path_relevant(
            &EventKind::Remove(notify::event::RemoveKind::Folder),
            &deleted_subdir,
            std::slice::from_ref(&root),
        ));
        assert!(is_event_path_relevant(
            &EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Both)),
            &deleted_subdir,
            std::slice::from_ref(&root),
        ));
        assert!(!is_event_path_relevant(
            &EventKind::Remove(notify::event::RemoveKind::Folder),
            &PathBuf::from("/tmp/vault/.git/refs"),
            std::slice::from_ref(&root),
        ));
    }

    #[test]
    fn enforces_500_file_cap_per_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("many");
        fs::create_dir_all(&root).unwrap();
        for i in 0..515 {
            fs::write(root.join(format!("n-{i:04}.txt")), "x").unwrap();
        }
        let delta = scan_directories(std::slice::from_ref(&root), &BTreeMap::new());
        assert_eq!(delta.total_files, MAX_FILES_PER_DIR);
    }

    #[tokio::test]
    async fn sync_directories_once_returns_gray_not_allowed_on_403_gray_required() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let payloads = [
            r#"{"success":false,"code":"gray_required","message":"gray whitelist required"}"#,
            r#"{"success":false,"data":{"reason":"GRAY_REQUIRED"}}"#,
        ];

        for body in payloads {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let base_url = format!("http://127.0.0.1:{}/hub", addr.port());
            let body_owned = body.to_string();

            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body_owned.len(),
                    body_owned
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });

            let tmp = tempfile::tempdir().unwrap();
            let docs_dir = tmp.path().join("notes");
            fs::create_dir_all(&docs_dir).unwrap();
            fs::write(docs_dir.join("hello.md"), "# Hello\nworld").unwrap();
            let idx_path = tmp.path().join("sync-index.json");

            let client = Client::builder().no_proxy().build().unwrap();
            let outcome = sync_directories_once(
                &client,
                &base_url,
                "dev-1",
                "sec-1",
                DEFAULT_SYNC_SOURCE_ID,
                std::slice::from_ref(&docs_dir),
                &idx_path,
            )
            .await
            .expect("403 gray_required must return Ok(SyncOutcome::GrayNotAllowed)");

            assert!(matches!(outcome, SyncOutcome::GrayNotAllowed));
            assert!(
                !idx_path.exists(),
                "GrayNotAllowed must not advance local sync index"
            );
            let _ = server.await;
        }
    }
}
