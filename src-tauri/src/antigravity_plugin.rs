use crate::adapters::antigravity_i18n::inspect_antigravity_ui_patch;
use crate::config::{read_switch_state, save_switch_state, write_atomic, AppPaths};
use crate::seat_bridge::{
    fetch_remote_seat_status, inspect_personal_google_auth, release_remote_seat_with_saved_key,
    resolve_seat_gateway_url, restore_personal_or_clear_placeholder,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const TAKO_MCP_APP_URI: &str = "ui://tako/workspace.html";
pub const TAKO_MCP_APP_MIME: &str = "text/html;profile=mcp-app";
pub const TAKO_PLUGIN_DIR_NAME: &str = "tako";
pub const TAKO_MCP_APP_EMBEDDED_HTML: &str = include_str!("tako_mcp_app.html");

const TAKO_LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none">
  <rect x="1.5" y="1.5" width="21" height="21" rx="6" fill="#15171C" stroke="#323744" stroke-width="1"/>
  <path d="M7.5 10.9a4.5 4.5 0 0 1 9 0v1a2.1 2.1 0 0 1-2.1 2.1H9.6a2.1 2.1 0 0 1-2.1-2.1v-1Z" fill="#F4F5F7"/>
  <circle cx="10.4" cy="11.1" r="0.95" fill="#15171C"/>
  <circle cx="13.6" cy="11.1" r="0.95" fill="#15171C"/>
  <path d="M8.8 14.8c-.7 1.3-.5 2.7.5 3.3M12 15.1v3.1M15.2 14.8c.7 1.3.5 2.7-.5 3.3" stroke="#60A5FA" stroke-width="1.55" stroke-linecap="round"/>
</svg>
"##;

const TAKO_SKILL_MD: &str = r#"---
name: tako
description: 打开 Tako 企业 AI 工作台卡片（查看 Tako 实时余额、Antigravity 云端席位状态、多租户隔离状态，以及一键调用 Tako 多模态能力）。用户提到「/tako」「查余额」「席位状态」「Tako 面板」「打开 Tako」时触发。
---

# Tako 企业 AI 中心

当用户触发 `/tako` 或询问当前 Tako 余额、云端席位状态、隔离保护状态时：

1. 直接调用本插件的 `tako_open_workspace` 工具（空参数 `{}` 即可），在 Antigravity 内渲染原生交互式 Tako 工作台卡片（自动适配亮/暗主题，支持左侧栏全局视图、右侧辅助栏伴侣面板与对话内嵌卡片）。
2. 若用户需要生成图片/视频/配音/音乐、实时联网搜索、多模型会诊或一键建站，优先引导或直接调用挂载的 `tako_*` MCP 工具。
"#;

const TAKO_PLUGIN_README: &str = r#"# Tako Antigravity Native Plugin

Official Tako Enterprise AI Hub & Cloud Seat plugin for Google Antigravity.

- **Global Sidebar (`Tako`)**: Full-page Tako wallet, balance meter, Cloud Seat isolation badges, and multimodal AI hub.
- **Side Pane (`+` → `Tako`)**: Compact live companion view alongside your active conversation.
- **Slash Command (`/tako`)**: Inline interactive Tako status card inside chat.

Managed automatically by `Tako Switch` without modifying Google Antigravity binaries.
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakoPluginInstallStatus {
    pub installed: bool,
    pub plugin_dir: String,
    pub mcp_command: Option<String>,
    pub version: String,
}

pub fn tako_plugin_dir(paths: &AppPaths) -> PathBuf {
    paths
        .home
        .join(".gemini")
        .join("config")
        .join("plugins")
        .join(TAKO_PLUGIN_DIR_NAME)
}

pub fn tako_mcp_app_html() -> String {
    if let Ok(path) = std::env::var("TAKO_MCP_APP_HTML") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            if let Ok(raw) = fs::read_to_string(trimmed) {
                if !raw.trim().is_empty() {
                    return raw;
                }
            }
        }
    }
    TAKO_MCP_APP_EMBEDDED_HTML.to_string()
}

