//! 远程能力执行器（`device.health` / `device.screenshot` / `device.switch_fix` / `device.exec`）
//! 与跨平台系统指标采集器、进程组清理器。

use super::policy::{
    check_command_blacklist, classify_command_risk, redact_remote_output, scrub_sensitive_env,
};
#[cfg(target_os = "macos")]
use super::now_millis;
use super::{
    truncate_utf8, ExecRiskLevel, MAX_EXEC_OUTPUT_BYTES, MAX_SCREENSHOT_BYTES,
};
use crate::adapters::{get_adapter, AppId, AppMode};
use crate::config::AppPaths;
use crate::keep_awake;
use crate::remote_bridge::DeviceConfigFile;
use base64::{engine::general_purpose::STANDARD as BASE64_STD, Engine};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};
use tokio::process::Command as TokioCommand;
use tokio::sync::watch;

/// 纯 Rust 解析 JPEG SOF0/SOF2 帧宽高，跨平台零依赖。
pub fn parse_jpeg_dimensions(bytes: &[u8]) -> (u32, u32) {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return (0, 0);
    }
    let mut i = 2usize;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF { i += 1; continue; }
        let marker = bytes[i + 1];
        if marker == 0xD9 || marker == 0xDA { break; }
        let seg_len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if seg_len < 2 || i + 2 + seg_len > bytes.len() { break; }
        if matches!(marker, 0xC0..=0xC2) && seg_len >= 7 {
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
            return (w, h);
        }
        i += 2 + seg_len;
    }
    (0, 0)
}

async fn run_cmd_capture(program: &str, args: &[&str], timeout_dur: Duration) -> Option<String> {
    let mut cmd = crate::win_quiet::quiet_tokio(TokioCommand::new(program));
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(timeout_dur, cmd.output()).await.ok()?.ok()?;
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn default_hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "unknown".into())
}

async fn collect_basic_hostname() -> String {
    let fallback = default_hostname();
    #[cfg(target_os = "macos")]
    if let Some(hn) = run_cmd_capture("hostname", &[], Duration::from_secs(2)).await {
        let t = hn.trim();
        if !t.is_empty() { return t.to_string(); }
    }
    fallback
}

