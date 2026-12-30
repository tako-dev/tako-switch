use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow, WindowEvent};
use tokio::sync::Notify;

pub const DEFAULT_WEBVIEW_IDLE_DESTROY_SECS: u64 = 30;
pub const DEFAULT_WEBVIEW_TX_RETRY_SECS: u64 = 10;
pub const VISIBLE_BALANCE_POLL_SECS: u64 = 60;
pub const HIDDEN_BALANCE_POLL_SECS: u64 = 30 * 60;

static ACTIVE_SWITCH_TX: AtomicUsize = AtomicUsize::new(0);
static EXPLICIT_APP_QUIT: AtomicBool = AtomicBool::new(false);
static TRAY_HOST_ARMED: AtomicBool = AtomicBool::new(false);
static MAIN_WINDOW_HIDDEN: AtomicBool = AtomicBool::new(false);
static DESTROYING_MAIN: AtomicBool = AtomicBool::new(false);
static PENDING_TRAY_UPDATE_CHECK: AtomicBool = AtomicBool::new(false);
static CLOSE_EPOCH: AtomicU64 = AtomicU64::new(0);
static REOPEN_NOTIFY: OnceLock<Notify> = OnceLock::new();
static LIFECYCLE_OP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// RAII transaction guard protecting in-flight client/auth/UI-patch/seat switches
/// from having the `"main"` WebView destroyed mid-operation after the window hides.
pub struct SwitchTxGuard {
    _private: (),
}

impl SwitchTxGuard {
    pub fn acquire() -> Self {
        ACTIVE_SWITCH_TX.fetch_add(1, Ordering::SeqCst);
        Self { _private: () }
    }

    pub fn active_count() -> usize {
        ACTIVE_SWITCH_TX.load(Ordering::SeqCst)
    }
}