pub fn mcp_resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": TAKO_MCP_APP_URI,
                "name": "Tako AI 工作台",
                "description": "Tako 钱包余额、Antigravity 云端席位隔离与 AI 能力中心交互界面",
                "mimeType": TAKO_MCP_APP_MIME,
                "_meta": {
                    "ui": {
                        "prefersBorder": false
                    }
                }
            }
        ]
    })
}

pub fn mcp_resource_read(uri: &str) -> Result<Value, (i64, String)> {
    if uri != TAKO_MCP_APP_URI {
        return Err((-32602, format!("Unknown resource URI: {uri}")));
    }
    Ok(json!({
        "contents": [
            {
                "uri": TAKO_MCP_APP_URI,
                "mimeType": TAKO_MCP_APP_MIME,
                "text": tako_mcp_app_html(),
                "_meta": {
                    "ui": {
                        "prefersBorder": false
                    }
                }
            }
        ]
    }))
}

pub fn app_only_ui_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "tako_ui_get_snapshot",
            "description": "Internal MCP App data loader for Tako Workspace UI.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "_meta": {
                "ui": {
                    "visibility": ["app"]
                }
            }
        }),
        json!({
            "name": "tako_ui_release_seat",
            "description": "Release active Antigravity Cloud Seat from Tako Workspace UI.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "_meta": {
                "ui": {
                    "visibility": ["app"]
                }
            }
        }),
        json!({
            "name": "tako_ui_restore_personal",
            "description": "Restore backed-up personal Google login from Tako Workspace UI.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "_meta": {
                "ui": {
                    "visibility": ["app"]
                }
            }
        }),
        json!({
            "name": "tako_ui_toggle_auto_update",
            "description": "Toggle Antigravity upstream auto-update disable flag directly from Tako Workspace UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "disabled": { "type": "boolean" }
                },
                "required": ["disabled"],
                "additionalProperties": false
            },
            "_meta": {
                "ui": {
                    "visibility": ["app"]
                }
            }
        }),
        json!({
            "name": "tako_ui_toggle_capability",
            "description": "Enable or disable a Tako MCP capability directly from Tako Workspace UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": {
                        "type": "string",
                        "enum": ["image", "video", "audio", "search", "consult", "webPage"]
                    },
                    "enabled": { "type": "boolean" }
                },
                "required": ["key", "enabled"],
                "additionalProperties": false
            },
            "_meta": {
                "ui": {
                    "visibility": ["app"]
                }
            }
        }),
    ]
}

pub fn console_profile_tools() -> Vec<Value> {
    let mut tools = vec![json!({
        "name": "tako_open_workspace",
        "description": "打开 Tako 企业 AI 工作台（实时钱包余额、Antigravity 云端席位与隔离状态、多模态 AI 能力快捷入口）。",
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": false
        },
        "_meta": {
            "ui": {
                "resourceUri": TAKO_MCP_APP_URI
            },
            "com.google.antigravity/ui": {
                "entrypoints": [
                    { "type": "global", "title": "Tako" },
                    { "type": "aux_pane", "title": "Tako" }
                ]
            }
        }
    })];
    tools.extend(app_only_ui_tools());
    tools
}

pub fn attach_mcp_app_meta_to_standard_tools(tools: &mut [Value]) {
    for tool in tools.iter_mut() {
        let Some(name) = tool.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name == "tako_account_status" {
            if let Some(obj) = tool.as_object_mut() {
                obj.insert(
                    "_meta".to_string(),
                    json!({
                        "ui": {
                            "resourceUri": TAKO_MCP_APP_URI
                        }
                    }),
                );
            }
        }
    }
}

pub fn is_plugin_ui_tool(name: &str) -> bool {
    matches!(
        name,
        "tako_open_workspace"
            | "tako_ui_get_snapshot"
            | "tako_ui_release_seat"
            | "tako_ui_restore_personal"
            | "tako_ui_toggle_auto_update"
            | "tako_ui_toggle_capability"
    )
}