async fn collect_system_metrics() -> (String, u64, f64, u64, u64, f64, Vec<Value>) {
    let hostname = default_hostname();
    #[cfg(target_os = "macos")]
    {
        let (hn, boot, mem_tot, vm, df_out, ps_out) = tokio::join!(
            run_cmd_capture("hostname", &[], Duration::from_secs(2)),
            run_cmd_capture("sysctl", &["-n", "kern.boottime"], Duration::from_secs(2)),
            run_cmd_capture("sysctl", &["-n", "hw.memsize"], Duration::from_secs(2)),
            run_cmd_capture("vm_stat", &[], Duration::from_secs(2)),
            run_cmd_capture("df", &["-k", "/"], Duration::from_secs(2)),
            run_cmd_capture("ps", &["-Aceo", "pid=,pcpu=,rss=,comm=", "-r"], Duration::from_secs(2)),
        );
        let host = hn.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(hostname);
        let uptime_sec = boot
            .and_then(|s| s.split("sec = ").nth(1)?.split(',').next()?.trim().parse::<i64>().ok())
            .map(|b| (now_millis() / 1000 - b).max(0) as u64)
            .unwrap_or(0);
        let mem_total_mb = mem_tot.and_then(|s| s.trim().parse::<u64>().ok()).map(|b| b / (1024 * 1024)).unwrap_or(0);
        let mem_used_mb = vm.as_deref().map(parse_macos_vm_stat_used_mb).unwrap_or(0).min(mem_total_mb);
        let disk_free_gb = df_out.as_deref().map(parse_df_free_gb).unwrap_or(0.0);
        let (cpu_pct, procs) = ps_out.as_deref().map(parse_unix_ps_top10).unwrap_or((0.0, Vec::new()));
        (host, uptime_sec, cpu_pct, mem_used_mb, mem_total_mb, disk_free_gb, procs)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let uptime_sec = fs::read_to_string("/proc/uptime").ok()
            .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
            .map(|v| v.max(0.0) as u64).unwrap_or(0);
        let (mem_used_mb, mem_total_mb) = fs::read_to_string("/proc/meminfo").ok()
            .map(|s| parse_linux_meminfo(&s)).unwrap_or((0, 0));
        let (df_out, ps_out) = tokio::join!(
            run_cmd_capture("df", &["-k", "/"], Duration::from_secs(2)),
            run_cmd_capture("ps", &["-eo", "pid=,pcpu=,rss=,comm=", "--sort=-pcpu"], Duration::from_secs(2)),
        );
        let disk_free_gb = df_out.as_deref().map(parse_df_free_gb).unwrap_or(0.0);
        let (cpu_pct, procs) = ps_out.as_deref().map(parse_unix_ps_top10).unwrap_or((0.0, Vec::new()));
        (hostname, uptime_sec, cpu_pct, mem_used_mb, mem_total_mb, disk_free_gb, procs)
    }
    #[cfg(target_os = "windows")]
    {
        let script = "$os=Get-CimInstance Win32_OperatingSystem;$d=Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='C:'\";$p=Get-Process|Sort-Object CPU -Descending|Select-Object -First 10 @{n='pid';e={$_.Id}},@{n='name';e={$_.ProcessName}},@{n='cpu_percent';e={[math]::Round([double]$_.CPU,1)}},@{n='mem_mb';e={[math]::Round($_.WorkingSet64/1MB,1)}};@{uptime=[int]((Get-Date)-$os.LastBootUpTime).TotalSeconds;mem_total=[int]($os.TotalVisibleMemorySize/1024);mem_used=[int](($os.TotalVisibleMemorySize-$os.FreePhysicalMemory)/1024);disk_free=[math]::Round($d.FreeSpace/1GB,1);procs=$p}|ConvertTo-Json -Compress -Depth 4";
        if let Some(raw) = run_cmd_capture("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script], Duration::from_secs(3)).await {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                return (
                    hostname,
                    v.get("uptime").and_then(|x| x.as_u64()).unwrap_or(0),
                    0.0,
                    v.get("mem_used").and_then(|x| x.as_u64()).unwrap_or(0),
                    v.get("mem_total").and_then(|x| x.as_u64()).unwrap_or(0),
                    v.get("disk_free").and_then(|x| x.as_f64()).unwrap_or(0.0),
                    v.get("procs").and_then(|x| x.as_array()).cloned().unwrap_or_default(),
                );
            }
        }
        (hostname, 0, 0.0, 0, 0, 0.0, Vec::new())
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    (hostname, 0, 0.0, 0, 0, 0.0, Vec::new())
}

#[cfg(target_os = "macos")]
fn parse_macos_vm_stat_used_mb(raw: &str) -> u64 {
    let page_size = raw.lines().next()
        .and_then(|l| l.split("page size of ").nth(1)?.split(' ').next()?.parse::<u64>().ok())
        .unwrap_or(16384);
    let mut pages = 0u64;
    for line in raw.lines() {
        if line.starts_with("Pages active:") || line.starts_with("Pages wired down:") || line.starts_with("Pages occupied by compressor:") {
            if let Some(n) = line.split(':').nth(1).and_then(|v| v.trim().trim_end_matches('.').parse::<u64>().ok()) {
                pages = pages.saturating_add(n);
            }
        }
    }
    pages.saturating_mul(page_size) / (1024 * 1024)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn parse_linux_meminfo(raw: &str) -> (u64, u64) {
    let (mut total_kb, mut avail_kb) = (0u64, 0u64);
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        }
    }
    (total_kb.saturating_sub(avail_kb) / 1024, total_kb / 1024)
}

#[cfg(unix)]
fn parse_df_free_gb(raw: &str) -> f64 {
    let kb = raw.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)?.parse::<f64>().ok()).unwrap_or(0.0);
    ((kb / (1024.0 * 1024.0)) * 10.0).round() / 10.0
}

#[cfg(unix)]
fn parse_unix_ps_top10(raw: &str) -> (f64, Vec<Value>) {
    let cores = std::thread::available_parallelism().map(|n| n.get() as f64).unwrap_or(1.0);
    let (mut total_cpu, mut procs) = (0.0f64, Vec::new());
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(pid) = parts.next().and_then(|v| v.parse::<u32>().ok()) else { continue };
        let cpu = parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let rss_kb = parts.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let name = parts.collect::<Vec<_>>().join(" ");
        let short = Path::new(&name).file_name().and_then(|n| n.to_str()).unwrap_or(&name);
        total_cpu += cpu;
        if procs.len() < 10 {
            procs.push(json!({
                "pid": pid, "name": truncate_utf8(short, 64),
                "cpu_percent": (cpu * 10.0).round() / 10.0,
                "mem_mb": ((rss_kb / 1024.0) * 10.0).round() / 10.0,
            }));
        }
    }
    (((total_cpu / cores).clamp(0.0, 100.0) * 10.0).round() / 10.0, procs)
}