impl Drop for SwitchTxGuard {
    fn drop(&mut self) {
        ACTIVE_SWITCH_TX.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn mark_explicit_quit() { EXPLICIT_APP_QUIT.store(true, Ordering::SeqCst); }
pub fn clear_explicit_quit() { EXPLICIT_APP_QUIT.store(false, Ordering::SeqCst); }
pub fn is_explicit_quit() -> bool { EXPLICIT_APP_QUIT.load(Ordering::SeqCst) }
pub fn arm_tray_host() { TRAY_HOST_ARMED.store(true, Ordering::SeqCst); }
pub fn is_tray_host_armed() -> bool { TRAY_HOST_ARMED.load(Ordering::SeqCst) }

pub fn should_prevent_exit(has_tray_host: bool, exit_code: Option<i32>) -> bool {
    has_tray_host && !is_explicit_quit() && exit_code.is_none()
}

pub fn bump_close_epoch() -> u64 { CLOSE_EPOCH.fetch_add(1, Ordering::SeqCst) + 1 }
pub fn cancel_pending_destroy() -> u64 { bump_close_epoch() }
pub fn current_close_epoch() -> u64 { CLOSE_EPOCH.load(Ordering::SeqCst) }
pub fn is_destroying_main() -> bool { DESTROYING_MAIN.load(Ordering::SeqCst) }
pub fn clear_destroying_main() { DESTROYING_MAIN.store(false, Ordering::SeqCst); }
pub fn lock_lifecycle_op() -> std::sync::MutexGuard<'static, ()> {
    LIFECYCLE_OP_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn mark_pending_tray_update_check() { PENDING_TRAY_UPDATE_CHECK.store(true, Ordering::SeqCst); }
pub fn take_pending_tray_update_check() -> bool {
    PENDING_TRAY_UPDATE_CHECK.swap(false, Ordering::SeqCst)
}

fn parse_idle_destroy_delay_from_vars(
    keep_webview: Option<&str>,
    destroy_secs_raw: Option<&str>,
) -> Option<Duration> {
    if let Some(keep) = keep_webview {
        let norm = keep.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "1" | "true" | "yes" | "on") {
            return None;
        }
    }
    if let Some(raw) = destroy_secs_raw {
        if let Ok(secs) = raw.trim().parse::<f64>() {
            if secs <= 0.0 || !secs.is_finite() {
                return None;
            }
            return Some(Duration::from_secs_f64(secs));
        }
    }
    Some(Duration::from_secs(DEFAULT_WEBVIEW_IDLE_DESTROY_SECS))
}

/// Returns the idle WebView destruction delay (`Some(30s)` by default),
/// or `None` when WebView destruction is disabled via `TAKO_SWITCH_KEEP_WEBVIEW=1`
/// or `TAKO_SWITCH_WEBVIEW_DESTROY_SECS=0`.
pub fn idle_destroy_delay() -> Option<Duration> {
    let keep = std::env::var("TAKO_SWITCH_KEEP_WEBVIEW").ok();
    let secs = std::env::var("TAKO_SWITCH_WEBVIEW_DESTROY_SECS").ok();
    parse_idle_destroy_delay_from_vars(keep.as_deref(), secs.as_deref())
}

pub fn retry_destroy_delay() -> Duration {
    std::env::var("TAKO_SWITCH_WEBVIEW_RETRY_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|&s| s > 0.0 && s.is_finite())
        .map(Duration::from_secs_f64)
        .unwrap_or_else(|| Duration::from_secs(DEFAULT_WEBVIEW_TX_RETRY_SECS))
}

pub fn is_main_window_visible<R: Runtime>(app: &AppHandle<R>) -> bool {
    if MAIN_WINDOW_HIDDEN.load(Ordering::SeqCst) {
        return false;
    }
    app.get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
}

pub fn mark_main_window_hidden() {
    MAIN_WINDOW_HIDDEN.store(true, Ordering::SeqCst);
}

pub fn mark_main_window_shown() {
    MAIN_WINDOW_HIDDEN.store(false, Ordering::SeqCst);
}

pub fn balance_poll_interval(main_window_visible: bool) -> Duration {
    if main_window_visible {
        Duration::from_secs(VISIBLE_BALANCE_POLL_SECS)
    } else {
        Duration::from_secs(HIDDEN_BALANCE_POLL_SECS)
    }
}

fn reopen_notify() -> &'static Notify {
    REOPEN_NOTIFY.get_or_init(Notify::new)
}

pub fn notify_main_window_reopened() {
    reopen_notify().notify_one();
}

pub async fn wait_for_window_reopen() {
    reopen_notify().notified().await;
}

fn is_window_currently_visible<R: Runtime>(win: &WebviewWindow<R>) -> bool {
    !MAIN_WINDOW_HIDDEN.load(Ordering::SeqCst) && win.is_visible().unwrap_or(false)
}

fn schedule_idle_destroy_for_window<R: Runtime>(win: WebviewWindow<R>, epoch: u64, delay: Duration) {
    let retry_delay = retry_destroy_delay();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        loop {
            if current_close_epoch() != epoch || is_window_currently_visible(&win) {
                return;
            }
            if SwitchTxGuard::active_count() > 0 {
                tokio::time::sleep(retry_delay).await;
                continue;
            }
            let destroy_res = {
                let _op = lock_lifecycle_op();
                if current_close_epoch() != epoch
                    || SwitchTxGuard::active_count() > 0
                    || is_window_currently_visible(&win)
                {
                    return;
                }
                DESTROYING_MAIN.store(true, Ordering::SeqCst);
                win.destroy()
            };
            if destroy_res.is_err() || win.app_handle().get_webview_window("main").is_none() {
                DESTROYING_MAIN.store(false, Ordering::SeqCst);
            } else {
                let app_handle = win.app_handle().clone();
                for _ in 0..10 {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    if !DESTROYING_MAIN.load(Ordering::SeqCst)
                        || app_handle.get_webview_window("main").is_none()
                    {
                        DESTROYING_MAIN.store(false, Ordering::SeqCst);
                        break;
                    }
                }
                if app_handle.get_webview_window("main").is_none() {
                    DESTROYING_MAIN.store(false, Ordering::SeqCst);
                }
            }
            return;
        }
    });
}

