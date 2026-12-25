//! Cross-process integration tests for Tako Switch single-instance enforcement.
//!
//! Verifies:
//! 1. While a primary instance is running, launching a second (or third) instance exits
//!    immediately and triggers the primary instance's focus handler.
//! 2. Closing the primary instance (via normal exit / `cleanup_before_exit` or explicit
//!    `destroy` during Windows self-update) releases the lock so a subsequent launch starts.
//! 3. `focus_existing_main_window` safely handles missing windows, `"main"` window, and
//!    fallback windows without panicking.
//!
//! On Linux, `tauri-plugin-single-instance` relies on a D-Bus session bus, so the
//! cross-process tests are marked ignored on Linux (matching upstream plugin tests).

use std::{
    env,
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{
    App, Listener, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
    test::{MockRuntime, mock_builder, mock_context, noop_assets},
};

const CHILD_TEST: &str = "single_instance_child_probe";
const ID_ENV: &str = "TAKO_SWITCH_SINGLE_INSTANCE_TEST_ID";
const STARTED_MARKER: &str = "TAKO_SWITCH_INSTANCE_STARTED";

fn unique_identifier() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "tech.shiroha.tako-switch-test.p{}.n{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn build_app_with_single_instance(identifier: &str) -> App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    context.config_mut().identifier = identifier.into();
    mock_builder()
        .plugin(tako_switch_lib::build_single_instance_plugin())
        .build(context)
        .expect("failed to build mock Tako Switch app")
}

/// On Windows, `tauri-plugin-single-instance` receives `WM_COPYDATA` on a hidden window
/// owned by the thread that built the app, so we must pump messages while waiting.
#[cfg(windows)]
fn pump_messages() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(not(windows))]
fn pump_messages() {}

fn kill_child(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn launch_probe_process(identifier: &str) -> Output {
    let mut child = Command::new(env::current_exe().expect("current_exe"))
        .args(["--include-ignored", "--exact", CHILD_TEST, "--nocapture"])
        .env(ID_ENV, identifier)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn probe child process");

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if child.try_wait().expect("try_wait").is_some() {
            return child.wait_with_output().expect("wait_with_output");
        }
        if Instant::now() >= deadline {
            kill_child(child);
            panic!("single-instance probe child timed out");
        }
        pump_messages();
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_focus_event(rx: &mpsc::Receiver<()>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        pump_messages();
        if rx.try_recv().is_ok() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn assert_blocked_as_secondary(output: &Output) {
    assert!(
        output.status.success(),
        "secondary exited non-zero: {output:?}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains(STARTED_MARKER),
        "secondary instance unexpectedly passed single-instance guard: {stdout}"
    );
}

fn assert_started_as_primary(output: &Output) {
    assert!(
        output.status.success(),
        "primary probe exited non-zero: {output:?}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(STARTED_MARKER),
        "expected new instance to start after lock release, stdout={stdout:?}, stderr={:?}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Child helper process invoked by the cross-process single-instance tests.
#[test]
#[ignore = "invoked as a child process by single-instance tests"]
fn single_instance_child_probe() {
    let Ok(identifier) = env::var(ID_ENV) else {
        return;
    };
    let app = build_app_with_single_instance(&identifier);
    println!("{STARTED_MARKER}");
    tauri_plugin_single_instance::destroy(&app);
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "needs a D-Bus session bus")]
fn duplicate_launches_exit_and_trigger_primary_focus() {
    let identifier = unique_identifier();
    let app = build_app_with_single_instance(&identifier);
    WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .expect("build main window");

    let (focus_tx, focus_rx) = mpsc::channel();
    app.listen(tako_switch_lib::SINGLE_INSTANCE_FOCUSED_EVENT, move |_| {
        let _ = focus_tx.send(());
    });

    // Launch a second instance while primary is running.
    let out1 = launch_probe_process(&identifier);
    assert_blocked_as_secondary(&out1);
    assert!(
        wait_for_focus_event(&focus_rx, Duration::from_secs(5)),
        "primary did not receive focus signal on second launch"
    );

    // Launch a third instance -> still blocked and still focuses primary.
    let out2 = launch_probe_process(&identifier);
    assert_blocked_as_secondary(&out2);
    assert!(
        wait_for_focus_event(&focus_rx, Duration::from_secs(5)),
        "primary did not receive focus signal on third launch"
    );

    app.cleanup_before_exit();
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "needs a D-Bus session bus")]
fn closing_primary_instance_releases_lock_for_relaunch() {
    let identifier = unique_identifier();
    let app = build_app_with_single_instance(&identifier);
    WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .expect("build main window");

    let (during_exit_tx, during_exit_rx) = mpsc::channel();
    let id_for_exit = identifier.clone();
    app.run(move |app_handle, event| {
        tako_switch_lib::handle_run_event(app_handle, &event);
        match event {
            RunEvent::Ready => {
                // Closing the last window causes MockRuntime to exit cleanly.
                app_handle
                    .get_webview_window("main")
                    .expect("main window")
                    .destroy()
                    .expect("destroy main window");
            }
            RunEvent::Exit => {
                // While Exit handlers are still running, the lock is still held.
                during_exit_tx
                    .send(launch_probe_process(&id_for_exit))
                    .expect("send during_exit output");
            }
            _ => {}
        }
    });

    let during_exit = during_exit_rx
        .try_recv()
        .expect("RunEvent::Exit should have fired");
    assert_blocked_as_secondary(&during_exit);

    // After the primary instance fully exits, a new instance starts normally.
    let after_close = launch_probe_process(&identifier);
    assert_started_as_primary(&after_close);
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "needs a D-Bus session bus")]
fn explicit_destroy_releases_lock_for_updater_restart_and_is_idempotent() {
    let identifier = unique_identifier();
    let app = build_app_with_single_instance(&identifier);

    let blocked = launch_probe_process(&identifier);
    assert_blocked_as_secondary(&blocked);

    // Simulates Windows `on_before_exit` releasing the lock before NSIS relaunches the app.
    tauri_plugin_single_instance::destroy(&app);
    let relaunched = launch_probe_process(&identifier);
    assert_started_as_primary(&relaunched);

    // Calling destroy / cleanup again is safe and idempotent.
    tauri_plugin_single_instance::destroy(&app);
    app.cleanup_before_exit();
}

#[test]
fn focus_existing_main_window_is_safe_for_empty_main_and_fallback_windows() {
    let app = mock_builder()
        .build(mock_context(noop_assets()))
        .expect("build mock app");

    // No window yet: must not panic.
    tako_switch_lib::focus_existing_main_window(app.handle());

    // Fallback window when "main" does not exist.
    let fallback = WebviewWindowBuilder::new(&app, "secondary", WebviewUrl::default())
        .build()
        .expect("build secondary window");
    tako_switch_lib::focus_existing_main_window(app.handle());
    fallback.destroy().expect("destroy secondary");

    // Standard "main" window.
    let _main = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .expect("build main window");
    tako_switch_lib::focus_existing_main_window(app.handle());

    app.cleanup_before_exit();
}
