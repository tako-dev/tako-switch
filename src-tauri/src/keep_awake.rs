//! 跨平台防休眠持续在线守卫（Keep-Awake）与休眠唤醒时钟跳变检测。
//! 仅在 `remote_enabled && keep_awake` 为真时持有防休眠锁，允许息屏省电但不休眠断网。

use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const SLEEP_WAKE_JUMP_THRESHOLD_SECS: i64 = 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeepAwakeStatus {
    pub enabled: bool,
    pub active: bool,
    pub platform_backend: String,
    pub detail: String,
}

/// 在 WS 心跳循环中同时追踪单调时钟与挂钟，快速识别系统刚从休眠唤醒。
#[derive(Debug, Clone)]
pub struct SleepWakeDetector {
    last_mono: Instant,
    last_wall_secs: i64,
}

impl Default for SleepWakeDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl SleepWakeDetector {
    pub fn new() -> Self {
        Self { last_mono: Instant::now(), last_wall_secs: current_wall_secs() }
    }

    pub fn detect_jump(mono_elapsed_secs: i64, wall_delta_secs: i64, expected_tick_secs: i64) -> bool {
        (wall_delta_secs - mono_elapsed_secs).abs() > SLEEP_WAKE_JUMP_THRESHOLD_SECS
            || mono_elapsed_secs > expected_tick_secs.saturating_add(SLEEP_WAKE_JUMP_THRESHOLD_SECS)
    }

    pub fn check_and_advance(&mut self, expected_tick_secs: i64) -> bool {
        let (now_mono, now_wall) = (Instant::now(), current_wall_secs());
        let mono_elapsed = now_mono.saturating_duration_since(self.last_mono).as_secs() as i64;
        let wall_delta = now_wall - self.last_wall_secs;
        self.last_mono = now_mono;
        self.last_wall_secs = now_wall;
        Self::detect_jump(mono_elapsed, wall_delta, expected_tick_secs)
    }
}

fn current_wall_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

trait KeepAwakeDriver: Send {
    fn backend_name(&self) -> &'static str;
    fn acquire(&mut self) -> Result<String, String>;
    fn release(&mut self);
    fn is_alive(&mut self) -> bool;
}

#[cfg(unix)]
struct PlatformDriver {
    child: Option<std::process::Child>,
}

#[cfg(unix)]
impl PlatformDriver {
    fn new() -> Self { Self { child: None } }
}

#[cfg(unix)]
impl KeepAwakeDriver for PlatformDriver {
    fn backend_name(&self) -> &'static str {
        #[cfg(target_os = "macos")] { "macos_caffeinate" }
        #[cfg(not(target_os = "macos"))] { "linux_systemd_inhibit" }
    }

    fn acquire(&mut self) -> Result<String, String> {
        self.release();
        #[cfg(target_os = "macos")]
        let (bin, args): (&str, Vec<String>) = (
            "/usr/bin/caffeinate",
            vec!["-i".into(), "-s".into(), "-w".into(), std::process::id().to_string()],
        );
        #[cfg(not(target_os = "macos"))]
        let (bin, args): (&str, Vec<String>) = (
            "systemd-inhibit",
            vec![
                "--what=sleep".into(), "--who=tako-switch".into(),
                "--why=remote-keep-awake".into(), "--mode=block".into(),
                "sleep".into(), "infinity".into(),
            ],
        );
        let mut cmd = crate::win_quiet::quiet(std::process::Command::new(bin));
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let child = cmd.spawn().map_err(|e| format!("{bin} 不可用，已安全降级: {e}"))?;
        let pid = child.id();
        self.child = Some(child);
        Ok(format!("{} active (pid={pid})", self.backend_name()))
    }

    fn release(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn is_alive(&mut self) -> bool {
        match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            _ => { self.child = None; false }
        }
    }
}

#[cfg(target_os = "windows")]
mod win_power {
    #[link(name = "kernel32")]
    extern "system" { pub fn SetThreadExecutionState(es_flags: u32) -> u32; }
    pub const ES_CONTINUOUS: u32 = 0x8000_0000;
    pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
}

#[cfg(target_os = "windows")]
struct PlatformDriver {
    stop_tx: Option<std::sync::mpsc::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "windows")]
impl PlatformDriver {
    fn new() -> Self { Self { stop_tx: None, worker: None } }
}

#[cfg(target_os = "windows")]
impl KeepAwakeDriver for PlatformDriver {
    fn backend_name(&self) -> &'static str { "windows_execution_state" }