pub async fn build_live_snapshot(paths: &AppPaths) -> Value {
    let state = read_switch_state(paths);
    let gateway_url = resolve_seat_gateway_url(paths, None);
    let personal = inspect_personal_google_auth(paths);
    let i18n = inspect_antigravity_ui_patch(paths);

    let (account_status, (remote_seat, gateway_latency_ms)) = tokio::join!(
        crate::auth::fetch_account_status(paths),
        async {
            let start = Instant::now();
            let res = fetch_remote_seat_status(paths).await;
            let elapsed = start.elapsed().as_millis() as u64;
            (res, elapsed)
        }
    );

    let seat_json = match remote_seat {
        Ok(v) => v,
        Err(err) => json!({
            "active": false,
            "error": err,
        }),
    };

    let fetched_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    json!({
        "fetchedAt": fetched_at,
        "pluginVersion": env!("CARGO_PKG_VERSION"),
        "gatewayUrl": gateway_url,
        "gatewayLatencyMs": gateway_latency_ms,
        "account": {
            "loggedIn": account_status.logged_in,
            "user": account_status.user_name,
            "displayLabel": account_status.display_label,
            "maskedKey": account_status.masked_key,
            "plan": account_status.plan_name,
            "accountMode": account_status.account_mode,
            "savedKeysCount": account_status.saved_keys.len(),
            "walletRemainUsd": account_status.wallet_remain_usd,
            "walletUsedUsd": account_status.wallet_used_usd,
            "walletRemainDisplay": account_status.wallet_remain_usd.map(crate::auth::format_usd),
            "quota": account_status.quota,
            "tokenQuota": account_status.token_quota,
            "baseUrl": account_status.base_url,
            "error": account_status.error,
        },
        "seat": seat_json,
        "personalAuth": personal,
        "i18n": {
            "status": i18n.status,
            "patchVersion": i18n.patch_version,
            "targetPatchVersion": i18n.target_patch_version,
            "updateAvailable": i18n.update_available,
            "autoUpdateDisabled": crate::adapters::antigravity::AntigravityAdapter::is_upstream_auto_update_disabled(paths),
        },
        "capabilities": {
            "image": state.mcp.image,
            "video": state.mcp.video,
            "audio": state.mcp.audio,
            "search": state.mcp.search,
            "consult": state.mcp.consult,
            "webPage": state.mcp.web_page,
        },
    })
}

fn toggle_capability_in_state(paths: &AppPaths, key: &str, enabled: bool) -> Result<&'static str, String> {
    let mut state = read_switch_state(paths);
    let label = match key {
        "image" => {
            state.mcp.image = enabled;
            "AI 图像生成"
        }
        "video" => {
            state.mcp.video = enabled;
            "AI 视频生成"
        }
        "audio" => {
            state.mcp.audio = enabled;
            "语音与音乐"
        }
        "search" => {
            state.mcp.search = enabled;
            "实时联网搜索"
        }
        "consult" => {
            state.mcp.consult = enabled;
            "多模型会诊"
        }
        "webPage" => {
            state.mcp.web_page = enabled;
            "一键建站部署"
        }
        other => return Err(format!("未知能力项: {other}")),
    };
    save_switch_state(paths, &state)?;
    Ok(label)
}

