// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{IsTerminal, Read};

fn main() {
    let all_args: Vec<String> = std::env::args().collect();
    let subcmd = all_args.get(1).cloned();

    if matches!(
        subcmd.as_deref(),
        Some("--internal-swap-helper") | Some("internal-swap-helper")
    ) {
        let helper_args: Vec<String> = all_args.into_iter().skip(2).collect();
        if let Err(err) = tako_switch_lib::swap_helper::run_internal_swap_helper_cli(&helper_args) {
            eprintln!("tako-switch internal-swap-helper error: {err}");
            std::process::exit(1);
        }
        return;
    }

    if all_args.iter().any(|a| a == "--post-hotswap-verify") {
        let exit_after = all_args.iter().any(|a| a == "--exit-after-verify");
        match tako_switch_lib::config::AppPaths::detect() {
            Ok(paths) => {
                let outcome = tako_switch_lib::kernel_hotswap::run_boot_self_check_or_rollback(
                    &paths,
                    || {
                        let _ = tako_switch_lib::config::read_switch_state(&paths);
                        tako_switch_lib::usage_ledger::self_check(&paths)
                    },
                );
                if exit_after {
                    match outcome {
                        Ok(res) => {
                            let rolled_back = matches!(
                                res,
                                tako_switch_lib::kernel_hotswap::BootSelfCheckOutcome::RolledBack { .. }
                            );
                            println!(
                                "{}",
                                serde_json::to_string(&res).unwrap_or_else(|_| "{}".to_string())
                            );
                            std::process::exit(if rolled_back { 2 } else { 0 });
                        }
                        Err(err) => {
                            eprintln!("tako-switch post-hotswap-verify error: {err}");
                            std::process::exit(1);
                        }
                    }
                }
            }
            Err(err) => {
                if exit_after {
                    eprintln!("tako-switch post-hotswap-verify paths error: {err}");
                    std::process::exit(1);
                }
            }
        }
    }

    if subcmd.as_deref() == Some("mcp-server") {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for Tako MCP server");
        if let Err(err) = rt.block_on(tako_switch_lib::mcp_server::run_stdio_server()) {
            eprintln!("tako-switch mcp-server error: {err}");
            std::process::exit(1);
        }
        return;
    }

    if subcmd.as_deref() == Some("agy-stop-hook") {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for agy-stop-hook");
        let json_out = rt.block_on(tako_switch_lib::agy_stop_hook::run_stop_hook_stdio());
        println!("{json_out}");
        return;
    }

    if subcmd.as_deref() == Some("claude-stop-hook") {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for claude-stop-hook");
        let json_out = rt.block_on(tako_switch_lib::agy_stop_hook::run_claude_stop_hook_stdio());
        println!("{json_out}");
        return;
    }

    if subcmd.as_deref() == Some("status-line") {
        let Ok(paths) = tako_switch_lib::config::AppPaths::detect() else {
            println!("Tako · 无法定位配置目录");
            return;
        };
        let mut stdin_buf = None;
        if !std::io::stdin().is_terminal() {
            let mut buf = String::new();
            let mut limited = std::io::stdin().take(16 * 1024);
            if limited.read_to_string(&mut buf).is_ok() && !buf.trim().is_empty() {
                stdin_buf = Some(buf);
            }
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for status-line");
        let line = rt.block_on(tako_switch_lib::auth::render_status_line(
            &paths,
            stdin_buf.as_deref(),
        ));
        println!("{line}");
        return;
    }

    if matches!(subcmd.as_deref(), Some("gateway-proxy") | Some("agy-proxy")) {
        let explicit_port = std::env::args()
            .skip(2)
            .collect::<Vec<_>>()
            .windows(2)
            .find_map(|w| {
                if w[0] == "--port" {
                    w[1].parse::<u16>().ok()
                } else {
                    None
                }
            });
        let port = explicit_port.unwrap_or_else(|| {
            if let Ok(paths) = tako_switch_lib::config::AppPaths::detect() {
                tako_switch_lib::agy_proxy::sync_active_gateway_port(&paths)
            } else {
                tako_switch_lib::agy_proxy::DEFAULT_GATEWAY_PORT
            }
        });
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for Tako gateway-proxy");
        if let Err(err) = rt.block_on(tako_switch_lib::agy_proxy::run_proxy_server(port)) {
            eprintln!("tako-switch gateway-proxy error: {err}");
            std::process::exit(1);
        }
        return;
    }

    if subcmd.as_deref() == Some("remote-bridge-daemon") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("failed to build Tokio runtime for remote-bridge-daemon");
        if let Err(err) =
            rt.block_on(tako_switch_lib::remote_bridge::run_remote_bridge_daemon(&args))
        {
            eprintln!("tako-switch remote-bridge-daemon error: {err}");
            std::process::exit(1);
        }
        return;
    }

    if matches!(
        subcmd.as_deref(),
        Some("ui-patch-worker") | Some("--ui-patch-worker")
    ) {
        std::env::set_var("TAKO_SWITCH_ELEVATED", "1");
        let args: Vec<String> = std::env::args().skip(2).collect();
        let mut app_arg: Option<String> = None;
        let mut action_arg: Option<String> = None;
        let mut target_dir_arg: Option<String> = None;
        let mut sandbox_home_arg: Option<String> = None;
        let mut json_out = false;
        let mut idx = 0usize;
        while idx < args.len() {
            match args[idx].as_str() {
                "--app" => {
                    if let Some(val) = args.get(idx + 1) {
                        app_arg = Some(val.clone());
                        idx += 2;
                        continue;
                    }
                }
                "--action" => {
                    if let Some(val) = args.get(idx + 1) {
                        action_arg = Some(val.clone());
                        idx += 2;
                        continue;
                    }
                }
                "--target-dir" => {
                    if let Some(val) = args.get(idx + 1) {
                        target_dir_arg = Some(val.clone());
                        idx += 2;
                        continue;
                    }
                }
                "--sandbox-home" => {
                    if let Some(val) = args.get(idx + 1) {
                        sandbox_home_arg = Some(val.clone());
                        idx += 2;
                        continue;
                    }
                }
                "--json" => {
                    json_out = true;
                    idx += 1;
                    continue;
                }
                _ => {}
            }
            idx += 1;
        }
        let mut paths = if let Some(ref sb_home) = sandbox_home_arg {
            tako_switch_lib::config::AppPaths::for_sandbox(std::path::Path::new(sb_home))
        } else {
            let Ok(detected) = tako_switch_lib::config::AppPaths::detect() else {
                eprintln!("tako-switch ui-patch-worker error: failed to detect AppPaths");
                std::process::exit(1);
            };
            detected
        };
        if let Some(ref target_dir) = target_dir_arg {
            let target_path = std::path::PathBuf::from(target_dir);
            match app_arg.as_deref() {
                Some("claude") => paths.claude_app_override_dir = Some(target_path),
                Some("antigravity") => paths.agy_app_override_dir = Some(target_path),
                _ => {}
            }
        }
        let res = match (app_arg.as_deref(), action_arg.as_deref()) {
            (Some("claude"), Some("patch")) => {
                tako_switch_lib::adapters::patch_claude_ui_for_paths(&paths)
            }
            (Some("claude"), Some("restore")) => {
                tako_switch_lib::adapters::restore_claude_ui_for_paths(&paths)
            }
            (Some("claude"), Some("inspect")) => {
                Ok(tako_switch_lib::adapters::inspect_claude_ui_patch(&paths))
            }
            (Some("antigravity"), Some("patch")) => {
                tako_switch_lib::adapters::patch_antigravity_ui_for_paths(&paths)
            }
            (Some("antigravity"), Some("restore")) => {
                tako_switch_lib::adapters::restore_antigravity_ui_for_paths(&paths)
            }
            (Some("antigravity"), Some("inspect")) => {
                Ok(tako_switch_lib::adapters::inspect_antigravity_ui_patch(&paths))
            }
            _ => Err(
                "invalid arguments; expected --app <claude|antigravity> --action <patch|restore|inspect> [--target-dir <path>] [--sandbox-home <path>] [--json]"
                    .to_string(),
            ),
        };
        match res {
            Ok(info) => {
                if json_out {
                    println!(
                        "{}",
                        serde_json::to_string(&info).unwrap_or_else(|_| "{}".to_string())
                    );
                }
            }
            Err(err) => {
                if json_out {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": err })
                    );
                }
                eprintln!("tako-switch ui-patch-worker error: {err}");
                std::process::exit(1);
            }
        }
        return;
    }

    tako_switch_lib::run();
}