/// Applies native decorations/appearance and attaches the unified `CloseRequested`
/// hide + 30s idle WebView destroy handler on both initial boot and seamless recreation.
pub fn attach_main_window_handlers<R: Runtime>(app: &AppHandle<R>, win: &WebviewWindow<R>) {
    arm_tray_host();

    #[cfg(target_os = "windows")]
    {
        let _ = win.set_decorations(false);
        let _ = win.set_shadow(true);
    }

    let theme_pref = if app.tray_by_id(crate::TRAY_ID).is_some() {
        crate::config::AppPaths::detect()
            .ok()
            .map(|p| crate::config::read_switch_state(&p).theme_pref)
            .unwrap_or(crate::config::ThemePref::System)
    } else {
        crate::config::ThemePref::System
    };
    crate::apply_native_window_appearance(win, theme_pref, None);

    mark_main_window_shown();
    let win_for_event = win.clone();
    win.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            mark_main_window_hidden();
            let _ = win_for_event.hide();
            let epoch = bump_close_epoch();
            if let Some(delay) = idle_destroy_delay() {
                schedule_idle_destroy_for_window(win_for_event.clone(), epoch, delay);
            }
        }
        WindowEvent::Focused(true) => {
            mark_main_window_shown();
            bump_close_epoch();
        }
        WindowEvent::Destroyed => {
            DESTROYING_MAIN.store(false, Ordering::SeqCst);
        }
        _ => {}
    });
}