pub(super) async fn handle_device_health(
    paths: &AppPaths,
    cfg: &DeviceConfigFile,
    mut cancel_rx: watch::Receiver<u64>,
) -> Result<Value, String> {
    let ka = keep_awake::current_status();
    if !cfg.remote_control_enabled {
        // 远控关闭时降级：只返回基础在线与开关态，不暴露进程列表与 CPU 细节
        let (host, net_st) = tokio::select! {
            _ = cancel_rx.changed() => return Err("remote_cancelled: 远控已被紧急断开".into()),
            res = tokio::time::timeout(Duration::from_secs(3), async {
                tokio::join!(collect_basic_hostname(), crate::network::get_network_runtime_status(paths))
            }) => res.map_err(|_| "device.health 采集超时".to_string())?,
        };
        let network_ok = !net_st.is_dead_port;
        let network_detail = if net_st.is_dead_port { "检测到失效代理端口".to_string() } else { "网络状态正常".to_string() };
        return Ok(json!({
            "os": std::env::consts::OS, "hostname": host,
            "switch_version": env!("CARGO_PKG_VERSION"),
            "keep_awake": cfg.keep_awake, "keep_awake_active": ka.active,
            "remote_control_enabled": false,
            "remote_control_require_confirm": cfg.remote_control_require_confirm,
            "remote_control_has_pin": !cfg.remote_pin_key_hex.trim().is_empty(),
            "network_ok": network_ok, "network_detail": network_detail,
            "limited": true,
        }));
    }

    let (metrics, net_st) = tokio::select! {
        _ = cancel_rx.changed() => return Err("remote_cancelled: 远控已被紧急断开".into()),
        res = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(collect_system_metrics(), crate::network::get_network_runtime_status(paths))
        }) => res.map_err(|_| "device.health 采集超时".to_string())?,
    };
    let network_ok = !net_st.is_dead_port;
    let network_detail = if net_st.is_dead_port {
        format!("检测到失效代理端口 ({})", net_st.proxy_host_port.unwrap_or_default())
    } else if net_st.system_proxy_enabled {
        format!("路由 {} · 系统代理 {}", net_st.active_route.as_str(), net_st.proxy_host_port.unwrap_or_else(|| "已启用".into()))
    } else {
        format!("路由 {} · 直连正常", net_st.active_route.as_str())
    };
    Ok(json!({
        "os": std::env::consts::OS, "hostname": metrics.0, "uptime_sec": metrics.1,
        "cpu_percent": metrics.2, "mem_used_mb": metrics.3, "mem_total_mb": metrics.4,
        "disk_free_gb": metrics.5, "top_processes": metrics.6,
        "switch_version": env!("CARGO_PKG_VERSION"),
        "keep_awake": cfg.keep_awake, "keep_awake_active": ka.active,
        "remote_control_enabled": true,
        "remote_control_require_confirm": cfg.remote_control_require_confirm,
        "remote_control_has_pin": !cfg.remote_pin_key_hex.trim().is_empty(),
        "network_ok": network_ok, "network_detail": network_detail,
        "limited": false,
    }))
}

pub(super) async fn handle_device_screenshot(
    payload: &Value,
    mut cancel_rx: watch::Receiver<u64>,
) -> Result<Value, String> {
    let max_width = payload.get("max_width").and_then(|v| v.as_u64()).unwrap_or(1280).clamp(320, 1920) as u32;
    let quality = payload.get("quality").and_then(|v| v.as_u64()).unwrap_or(65).clamp(20, 90) as u32;
    let out_tmp = tempfile::Builder::new().prefix("tako-shot-").suffix(".jpg").tempfile()
        .map_err(|e| format!("创建临时截图文件失败: {e}"))?;
    let out_path = out_tmp.path().to_path_buf();
    tokio::select! {
        _ = cancel_rx.changed() => return Err("remote_cancelled: 远控已被紧急断开".into()),
        res = tokio::time::timeout(Duration::from_secs(12), capture_platform_jpeg(&out_path, max_width, quality)) => {
            res.map_err(|_| "screenshot_timeout: 抓屏超时".to_string())??;
        }
    }
    let bytes = fs::read(&out_path).map_err(|e| format!("读取截图失败: {e}"))?;
    drop(out_tmp);
    if bytes.is_empty() {
        return Err("screenshot_empty: 未捕获到画面（请检查系统屏幕录制权限）".into());
    }
    if bytes.len() > MAX_SCREENSHOT_BYTES {
        return Err(format!("screenshot_too_large: 压缩后仍超过 512 KiB ({} bytes)", bytes.len()));
    }
    let (width, height) = parse_jpeg_dimensions(&bytes);
    Ok(json!({
        "mime": "image/jpeg", "width": width, "height": height,
        "size_bytes": bytes.len(), "base64": BASE64_STD.encode(&bytes),
    }))
}