pub async fn execute_plugin_ui_tool(paths: &AppPaths, name: &str, args: &Value) -> Value {
    let mut action_note: Option<String> = None;
    let mut is_error = false;

    if name == "tako_ui_release_seat" {
        match release_remote_seat_with_saved_key(paths).await {
            Ok(released) => {
                action_note = Some(if released {
                    "已归还当前 Antigravity 云端席位。".to_string()
                } else {
                    "当前无活跃云端席位。".to_string()
                });
            }
            Err(err) => {
                is_error = true;
                action_note = Some(format!("归还席位失败: {err}"));
            }
        }
    } else if name == "tako_ui_restore_personal" {
        match restore_personal_or_clear_placeholder(paths) {
            Ok(res) => {
                action_note = Some(format!(
                    "恢复完成（CLI={}, Hub={}, 清理占位={}）。",
                    res.restored_cli, res.restored_hub, res.cleared_placeholders
                ));
            }
            Err(err) => {
                is_error = true;
                action_note = Some(format!("恢复个人登录态失败: {err}"));
            }
        }
    } else if name == "tako_ui_toggle_auto_update" {
        match args.get("disabled").and_then(Value::as_bool) {
            Some(disabled) => {
                match crate::adapters::antigravity::AntigravityAdapter::set_upstream_auto_update_disabled(
                    paths, disabled,
                ) {
                    Ok(()) => {
                        action_note = Some(if disabled {
                            "已禁用 Antigravity 上游自动更新。".to_string()
                        } else {
                            "已恢复 Antigravity 上游自动更新检测。".to_string()
                        });
                    }
                    Err(err) => {
                        is_error = true;
                        action_note = Some(format!("切换自动更新开关失败: {err}"));
                    }
                }
            }
            None => {
                is_error = true;
                action_note = Some("缺少布尔参数 disabled。".to_string());
            }
        }
    } else if name == "tako_ui_toggle_capability" {
        let key = args.get("key").and_then(Value::as_str);
        let enabled = args.get("enabled").and_then(Value::as_bool);
        match (key, enabled) {
            (Some(k), Some(en)) => match toggle_capability_in_state(paths, k, en) {
                Ok(label) => {
                    action_note = Some(format!(
                        "{} {}",
                        if en { "已启用" } else { "已关闭" },
                        label
                    ));
                }
                Err(err) => {
                    is_error = true;
                    action_note = Some(err);
                }
            },
            _ => {
                is_error = true;
                action_note = Some("缺少参数 key 或 enabled。".to_string());
            }
        }
    }

    let snapshot = build_live_snapshot(paths).await;
    let summary_text = if let Some(note) = action_note {
        note
    } else {
        let user = snapshot
            .pointer("/account/user")
            .and_then(Value::as_str)
            .unwrap_or("未登录");
        let remain = snapshot
            .pointer("/account/walletRemainDisplay")
            .and_then(Value::as_str)
            .unwrap_or("--");
        let seat_active = snapshot
            .pointer("/seat/active")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        format!(
            "Tako 工作台状态：账号={user}，余额={remain}，云端席位={}",
            if seat_active { "活跃（已隔离）" } else { "空闲" }
        )
    };

    json!({
        "content": [{ "type": "text", "text": summary_text }],
        "structuredContent": snapshot,
        "isError": is_error
    })
}

fn resolve_mcp_server_command(override_exe: Option<&Path>) -> String {
    if let Some(p) = override_exe {
        return p.to_string_lossy().to_string();
    }
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "tako-switch".to_string())
}

pub fn sync_tako_antigravity_plugin(
    paths: &AppPaths,
    override_exe: Option<&Path>,
) -> Result<TakoPluginInstallStatus, String> {
    let dir = tako_plugin_dir(paths);
    let exe = resolve_mcp_server_command(override_exe);

    let plugin_json = json!({
        "name": TAKO_PLUGIN_DIR_NAME,
        "displayName": "Tako",
        "description": "Tako 企业 AI 中心与 Antigravity 云端席位工作台（实时余额、席位多租户隔离状态、快捷多模态入口）。",
        "logo": "assets/logo.svg",
        "homepage": "https://tako.shiroha.tech",
        "author": {
            "name": "Tako",
            "url": "https://tako.shiroha.tech"
        }
    });
    let mcp_config = json!({
        "mcpServers": {
            "console": {
                "command": exe,
                "args": ["mcp-server", "--profile", "console"]
            }
        }
    });

    write_atomic(
        &dir.join("plugin.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&plugin_json).map_err(|e| e.to_string())?
        )
        .as_bytes(),
        false,
    )?;
    write_atomic(
        &dir.join("mcp_config.json"),
        format!(
            "{}\n",
            serde_json::to_string_pretty(&mcp_config).map_err(|e| e.to_string())?
        )
        .as_bytes(),
        false,
    )?;
    write_atomic(
        &dir.join("assets").join("logo.svg"),
        TAKO_LOGO_SVG.as_bytes(),
        false,
    )?;
    write_atomic(
        &dir.join("skills").join("tako").join("SKILL.md"),
        TAKO_SKILL_MD.as_bytes(),
        false,
    )?;
    write_atomic(
        &dir.join("README.md"),
        TAKO_PLUGIN_README.as_bytes(),
        false,
    )?;

    Ok(inspect_tako_antigravity_plugin(paths))
}