/// Recreates the `"main"` WebView window from `tauri.conf.json` when it was destroyed
/// during tray idle, re-attaching native appearance and close handlers.
pub fn recreate_main_window_if_configured<R: Runtime>(
    app: &AppHandle<R>,
) -> Option<WebviewWindow<R>> {
    let win_cfg = match app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .or_else(|| app.config().app.windows.first())
    {
        Some(cfg) => cfg,
        None => {
            eprintln!("tako-switch window_lifecycle: no main window config found");
            return None;
        }
    };
    let builder = match tauri::WebviewWindowBuilder::from_config(app, win_cfg) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("tako-switch window_lifecycle: WebviewWindowBuilder::from_config failed: {err}");
            return None;
        }
    };
    let win = match builder.build() {
        Ok(w) => w,
        Err(err) => {
            eprintln!("tako-switch window_lifecycle: WebviewWindowBuilder::build failed: {err}");
            return None;
        }
    };
    attach_main_window_handlers(app, &win);
    Some(win)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use tauri::utils::config::WindowConfig;

    static LIFECYCLE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn switch_tx_guard_tracks_nested_and_dropped_transactions() {
        let _lk = LIFECYCLE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = SwitchTxGuard::active_count();
        {
            let _g1 = SwitchTxGuard::acquire();
            assert_eq!(SwitchTxGuard::active_count(), base + 1);
            {
                let _g2 = SwitchTxGuard::acquire();
                assert_eq!(SwitchTxGuard::active_count(), base + 2);
            }
            assert_eq!(SwitchTxGuard::active_count(), base + 1);
        }
        assert_eq!(SwitchTxGuard::active_count(), base);
    }

    #[test]
    fn explicit_quit_vs_last_window_destroy_policy() {
        let _lk = LIFECYCLE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_explicit_quit();
        assert!(should_prevent_exit(true, None));
        assert!(!should_prevent_exit(true, Some(0)));
        assert!(!should_prevent_exit(false, None));

        mark_explicit_quit();
        assert!(!should_prevent_exit(true, None));
        clear_explicit_quit();
    }

    #[test]
    fn idle_destroy_delay_respects_keep_webview_and_secs_override() {
        assert_eq!(
            parse_idle_destroy_delay_from_vars(None, None),
            Some(Duration::from_secs(30))
        );
        assert_eq!(parse_idle_destroy_delay_from_vars(Some("1"), Some("5")), None);
        assert_eq!(parse_idle_destroy_delay_from_vars(Some("true"), None), None);
        assert_eq!(parse_idle_destroy_delay_from_vars(None, Some("0")), None);
        assert_eq!(
            parse_idle_destroy_delay_from_vars(None, Some("2")),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            parse_idle_destroy_delay_from_vars(None, Some("0.05")),
            Some(Duration::from_millis(50))
        );
    }

    #[test]
    fn balance_poll_interval_throttles_when_window_hidden() {
        assert_eq!(balance_poll_interval(true), Duration::from_secs(60));
        assert_eq!(balance_poll_interval(false), Duration::from_secs(1800));
    }

    #[tokio::test]
    async fn reopen_notify_wakes_sleeping_idle_poller_immediately() {
        let waiter = tokio::spawn(async {
            tokio::time::timeout(Duration::from_secs(1), wait_for_window_reopen())
                .await
                .is_ok()
        });
        tokio::task::yield_now().await;
        notify_main_window_reopened();
        assert!(waiter.await.unwrap());
    }

    #[test]
    fn focus_existing_main_window_recreates_destroyed_webview_from_config() {
        let _lk = LIFECYCLE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_explicit_quit();
        clear_destroying_main();
        let mut ctx = mock_context(noop_assets());
        ctx.config_mut().app.windows = vec![WindowConfig {
            label: "main".to_string(),
            title: "Tako Switch".to_string(),
            create: false,
            ..Default::default()
        }];
        let app = mock_builder().build(ctx).expect("build mock app");
        let handle = app.handle();
        assert!(handle.get_webview_window("main").is_none());
        assert!(!is_main_window_visible(handle));

        // Simulate t=30.0s destroy-in-progress race: wake waits for DESTROYING_MAIN to clear.
        DESTROYING_MAIN.store(true, Ordering::SeqCst);
        let clear_thread = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            clear_destroying_main();
        });
        crate::focus_existing_main_window(handle);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while handle.get_webview_window("main").is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
        }
        clear_thread.join().unwrap();
        assert!(
            handle.get_webview_window("main").is_some(),
            "focus_existing_main_window must recreate main WebView from config after destroy completes"
        );
        assert!(is_main_window_visible(handle));
        TRAY_HOST_ARMED.store(false, Ordering::SeqCst);
    }

    #[test]
    fn idle_destroy_defers_while_tx_active_and_prevents_tray_exit_until_explicit_quit() {
        let _lk = LIFECYCLE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_explicit_quit();
        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("build mock app");
        let exit_req_count = std::sync::Arc::new(AtomicUsize::new(0));
        let survived_destroy = std::sync::Arc::new(AtomicBool::new(false));
        let exit_cnt_loop = exit_req_count.clone();
        let survived_loop = survived_destroy.clone();

        app.run(move |app_handle, event| {
            if matches!(event, tauri::RunEvent::ExitRequested { .. }) {
                exit_cnt_loop.fetch_add(1, Ordering::SeqCst);
            }
            crate::handle_run_event(app_handle, &event);
            match event {
                tauri::RunEvent::Ready => {
                    let win = tauri::WebviewWindowBuilder::new(
                        app_handle,
                        "main",
                        tauri::WebviewUrl::default(),
                    )
                    .build()
                    .expect("build main");
                    attach_main_window_handlers(app_handle, &win);
                    mark_main_window_hidden();
                    let epoch = bump_close_epoch();
                    let tx_guard = SwitchTxGuard::acquire();
                    std::env::set_var("TAKO_SWITCH_WEBVIEW_RETRY_SECS", "0.04");
                    schedule_idle_destroy_for_window(win, epoch, Duration::from_millis(20));

                    // Hold SwitchTxGuard across multiple retry cycles (140ms > 3x40ms) to verify loop keeps deferring.
                    std::thread::sleep(Duration::from_millis(140));
                    assert_eq!(exit_cnt_loop.load(Ordering::SeqCst), 0, "must keep deferring destroy across multiple retry cycles while SwitchTxGuard active");
                    drop(tx_guard);
                    std::thread::sleep(Duration::from_millis(160));
                    std::env::remove_var("TAKO_SWITCH_WEBVIEW_RETRY_SECS");
                }
                tauri::RunEvent::MainEventsCleared
                    if exit_cnt_loop.load(Ordering::SeqCst) == 1
                        && !survived_loop.load(Ordering::SeqCst) =>
                {
                    survived_loop.store(true, Ordering::SeqCst);
                    mark_explicit_quit();
                    let temp = tauri::WebviewWindowBuilder::new(
                        app_handle,
                        "quit-probe",
                        tauri::WebviewUrl::default(),
                    )
                    .build()
                    .expect("build quit-probe");
                    temp.destroy().expect("destroy quit-probe");
                }
                _ => {}
            }
        });

        clear_explicit_quit();
        TRAY_HOST_ARMED.store(false, Ordering::SeqCst);
        assert!(survived_destroy.load(Ordering::SeqCst), "tray host must survive last-window destroy");
        assert_eq!(exit_req_count.load(Ordering::SeqCst), 2);
    }
}