async fn capture_platform_jpeg(out_path: &Path, max_width: u32, quality: u32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let raw_tmp = tempfile::Builder::new().prefix("tako-raw-").suffix(".jpg").tempfile()
            .map_err(|e| format!("创建临时文件失败: {e}"))?;
        let (raw_s, out_s) = (raw_tmp.path().to_string_lossy().to_string(), out_path.to_string_lossy().to_string());
        let mut cap = crate::win_quiet::quiet_tokio(TokioCommand::new("/usr/sbin/screencapture"));
        cap.args(["-x", "-t", "jpg", &raw_s]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
        let st = cap.output().await.map_err(|e| format!("screencapture 失败: {e}"))?;
        if !st.status.success() {
            return Err("screencapture 执行失败，请在系统设置开启屏幕录制权限".into());
        }
        for (w, q) in [(max_width, quality), (max_width.min(960), quality.min(45)), (720, 35)] {
            let mut sips = crate::win_quiet::quiet_tokio(TokioCommand::new("/usr/bin/sips"));
            sips.args(["-Z", &w.to_string(), "-s", "format", "jpeg", "-s", "formatOptions", &q.to_string(), &raw_s, "--out", &out_s])
                .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
            let _ = sips.status().await;
            if fs::metadata(out_path).map(|m| m.len() > 0 && m.len() as usize <= MAX_SCREENSHOT_BYTES).unwrap_or(false) {
                return Ok(());
            }
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let ps_out = out_path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds;$bmp=New-Object System.Drawing.Bitmap($b.Width,$b.Height);$g=[System.Drawing.Graphics]::FromImage($bmp);$g.CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size);$g.Dispose();$scale=[Math]::Min(1.0,{max_width}/[double]$b.Width);$nw=[int]($b.Width*$scale);$nh=[int]($b.Height*$scale);$dst=New-Object System.Drawing.Bitmap($bmp,$nw,$nh);$bmp.Dispose();$enc=[System.Drawing.Imaging.ImageCodecInfo]::GetImageEncoders()|Where-Object{{$_.MimeType -eq 'image/jpeg'}};$ep=New-Object System.Drawing.Imaging.EncoderParameters(1);$ep.Param[0]=New-Object System.Drawing.Imaging.EncoderParameter([System.Drawing.Imaging.Encoder]::Quality,[long]{quality});$dst.Save('{ps_out}',$enc,$ep);$dst.Dispose()"
        );
        let mut cmd = crate::win_quiet::quiet_tokio(TokioCommand::new("powershell.exe"));
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
        if !cmd.output().await.map_err(|e| format!("PowerShell 截屏失败: {e}"))?.status.success() {
            return Err("Windows 截屏命令失败".into());
        }
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let out_s = out_path.to_string_lossy().to_string();
        let _ = (max_width, quality);
        for (bin, args) in [("grim", vec!["-t", "jpeg", "-q", "60", &out_s]), ("scrot", vec!["-q", "60", &out_s])] {
            let mut cmd = crate::win_quiet::quiet_tokio(TokioCommand::new(bin));
            cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
            if cmd.status().await.map(|s| s.success()).unwrap_or(false) { return Ok(()); }
        }
        Err("Linux 需安装 grim 或 scrot 才能抓取屏幕".into())
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    { let _ = (out_path, max_width, quality); Err("当前平台不支持截屏".into()) }
}

pub(super) async fn handle_switch_fix(
    paths: &AppPaths,
    payload: &Value,
    mut cancel_rx: watch::Receiver<u64>,
) -> Result<Value, String> {
    tokio::select! {
        _ = cancel_rx.changed() => Err("remote_cancelled: 远控已被紧急断开".into()),
        res = run_switch_fix_action(paths, payload) => res,
    }
}