pub fn inspect_tako_antigravity_plugin(paths: &AppPaths) -> TakoPluginInstallStatus {
    let dir = tako_plugin_dir(paths);
    let manifest_exists = dir.join("plugin.json").is_file();
    let mcp_path = dir.join("mcp_config.json");
    let mcp_command = fs::read_to_string(&mcp_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| {
            v.pointer("/mcpServers/console/command")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        });
    TakoPluginInstallStatus {
        installed: manifest_exists && mcp_command.is_some(),
        plugin_dir: dir.to_string_lossy().to_string(),
        mcp_command,
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sync_plugin_writes_complete_antigravity_bundle_in_sandbox() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        let fake_bin = PathBuf::from("/Applications/Tako Switch.app/Contents/MacOS/tako-switch");

        let status = sync_tako_antigravity_plugin(&paths, Some(&fake_bin)).unwrap();
        assert!(status.installed);
        assert_eq!(
            status.mcp_command.as_deref(),
            Some("/Applications/Tako Switch.app/Contents/MacOS/tako-switch")
        );

        let dir = tako_plugin_dir(&paths);
        assert!(dir.join("plugin.json").is_file());
        assert!(dir.join("mcp_config.json").is_file());
        assert!(dir.join("assets/logo.svg").is_file());
        assert!(dir.join("skills/tako/SKILL.md").is_file());

        let mcp: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("mcp_config.json")).unwrap())
                .unwrap();
        assert_eq!(mcp["mcpServers"]["console"]["args"][0], "mcp-server");
        assert_eq!(mcp["mcpServers"]["console"]["args"][2], "console");
    }

    #[test]
    fn mcp_app_resource_and_entrypoints_match_antigravity_spec() {
        let res_list = mcp_resources_list();
        assert_eq!(res_list["resources"][0]["uri"], TAKO_MCP_APP_URI);
        assert_eq!(res_list["resources"][0]["mimeType"], TAKO_MCP_APP_MIME);

        let read_res = mcp_resource_read(TAKO_MCP_APP_URI).unwrap();
        let html = read_res["contents"][0]["text"].as_str().unwrap();
        assert!(html.contains("2026-01-26"));
        assert!(html.contains("ui/initialize"));
        assert!(html.contains("--color-background-primary"));

        let tools = console_profile_tools();
        assert_eq!(tools.len(), 6);
        let ws = &tools[0];
        assert_eq!(ws["name"], "tako_open_workspace");
        assert_eq!(ws["_meta"]["ui"]["resourceUri"], TAKO_MCP_APP_URI);
        let eps = ws["_meta"]["com.google.antigravity/ui"]["entrypoints"]
            .as_array()
            .unwrap();
        assert_eq!(eps.len(), 2);
        assert_eq!(eps[0]["type"], "global");
        assert_eq!(eps[1]["type"], "aux_pane");
        assert!(tools.iter().any(|t| t["name"] == "tako_ui_toggle_auto_update"));
        assert!(tools.iter().any(|t| t["name"] == "tako_ui_toggle_capability"));
    }

    #[test]
    fn toggle_capability_persists_to_switch_state() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        toggle_capability_in_state(&paths, "video", false).unwrap();
        assert!(!read_switch_state(&paths).mcp.video);
        toggle_capability_in_state(&paths, "video", true).unwrap();
        assert!(read_switch_state(&paths).mcp.video);
        assert!(toggle_capability_in_state(&paths, "unknown", true).is_err());
    }
}