    fn acquire(&mut self) -> Result<String, String> {
        self.release();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
        let handle = std::thread::Builder::new().name("tako-keep-awake".into()).spawn(move || {
            let flags = win_power::ES_CONTINUOUS | win_power::ES_SYSTEM_REQUIRED;
            let ok = unsafe { win_power::SetThreadExecutionState(flags) != 0 };
            let _ = ready_tx.send(ok);
            if !ok { return; }
            while matches!(stop_rx.recv_timeout(std::time::Duration::from_secs(45)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                unsafe { win_power::SetThreadExecutionState(flags); }
            }
            unsafe { win_power::SetThreadExecutionState(win_power::ES_CONTINUOUS); }
        }).map_err(|e| format!("启动防休眠线程失败: {e}"))?;
        if !ready_rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(false) {
            let _ = stop_tx.send(());
            let _ = handle.join();
            return Err("SetThreadExecutionState 调用失败".into());
        }
        self.stop_tx = Some(stop_tx);
        self.worker = Some(handle);
        Ok("SetThreadExecutionState(ES_CONTINUOUS|ES_SYSTEM_REQUIRED)".into())
    }

    fn release(&mut self) {
        if let Some(tx) = self.stop_tx.take() { let _ = tx.send(()); }
        if let Some(handle) = self.worker.take() { let _ = handle.join(); }
    }

    fn is_alive(&mut self) -> bool { self.worker.as_ref().is_some_and(|h| !h.is_finished()) }
}

#[cfg(not(any(unix, target_os = "windows")))]
struct PlatformDriver;
#[cfg(not(any(unix, target_os = "windows")))]
impl PlatformDriver { fn new() -> Self { Self } }
#[cfg(not(any(unix, target_os = "windows")))]
impl KeepAwakeDriver for PlatformDriver {
    fn backend_name(&self) -> &'static str { "unsupported" }
    fn acquire(&mut self) -> Result<String, String> { Err("当前平台不支持系统防休眠".into()) }
    fn release(&mut self) {}
    fn is_alive(&mut self) -> bool { false }
}

struct GuardInner {
    driver: Box<dyn KeepAwakeDriver>,
    enabled: bool,
    active: bool,
    detail: String,
}

impl Drop for GuardInner {
    fn drop(&mut self) { self.driver.release(); }
}

/// 全局单实例跨平台防休眠控制器。
pub struct KeepAwakeGuard {
    inner: Mutex<GuardInner>,
}

impl KeepAwakeGuard {
    pub fn new_platform() -> Self { Self::with_driver(Box::new(PlatformDriver::new())) }

    fn with_driver(driver: Box<dyn KeepAwakeDriver>) -> Self {
        Self { inner: Mutex::new(GuardInner { driver, enabled: false, active: false, detail: "idle".into() }) }
    }

    pub fn sync_state(&self, should_hold: bool) -> KeepAwakeStatus {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        st.enabled = should_hold;
        if should_hold {
            if st.active && st.driver.is_alive() { return Self::snapshot(&st); }
            match st.driver.acquire() {
                Ok(detail) => { st.active = true; st.detail = detail; }
                Err(err) => { st.active = false; st.detail = err; }
            }
        } else {
            if st.active || st.driver.is_alive() { st.driver.release(); }
            st.active = false;
            st.detail = "disabled".into();
        }
        Self::snapshot(&st)
    }

    pub fn status(&self) -> KeepAwakeStatus {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.active && !st.driver.is_alive() {
            st.active = false;
            st.detail = "inhibitor exited".into();
        }
        Self::snapshot(&st)
    }

    pub fn release(&self) -> KeepAwakeStatus { self.sync_state(false) }

    fn snapshot(st: &GuardInner) -> KeepAwakeStatus {
        KeepAwakeStatus {
            enabled: st.enabled, active: st.active,
            platform_backend: st.driver.backend_name().into(), detail: st.detail.clone(),
        }
    }
}

static GLOBAL_KEEP_AWAKE: OnceLock<KeepAwakeGuard> = OnceLock::new();

pub fn global_keep_awake() -> &'static KeepAwakeGuard { GLOBAL_KEEP_AWAKE.get_or_init(KeepAwakeGuard::new_platform) }
pub fn sync_keep_awake(remote_enabled: bool, keep_awake_pref: bool) -> KeepAwakeStatus { global_keep_awake().sync_state(remote_enabled && keep_awake_pref) }
pub fn current_status() -> KeepAwakeStatus { global_keep_awake().status() }
pub fn release_keep_awake() { if let Some(g) = GLOBAL_KEEP_AWAKE.get() { let _ = g.release(); } }

#[cfg(test)]
mod tests {
    use super::*;

    struct MockDriver { alive: bool, acquires: usize, fail: bool }
    impl KeepAwakeDriver for MockDriver {
        fn backend_name(&self) -> &'static str { "mock_backend" }
        fn acquire(&mut self) -> Result<String, String> {
            self.acquires += 1;
            if self.fail { return Err("mock unavailable".into()); }
            self.alive = true;
            Ok(format!("mock#{}", self.acquires))
        }
        fn release(&mut self) { self.alive = false; }
        fn is_alive(&mut self) -> bool { self.alive }
    }

    #[test]
    fn guard_transitions_idempotently_and_releases() {
        let g = KeepAwakeGuard::with_driver(Box::new(MockDriver { alive: false, acquires: 0, fail: false }));
        assert!(!g.status().active);
        let s1 = g.sync_state(true);
        assert!(s1.enabled && s1.active && s1.detail == "mock#1");
        assert_eq!(g.sync_state(true).detail, "mock#1");
        let s2 = g.release();
        assert!(!s2.enabled && !s2.active && s2.detail == "disabled");
    }

    #[test]
    fn guard_degrades_gracefully_on_backend_error() {
        let g = KeepAwakeGuard::with_driver(Box::new(MockDriver { alive: false, acquires: 0, fail: true }));
        let s = g.sync_state(true);
        assert!(s.enabled && !s.active && s.detail.contains("mock unavailable"));
    }

    #[test]
    fn sleep_wake_detector_catches_jumps_without_false_positives() {
        assert!(!SleepWakeDetector::detect_jump(25, 25, 25));
        assert!(!SleepWakeDetector::detect_jump(25, 35, 25));
        assert!(SleepWakeDetector::detect_jump(1, 90, 25));
        assert!(SleepWakeDetector::detect_jump(70, 70, 25));
        assert!(SleepWakeDetector::detect_jump(25, -30, 25));
    }
}