async fn run_switch_fix_action(paths: &AppPaths, payload: &Value) -> Result<Value, String> {
    let action = payload.get("action").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    match action {
        "network_diag" => {
            let rep = tokio::time::timeout(Duration::from_secs(10), crate::network::run_network_diagnostics(paths))
                .await.map_err(|_| "网络诊断超时".to_string())?;
            Ok(json!({
                "action": action, "ok": rep.direct.ok || rep.system_proxy_probe.ok, "summary": rep.verdict.headline,
                "details": { "verdict_code": rep.verdict.code, "severity": rep.verdict.severity, "active_route": rep.active_route.as_str(), "direct_ok": rep.direct.ok, "proxy_ok": rep.system_proxy_probe.ok }
            }))
        }
        "refresh_auth" => {
            crate::auth::clear_balance_cache(paths);
            crate::remote_bridge::clear_remote_hub_access_cache();
            let st = tokio::time::timeout(Duration::from_secs(10), crate::auth::fetch_account_status(paths))
                .await.map_err(|_| "刷新登录态超时".to_string())?;
            Ok(json!({
                "action": action, "ok": st.logged_in,
                "summary": if st.logged_in { "已刷新登录态与额度缓存" } else { "当前未登录或凭据已失效" },
                "details": { "logged_in": st.logged_in, "display_label": st.display_label, "plan_name": st.plan_name }
            }))
        }
        "reset_proxy_cache" => {
            crate::network::invalidate_auto_route_cache();
            let st = crate::network::get_network_runtime_status(paths).await;
            Ok(json!({
                "action": action, "ok": !st.is_dead_port, "summary": "已清空代理智能路由缓存并重新检测",
                "details": { "active_route": st.active_route.as_str(), "system_proxy_enabled": st.system_proxy_enabled, "is_dead_port": st.is_dead_port }
            }))
        }
        "restart_local_gateway" => {
            let p = paths.clone();
            let res = tokio::time::timeout(Duration::from_secs(12), tokio::task::spawn_blocking(move || crate::agy_proxy::ensure_gateway_service(&p)))
                .await.map_err(|_| "本地网关重启超时".to_string())?.map_err(|e| format!("网关任务异常: {e}"))?;
            Ok(match res {
                Ok(()) => json!({ "action": action, "ok": true, "summary": "本地网关已就绪", "details": {} }),
                Err(e) => json!({ "action": action, "ok": false, "summary": redact_remote_output(&e), "details": {} }),
            })
        }
        "clear_stale_locks" => {
            let mut removed = Vec::new();
            let now = SystemTime::now();
            if let Ok(entries) = fs::read_dir(paths.switch_dir()) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !matches!(path.extension().and_then(|e| e.to_str()), Some("lock" | "tmp")) { continue; }
                    let stale = entry.metadata().ok().and_then(|m| m.modified().ok())
                        .and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > Duration::from_secs(60));
                    if stale && fs::remove_file(&path).is_ok() {
                        if let Some(name) = path.file_name().and_then(|n| n.to_str()) { removed.push(name.to_string()); }
                    }
                }
            }
            Ok(json!({ "action": action, "ok": true, "summary": format!("已清理 {} 个过期锁/临时文件", removed.len()), "details": { "removed": removed } }))
        }
        "reapply_app_config" => {
            let p = paths.clone();
            let (applied, failed) = tokio::time::timeout(Duration::from_secs(15), tokio::task::spawn_blocking(move || {
                let (mut ok_list, mut err_list) = (Vec::new(), Vec::new());
                for id in AppId::all() {
                    let adapter = get_adapter(*id);
                    let mode = adapter.read_mode(&p);
                    if matches!(mode, AppMode::Tako | AppMode::Fusion) && adapter.detect_install(&p).installed {
                        match adapter.apply_mode(&p, mode) {
                            Ok(()) => ok_list.push(id.as_str().to_string()),
                            Err(e) => err_list.push(format!("{}: {}", id.as_str(), redact_remote_output(&e))),
                        }
                    }
                }
                (ok_list, err_list)
            })).await.map_err(|_| "重写客户端配置超时".to_string())?.map_err(|e| format!("配置任务异常: {e}"))?;
            Ok(json!({ "action": action, "ok": failed.is_empty(), "summary": format!("已重写 {} 个应用配置，{} 个失败", applied.len(), failed.len()), "details": { "applied": applied, "failed": failed } }))
        }
        _ => Err(format!("invalid_switch_fix_action: 不支持的自愈动作 {action}")),
    }
}

#[cfg(unix)]
fn terminate_process_tree(pid: u32) {
    extern "C" { fn kill(pid: i32, sig: i32) -> i32; }
    if pid > 1 && pid <= i32::MAX as u32 {
        unsafe { let _ = kill(-(pid as i32), 9); }
    }
}

#[cfg(target_os = "windows")]
fn terminate_process_tree(pid: u32) {
    if pid > 0 {
        let mut tk = crate::win_quiet::quiet(std::process::Command::new("taskkill"));
        let _ = tk.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
fn terminate_process_tree(_pid: u32) {}

pub(super) async fn handle_device_exec(
    cfg: &DeviceConfigFile,
    payload: &Value,
    pin_verified: bool,
    mut cancel_rx: watch::Receiver<u64>,
) -> Result<(Value, ExecRiskLevel), String> {
    let command = payload.get("command").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
    if command.is_empty() || command.len() > 4096 {
        return Err("invalid_command: 命令不能为空且长度不超过 4096 字符".into());
    }
    if let Some(reason) = check_command_blacklist(command) {
        return Err(format!("command_blocked: {reason}"));
    }
    let approved = payload.get("approved").and_then(|v| v.as_bool()).unwrap_or(false);
    let timeout_sec = payload.get("timeout_sec").and_then(|v| v.as_u64()).unwrap_or(15).clamp(3, 30);
    let has_pin = !cfg.remote_pin_key_hex.trim().is_empty();
    let (risk, reason) = classify_command_risk(command);

    match risk {
        ExecRiskLevel::Readonly => {}
        ExecRiskLevel::HighRisk => {
            if !has_pin {
                return Err("pin_setup_required: 请先在电脑端 Tako Switch 设置本地远控口令，才能远程执行高危命令".into());
            }
            if !approved {
                return Err(format!("approval_required: {}|{}", risk.as_str(), reason));
            }
            if !pin_verified {
                return Err("pin_required: 高危命令需要有效载荷绑定的本地口令凭证".into());
            }
        }
        ExecRiskLevel::Standard => {
            if cfg.remote_control_require_confirm {
                if !approved {
                    return Err(format!("approval_required: {}|{}", risk.as_str(), reason));
                }
                if has_pin && !pin_verified {
                    return Err("pin_required: 该命令需要有效载荷绑定的本地口令凭证".into());
                }
            }
        }
    }

    let started = Instant::now();
    #[cfg(target_os = "windows")]
    let mut cmd = { let mut c = crate::win_quiet::quiet_tokio(TokioCommand::new("cmd.exe")); c.args(["/C", command]); c };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = crate::win_quiet::quiet_tokio(TokioCommand::new("/bin/sh"));
        c.args(["-c", command]);
        #[cfg(unix)]
        {
            c.process_group(0);
        }
        c
    };
    scrub_sensitive_env(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn().map_err(|e| format!("启动命令失败: {e}"))?;
    let child_pid = child.id();
    let out = tokio::select! {
        _ = cancel_rx.changed() => {
            if let Some(pid) = child_pid { terminate_process_tree(pid); }
            return Err("remote_cancelled: 远控已被紧急断开".into());
        }
        res = tokio::time::timeout(Duration::from_secs(timeout_sec), child.wait_with_output()) => {
            match res {
                Ok(inner) => inner.map_err(|e| format!("等待命令输出失败: {e}"))?,
                Err(_) => {
                    if let Some(pid) = child_pid { terminate_process_tree(pid); }
                    return Err(format!("exec_timeout: 命令执行超过 {timeout_sec}s 已终止"));
                }
            }
        }
    };
    let raw_stdout = redact_remote_output(&String::from_utf8_lossy(&out.stdout));
    let raw_stderr = redact_remote_output(&String::from_utf8_lossy(&out.stderr));
    let truncated = raw_stdout.len() + raw_stderr.len() > MAX_EXEC_OUTPUT_BYTES;
    let stdout = truncate_utf8(&raw_stdout, MAX_EXEC_OUTPUT_BYTES);
    let stderr = truncate_utf8(&raw_stderr, MAX_EXEC_OUTPUT_BYTES.saturating_sub(stdout.len()));
    let exit_code = out.status.code().unwrap_or(-1);
    Ok((json!({
        "ok": exit_code == 0, "exit_code": exit_code, "stdout": stdout, "stderr": stderr,
        "risk_level": risk.as_str(), "truncated": truncated, "duration_ms": started.elapsed().as_millis() as u64,
    }), risk))
}
