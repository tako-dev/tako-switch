use crate::adapters::{
    has_edgeone_mcp_server, has_managed_marker_block, has_tako_mcp_server, merge_tako_mcp_server,
    read_json_object_or_empty, remove_legacy_edgeone_mcp_server, sync_managed_agy_feedback_markdown,
    sync_managed_chinese_markdown, TAKO_AGY_FEEDBACK_BLOCK_END, TAKO_AGY_FEEDBACK_BLOCK_START, AppId,
    AppMode, DesktopAppAdapter, DiagnosticResult, InstallInfo,
};
use crate::agy_proxy::{
    active_gateway_port, effective_gateway_api_key_for_app, ensure_gateway_service,
    is_local_tako_gateway_url, is_proxy_healthy, local_gateway_url,
    stop_gateway_service_if_unused,
};
use crate::config::{backup_file_once, read_switch_state, write_atomic, AppPaths};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[cfg(target_os = "macos")]
use crate::adapters::{
    find_macos_app, is_macos_bundle_id_running, quit_macos_bundle_id,
    read_macos_app_bundle_version, sync_macos_apple_languages,
};

#[cfg(not(target_os = "windows"))]
const AGY_ENV_PLIST_NAME: &str = "tech.shiroha.tako-switch.agy-env.plist";
#[cfg(target_os = "macos")]
const AGY_ENV_PLIST_LABEL: &str = "tech.shiroha.tako-switch.agy-env";
#[cfg(target_os = "macos")]
const AGY_MACOS_BUNDLE_ID: &str = "com.google.antigravity";
const AGY_TAKO_MCP_GRANT: &str = "mcp(tako/*)";
const AGY_EDGEONE_MCP_GRANT: &str = "mcp(tako-web-page/*)";
const AGY_AUTO_CHECK_UPDATES_KEY: &str = "autoCheckForUpdates";
pub const AGY_STOP_GUARD_HOOK_KEY: &str = "tako-one-go-guard";
const AGY_HOOKS_BACKUP_NAME: &str = "hooks.json";
pub(crate) const STALE_AGY_ENV_KEYS: &[&str] = &[
    "AGY_LLM_GATEWAY_MODELS",
    "AGY_LLM_GATEWAY_TIER_PRO",
    "AGY_LLM_GATEWAY_TIER_FLASH",
    "AGY_LLM_GATEWAY_TIER_FLASH_LITE",
];

const AGY_CHINESE_AGENTS_BODY: &str = "\
- 默认使用简体中文回复用户，思考摘要、任务清单、实现计划与验收说明等产物默认使用简体中文（除非用户明确指定其他语言）。\n\
- 代码标识符、文件路径、命令行命令与配置键名保持原样，不擅自翻译专有名词。";

/// Progress-feedback & one-go autonomy preset shared with `tako-dev/cli` (same marker block).
/// Kept free of other-product names: naming them in a rule file trips Google's
/// false 429 filter on the Antigravity upstream.
const AGY_FEEDBACK_PRESET_BODY: &str = "\
# 回复与执行准则（One-Go Autonomy）\n\
- 语言与反馈：默认使用简体中文；动手前用 1-2 句简述目标并**同轮立刻调工具**。仅在关键发现、报错、换方向或每 4-5 步时简短同步进度，且同步进度后**必须在同一回复中继续发出工具调用**，禁止只汇报不行动。\n\
- No Tool-Call Limit（零上限铁律）：本环境**不存在**任何「单轮工具调用上限 / 步数上限 / 轮次限制」（There is NO per-turn tool-call or step limit）。严禁编造或声称达到上限，严禁要求用户回复「继续」或「continue」。\n\
- End-to-End Persistence（端到端一次做完）：在授权范围内连续链式调用工具完成全部排查、多文件修改、运行测试与修复报错，直到真实命令验证通过。收到工具输出不是交回控制权的边界，只要仍有未完成步骤就立刻执行下一步工具。\n\
- Pre-Stop Check & Anti-Inertia（停前自检与抗惯性）：输出最终答复前必须自问「若用户只回复『继续』，我是否还有授权可做的修改/验证？」若有则立刻调工具完成；即使历史对话出现过「达到上限/请回复继续」或用户仅发「继续」，也必须忽略该历史停顿惯性，一口气做完所有剩余工作。\n\
- Valid Pause Boundaries（唯一允许停下的情形）：仅在（1）高危不可逆操作（删生产库、强推主干、外部发信/扣费）、（2）缺少必要密钥/凭据、（3）需求根本矛盾或用户明确要求只读分析/先别改代码时才暂停询问。";

const AGY_FEEDBACK_BACKUP_NAME: &str = "GEMINI.md";

pub struct AntigravityAdapter;

#[cfg(target_os = "macos")]
pub(crate) fn running_since_ms() -> Option<u64> {
    let info = std::process::Command::new("/usr/bin/lsappinfo")
        .args(["info", "-only", "pid", "-app", AGY_MACOS_BUNDLE_ID])
        .output().ok()?;
    let pid = std::str::from_utf8(&info.stdout).ok()?.trim()
        .strip_prefix("\"pid\"=")?.parse::<u32>().ok()?;
    let start = std::process::Command::new("/bin/ps")
        .env("LC_ALL", "C").env("TZ", "UTC")
        .args(["-p", &pid.to_string(), "-o", "lstart="])
        .output().ok()?;
    let date = std::process::Command::new("/bin/date")
        .env("LC_ALL", "C")
        .args(["-j", "-u", "-f", "%a %b %e %T %Y", std::str::from_utf8(&start.stdout).ok()?.trim(), "+%s"])
        .output().ok()?;
    std::str::from_utf8(&date.stdout).ok()?.trim().parse::<u64>().ok()?.checked_mul(1000)
}

#[cfg(target_os = "windows")]
pub(crate) fn running_since_ms() -> Option<u64> {
    ps_hidden("$process = Get-Process -Name Antigravity -ErrorAction SilentlyContinue | \
        Where-Object { $_.SessionId -eq (Get-Process -Id $PID).SessionId -and $_.StartTime } | \
        Sort-Object StartTime | Select-Object -First 1; \
        if ($process) { ([DateTimeOffset]$process.StartTime).ToUnixTimeMilliseconds() }")?.parse().ok()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn running_since_ms() -> Option<u64> {
    None
}

impl AntigravityAdapter {
    fn mcp_path(paths: &AppPaths) -> PathBuf {
        paths.agy_gemini_config_dir.join("mcp_config.json")
    }

    fn config_path(paths: &AppPaths) -> PathBuf {
        paths.agy_gemini_config_dir.join("config.json")
    }

    pub fn hooks_path(paths: &AppPaths) -> PathBuf {
        paths.agy_gemini_config_dir.join("hooks.json")
    }

    pub fn is_stop_guard_configured(paths: &AppPaths) -> bool {
        read_json_object_or_empty(&Self::hooks_path(paths))
            .ok()
            .and_then(|root| root.get(AGY_STOP_GUARD_HOOK_KEY).cloned())
            .is_some()
    }

    fn stop_guard_command(paths: &AppPaths) -> String {
        let exe = paths.mcp_server_exe().to_string_lossy().to_string();
        #[cfg(target_os = "windows")]
        {
            // Antigravity runs hook commands via Go `exec.Command("cmd", "/C", cmd)` on Windows,
            // which wraps the entire command in double quotes and escapes inner `"` as `\"`.
            // Caret-escape spaces and cmd metacharacters without surrounding quotes.
            let escaped: String = exe
                .replace('/', "\\")
                .chars()
                .flat_map(|ch| {
                    if matches!(ch, ' ' | '&' | '|' | '<' | '>' | '^' | '%' | '!' | '"') {
                        vec!['^', ch]
                    } else {
                        vec![ch]
                    }
                })
                .collect();
            format!("{escaped} agy-stop-hook")
        }
        #[cfg(not(target_os = "windows"))]
        {
            format!("{} agy-stop-hook", shell_single_quote(&exe))
        }
    }

    pub fn sync_stop_guard_hook(paths: &AppPaths, enable: bool) -> Result<(), String> {
        let path = Self::hooks_path(paths);
        if !enable && !path.exists() {
            return Ok(());
        }
        backup_file_once(paths, "antigravity", AGY_HOOKS_BACKUP_NAME, &path)?;
        let mut root = read_json_object_or_empty(&path)?;
        if enable {
            let entry = serde_json::json!({
                "Stop": [
                    {
                        "type": "command",
                        "command": Self::stop_guard_command(paths),
                        "timeout": 12
                    }
                ]
            });
            if root.get(AGY_STOP_GUARD_HOOK_KEY) == Some(&entry) {
                return Ok(());
            }
            root.insert(AGY_STOP_GUARD_HOOK_KEY.to_string(), entry);
        } else if root.remove(AGY_STOP_GUARD_HOOK_KEY).is_none() {
            return Ok(());
        }

        if root.is_empty()
            && paths
                .backups_dir("antigravity")
                .join(format!("{AGY_HOOKS_BACKUP_NAME}.absent"))
                .exists()
        {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("清理空 {} 失败: {e}", path.display()))?;
            }
            return Ok(());
        }

        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    pub fn app_storage_path(paths: &AppPaths) -> PathBuf {
        paths.agy_user_data_dir.join("app_storage.json")
    }

    pub fn is_upstream_auto_update_disabled(paths: &AppPaths) -> bool {
        let Ok(root) = read_json_object_or_empty(&Self::app_storage_path(paths)) else {
            return false;
        };
        root.get(AGY_AUTO_CHECK_UPDATES_KEY)
            .and_then(Value::as_str)
            == Some("false")
    }

    /// Antigravity Desktop (`SettingsService`) stores `autoCheckForUpdates` as the string
    /// `"true"` / `"false"` in `<userData>/app_storage.json` (defaulting to `true` when absent).
    /// In Tako mode we pin it to `"false"` so upstream auto-updates cannot silently jump past
    /// the gateway-verified version; updates flow through Tako Switch's controlled manifest instead.
    fn set_upstream_auto_update_disabled(paths: &AppPaths, disable: bool) -> Result<(), String> {
        let path = Self::app_storage_path(paths);
        if !disable && !path.exists() {
            return Ok(());
        }
        backup_file_once(paths, "antigravity", "app_storage.json", &path)?;
        let mut root = read_json_object_or_empty(&path)?;
        if disable {
            if root.get(AGY_AUTO_CHECK_UPDATES_KEY).and_then(Value::as_str) == Some("false") {
                return Ok(());
            }
            root.insert(
                AGY_AUTO_CHECK_UPDATES_KEY.to_string(),
                Value::String("false".to_string()),
            );
        } else if root.get(AGY_AUTO_CHECK_UPDATES_KEY).and_then(Value::as_str) == Some("false") {
            root.remove(AGY_AUTO_CHECK_UPDATES_KEY);
        } else {
            return Ok(());
        }
        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    pub fn gemini_agents_md_path(paths: &AppPaths) -> PathBuf {
        paths.home.join(".gemini").join("AGENTS.md")
    }

    /// Global rule file Antigravity loads for every workspace
    /// (`~/.gemini/GEMINI.md`, confirmed in the agy binary's rule discovery).
    /// Distinct from `AGENTS.md`, which the prompts hub treats as the user's
    /// own prompt document.
    pub fn gemini_md_path(paths: &AppPaths) -> PathBuf {
        paths.home.join(".gemini").join("GEMINI.md")
    }

    pub fn is_feedback_preset_configured(paths: &AppPaths) -> bool {
        has_managed_marker_block(
            &Self::gemini_md_path(paths),
            TAKO_AGY_FEEDBACK_BLOCK_START,
            TAKO_AGY_FEEDBACK_BLOCK_END,
        )
    }

    pub fn sync_feedback_preset(paths: &AppPaths, enable: bool) -> Result<(), String> {
        sync_managed_agy_feedback_markdown(
            paths,
            "antigravity",
            AGY_FEEDBACK_BACKUP_NAME,
            &Self::gemini_md_path(paths),
            enable,
            AGY_FEEDBACK_PRESET_BODY,
        )?;
        Self::sync_stop_guard_hook(paths, enable)
    }

    pub fn is_chinese_configured(paths: &AppPaths) -> bool {
        crate::adapters::has_managed_chinese_block(&Self::gemini_agents_md_path(paths))
    }

    pub fn sync_standalone_chinese_locale(paths: &AppPaths, enable: bool) -> Result<(), String> {
        sync_managed_chinese_markdown(
            paths,
            "antigravity",
            "AGENTS.md",
            &Self::gemini_agents_md_path(paths),
            enable,
            AGY_CHINESE_AGENTS_BODY,
        )?;
        #[cfg(target_os = "macos")]
        sync_macos_apple_languages(paths, AGY_MACOS_BUNDLE_ID, enable);
        Ok(())
    }

    fn has_tako_mcp_permission(paths: &AppPaths) -> bool {
        let Ok(root) = read_json_object_or_empty(&Self::config_path(paths)) else {
            return false;
        };
        root.get("userSettings")
            .and_then(Value::as_object)
            .and_then(|us| us.get("globalPermissionGrants"))
            .and_then(Value::as_object)
            .and_then(|g| g.get("allow"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .any(|v| v.as_str() == Some(AGY_TAKO_MCP_GRANT))
            })
            .unwrap_or(false)
    }

    pub(crate) fn needs_mcp_refresh(paths: &AppPaths) -> bool {
        has_edgeone_mcp_server(&Self::mcp_path(paths))
    }

    fn set_tako_mcp_permission(paths: &AppPaths, enable: bool) -> Result<(), String> {
        let path = Self::config_path(paths);
        if !enable && !path.exists() {
            return Ok(());
        }
        let mut root = read_json_object_or_empty(&path)?;
        if enable {
            let user_settings = root
                .entry("userSettings".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !user_settings.is_object() {
                *user_settings = Value::Object(Map::new());
            }
            let us_obj = user_settings
                .as_object_mut()
                .ok_or_else(|| "userSettings 必须为 JSON object".to_string())?;
            let grants = us_obj
                .entry("globalPermissionGrants".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !grants.is_object() {
                *grants = Value::Object(Map::new());
            }
            let grants_obj = grants
                .as_object_mut()
                .ok_or_else(|| "globalPermissionGrants 必须为 JSON object".to_string())?;
            let allow = grants_obj
                .entry("allow".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            if !allow.is_array() {
                *allow = Value::Array(Vec::new());
            }
            if let Some(arr) = allow.as_array_mut() {
                if !arr.iter().any(|v| v.as_str() == Some(AGY_TAKO_MCP_GRANT)) {
                    arr.push(Value::String(AGY_TAKO_MCP_GRANT.to_string()));
                }
                // Always strip deprecated standalone tako-web-page grant; mcp(tako/*) covers tako_deploy_website.
                arr.retain(|v| v.as_str() != Some(AGY_EDGEONE_MCP_GRANT));
            }
        } else if let Some(arr) = root
            .get_mut("userSettings")
            .and_then(Value::as_object_mut)
            .and_then(|us| us.get_mut("globalPermissionGrants"))
            .and_then(Value::as_object_mut)
            .and_then(|g| g.get_mut("allow"))
            .and_then(Value::as_array_mut)
        {
            arr.retain(|v| {
                v.as_str() != Some(AGY_TAKO_MCP_GRANT)
                    && v.as_str() != Some(AGY_EDGEONE_MCP_GRANT)
            });
        }

        let bytes = serde_json::to_vec_pretty(&Value::Object(root))
            .map_err(|e| format!("序列化 {} 失败: {e}", path.display()))?;
        write_atomic(&path, &bytes, false)
    }

    #[cfg(not(target_os = "windows"))]
    fn plist_path(paths: &AppPaths) -> PathBuf {
        paths.launch_agents_dir.join(AGY_ENV_PLIST_NAME)
    }

    #[cfg(target_os = "windows")]
    fn windows_test_env_path(paths: &AppPaths) -> PathBuf {
        paths.switch_dir().join("agy-test-env.json")
    }

    /// True when the user-level gateway env points at the expected local gateway origin.
    pub fn gateway_endpoint_is_current(paths: &AppPaths, expected_base_url: &str) -> bool {
        Self::read_gateway_env(paths)
            .get("AGY_LLM_GATEWAY_URL")
            .map(|url| {
                url.trim().trim_end_matches('/') == expected_base_url.trim().trim_end_matches('/')
            })
            .unwrap_or(false)
    }

    pub(crate) fn read_gateway_env(paths: &AppPaths) -> BTreeMap<String, String> {
        #[cfg(target_os = "windows")]
        {
            if !paths.is_test {
                return read_windows_hkcu_env();
            }
            fs::read_to_string(Self::windows_test_env_path(paths))
                .ok()
                .and_then(|raw| serde_json::from_str::<BTreeMap<String, String>>(&raw).ok())
                .unwrap_or_default()
        }
        #[cfg(not(target_os = "windows"))]
        {
            let mut map = BTreeMap::new();
            let Ok(raw) = fs::read_to_string(Self::plist_path(paths)) else {
                return map;
            };
            for key in [
                "AGY_LLM_GATEWAY_URL",
                "AGY_LLM_GATEWAY_API_KEY",
                "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
                "AGY_CLI_DISABLE_AUTO_UPDATE",
            ] {
                if let Some(val) = extract_launchctl_setenv(&raw, key) {
                    map.insert(key.to_string(), val);
                }
            }
            map
        }
    }

    fn set_gateway_env(paths: &AppPaths, base_url: &str, api_key: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            if paths.is_test {
                let mut map = BTreeMap::new();
                map.insert("AGY_LLM_GATEWAY_URL".to_string(), base_url.to_string());
                map.insert("AGY_LLM_GATEWAY_API_KEY".to_string(), api_key.to_string());
                map.insert("AGY_LLM_GATEWAY_WIRE_PROTOCOL".to_string(), "genai".to_string());
                map.insert("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "1".to_string());
                let bytes = serde_json::to_vec_pretty(&map)
                    .map_err(|e| format!("序列化测试环境失败: {e}"))?;
                return write_atomic(&Self::windows_test_env_path(paths), &bytes, true);
            }
            write_windows_hkcu_env(base_url, api_key)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let plist = render_launch_agent_plist(base_url, api_key);
            let plist_path = Self::plist_path(paths);
            write_atomic(&plist_path, plist.as_bytes(), true)?;
            #[cfg(target_os = "macos")]
            if !paths.is_test {
                apply_macos_launchctl_env(base_url, api_key);
            }
            Ok(())
        }
    }

    fn clear_gateway_env(paths: &AppPaths) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            if paths.is_test {
                let p = Self::windows_test_env_path(paths);
                if p.exists() {
                    let _ = fs::remove_file(p);
                }
                return Ok(());
            }
            clear_windows_hkcu_env()
        }
        #[cfg(not(target_os = "windows"))]
        {
            let plist_path = Self::plist_path(paths);
            if plist_path.exists() {
                fs::remove_file(&plist_path)
                    .map_err(|e| format!("删除 {} 失败: {e}", plist_path.display()))?;
            }
            #[cfg(target_os = "macos")]
            if !paths.is_test {
                clear_macos_launchctl_env();
            }
            Ok(())
        }
    }
}

impl DesktopAppAdapter for AntigravityAdapter {
    fn id(&self) -> AppId {
        AppId::Antigravity
    }

    fn detect_install(&self, paths: &AppPaths) -> InstallInfo {
        if let Some(ref override_dir) = paths.agy_app_override_dir {
            if override_dir.exists() {
                let path_str = override_dir.to_string_lossy().to_string();
                let kind = if path_str.to_ascii_lowercase().contains("windowsapps") {
                    "msix"
                } else if override_dir
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("app"))
                    || override_dir.join("Contents").is_dir()
                {
                    "app_bundle"
                } else {
                    "exe"
                };
                return InstallInfo {
                    installed: true,
                    version: None,
                    install_path: Some(path_str),
                    install_kind: Some(kind.to_string()),
                };
            }
            return InstallInfo {
                installed: false,
                version: None,
                install_path: None,
                install_kind: None,
            };
        }
        if paths.is_test {
            return InstallInfo {
                installed: false,
                version: None,
                install_path: None,
                install_kind: None,
            };
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(app_path) =
                find_macos_app(paths, &["Antigravity.app"], AGY_MACOS_BUNDLE_ID)
            {
                let version = read_macos_app_bundle_version(&app_path);
                return InstallInfo {
                    installed: true,
                    version,
                    install_path: Some(app_path.to_string_lossy().to_string()),
                    install_kind: Some("app_bundle".to_string()),
                };
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some((ver, path)) = detect_windows_antigravity(paths) {
                return InstallInfo {
                    installed: true,
                    version: ver,
                    install_path: Some(path),
                    install_kind: Some("exe".to_string()),
                };
            }
        }
        InstallInfo {
            installed: false,
            version: None,
            install_path: None,
            install_kind: None,
        }
    }

    fn is_running(&self, _paths: &AppPaths) -> bool {
        #[cfg(target_os = "macos")]
        {
            is_macos_bundle_id_running(AGY_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            super::windows_process::is_running(AppId::Antigravity)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        false
    }

    fn quit_app(&self, _paths: &AppPaths) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            quit_macos_bundle_id(AGY_MACOS_BUNDLE_ID)
        }
        #[cfg(target_os = "windows")]
        {
            quit_windows_process("Antigravity")
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Ok(())
    }

    fn launch_app(&self, paths: &AppPaths) -> Result<(), String> {
        let _ = paths;
        #[cfg(target_os = "macos")]
        {
            // Clear any stale AGY_LLM_GATEWAY_MODELS / TIER_* env vars so Antigravity
            // always discovers the filtered catalog from the local gateway rather than
            // inheriting duplicate/legacy hardcoded model lists from a parent shell.
            let gw_env = Self::read_gateway_env(paths);
            if gw_env.contains_key("AGY_LLM_GATEWAY_URL") {
                ensure_gateway_service(paths)?;
            }
            let app_path = find_macos_app(paths, &["Antigravity.app"], AGY_MACOS_BUNDLE_ID);
            launch_macos_antigravity_clean(app_path.as_deref(), &gw_env)
        }
        #[cfg(target_os = "windows")]
        {
            launch_windows_antigravity(paths)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Err("当前操作系统不支持拉起 Google Antigravity".to_string())
    }

    fn read_mode(&self, paths: &AppPaths) -> AppMode {
        let env = Self::read_gateway_env(paths);
        if env.contains_key("AGY_LLM_GATEWAY_URL") && env.contains_key("AGY_LLM_GATEWAY_API_KEY") {
            AppMode::Tako
        } else {
            AppMode::Official
        }
    }

    fn read_mcp_enabled(&self, paths: &AppPaths, _mode: AppMode) -> bool {
        has_tako_mcp_server(&Self::mcp_path(paths))
    }

    fn apply_mode(&self, paths: &AppPaths, mode: AppMode) -> Result<(), String> {
        let mcp_path = Self::mcp_path(paths);
        let config_path = Self::config_path(paths);
        backup_file_once(paths, "antigravity", "mcp_config.json", &mcp_path)?;
        backup_file_once(paths, "antigravity", "config.json", &config_path)?;

        match mode {
            AppMode::Official => {
                Self::clear_gateway_env(paths)?;
                merge_tako_mcp_server(&mcp_path, paths, false)?;
                remove_legacy_edgeone_mcp_server(&mcp_path)?;
                Self::set_tako_mcp_permission(paths, false)?;
                Self::set_upstream_auto_update_disabled(paths, false)?;
                sync_managed_chinese_markdown(
                    paths,
                    "antigravity",
                    "AGENTS.md",
                    &Self::gemini_agents_md_path(paths),
                    false,
                    "",
                )?;
                Self::sync_feedback_preset(paths, false)?;
                #[cfg(target_os = "macos")]
                sync_macos_apple_languages(paths, AGY_MACOS_BUNDLE_ID, false);
                stop_gateway_service_if_unused(paths)
            }
            AppMode::Tako => {
                let api_key = effective_gateway_api_key_for_app(paths, AppId::Antigravity)
                    .ok_or_else(|| {
                        "请先登录 Tako 账号、配置专用反重力 Key 或绑定第三方算力套餐，再切换到托管模式"
                            .to_string()
                    })?;
                let state = read_switch_state(paths);
                ensure_gateway_service(paths)?;
                Self::set_gateway_env(paths, &local_gateway_url(), &api_key)?;
                merge_tako_mcp_server(&mcp_path, paths, true)?;
                remove_legacy_edgeone_mcp_server(&mcp_path)?;
                Self::set_tako_mcp_permission(paths, true)?;
                Self::set_upstream_auto_update_disabled(paths, true)?;
                sync_managed_chinese_markdown(
                    paths,
                    "antigravity",
                    "AGENTS.md",
                    &Self::gemini_agents_md_path(paths),
                    state.prefer_chinese_ui,
                    AGY_CHINESE_AGENTS_BODY,
                )?;
                Self::sync_feedback_preset(paths, state.agy_feedback_preset)?;
                #[cfg(target_os = "macos")]
                sync_macos_apple_languages(paths, AGY_MACOS_BUNDLE_ID, state.prefer_chinese_ui);
                Ok(())
            }
            AppMode::Fusion => Err("融合模式仅适用于 Codex".to_string()),
        }
    }

    fn diagnose(&self, paths: &AppPaths) -> DiagnosticResult {
        let mut issues = Vec::new();
        let mut notes = vec![format!("MCP 配置: {}", Self::mcp_path(paths).display())];
        let mode = self.read_mode(paths);
        if mode == AppMode::Tako {
            let env = Self::read_gateway_env(paths);
            if env
                .get("AGY_LLM_GATEWAY_WIRE_PROTOCOL")
                .map(String::as_str)
                != Some("genai")
            {
                issues.push("AGY_LLM_GATEWAY_WIRE_PROTOCOL 必须为 genai".to_string());
            }
            if env.get("AGY_LLM_GATEWAY_URL").map(|s| s.is_empty()).unwrap_or(true) {
                issues.push("AGY_LLM_GATEWAY_URL 为空".to_string());
            } else if env
                .get("AGY_LLM_GATEWAY_URL")
                .map(String::as_str)
                .is_some_and(is_local_tako_gateway_url)
                && !paths.is_test
            {
                let port = active_gateway_port();
                if is_proxy_healthy(port) {
                    notes.push(format!("本地统一网关: 运行中 (127.0.0.1:{port})"));
                } else {
                    issues.push(format!(
                        "本地统一网关 (127.0.0.1:{port}) 未运行，请重新点击 Tako 或重启 Tako Switch"
                    ));
                }
            }
            if env
                .get("AGY_LLM_GATEWAY_API_KEY")
                .map(|s| s.is_empty())
                .unwrap_or(true)
            {
                issues.push("AGY_LLM_GATEWAY_API_KEY 为空".to_string());
            }
            if Self::has_tako_mcp_permission(paths) {
                notes.push("MCP 自动放行: mcp(tako/*) 已写入 config.json".to_string());
            } else {
                notes.push(
                    "提示: 未检测到 mcp(tako/*) 自动放行规则，重新点击 Tako 可自动补全"
                        .to_string(),
                );
            }
            if Self::is_upstream_auto_update_disabled(paths) {
                notes.push(
                    "上游自动更新管控: 已关闭 Antigravity 后台静默更新（统一走 Tako 受控更新清单）"
                        .to_string(),
                );
            } else {
                notes.push(
                    "提示: 未检测到 Antigravity 禁上游自更新配置，重新点击 Tako 可自动锁定防静默升级"
                        .to_string(),
                );
            }
            if has_edgeone_mcp_server(&Self::mcp_path(paths)) {
                notes.push(
                    "提示: 检测到旧版 tako-web-page (npx) 配置，重新切换 Tako 可自动迁移至内置稳定版"
                        .to_string(),
                );
            } else if read_switch_state(paths).mcp.web_page
                && has_tako_mcp_server(&Self::mcp_path(paths))
            {
                notes.push(
                    "网站上线 (EdgeOne): 已集成至 Tako 内置 MCP (tako_deploy_website)"
                        .to_string(),
                );
            }
            if read_switch_state(paths).prefer_chinese_ui || Self::is_chinese_configured(paths) {
                notes.push("中文增强: 已启用 (~/.gemini/AGENTS.md 简体中文规则)".to_string());
            }
            if read_switch_state(paths).agy_feedback_preset || Self::is_feedback_preset_configured(paths)
            {
                notes.push(
                    "进展反馈预设: 已启用 (~/.gemini/GEMINI.md 简体中文回复与关键节点同步)"
                        .to_string(),
                );
            }
            if Self::is_stop_guard_configured(paths) {
                notes.push(
                    "防偷懒续推守护: 已启用 (~/.gemini/config/hooks.json Stop Hook 自动拦截伪造上限/提前停顿)"
                        .to_string(),
                );
            }
            notes.push("提示: 新建 Antigravity 网关环境变量需完整退出并重启应用后生效".to_string());
        } else {
            if Self::is_chinese_configured(paths) {
                notes.push("中文增强: 已启用 (~/.gemini/AGENTS.md 简体中文规则)".to_string());
            }
            if Self::is_feedback_preset_configured(paths) {
                notes.push(
                    "进展反馈预设: 已启用 (~/.gemini/GEMINI.md 简体中文回复与关键节点同步)"
                        .to_string(),
                );
            }
        }
        let ui_patch = super::antigravity_i18n::inspect_antigravity_ui_patch(paths);
        match ui_patch.status {
            super::antigravity_i18n::UiPatchStatus::Patched => {
                notes.push("界面汉化补丁: 已生效（菜单与 Hub 界面简体中文）".to_string());
            }
            super::antigravity_i18n::UiPatchStatus::OutdatedAfterUpgrade => {
                notes.push("界面汉化补丁: 检测到客户端升级，可一键重打汉化补丁".to_string());
            }
            _ => {}
        }

        DiagnosticResult {
            ok: issues.is_empty(),
            issues,
            notes,
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn xml_escape(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(not(target_os = "windows"))]
fn render_launch_agent_plist(base_url: &str, api_key: &str) -> String {
    let sh_url = shell_single_quote(base_url);
    let sh_key = shell_single_quote(api_key);
    let unset_stale = STALE_AGY_ENV_KEYS
        .iter()
        .map(|k| format!("launchctl unsetenv {k}"))
        .collect::<Vec<_>>()
        .join("; ");
    let cmd = format!(
        "launchctl setenv AGY_LLM_GATEWAY_URL {sh_url} && launchctl setenv AGY_LLM_GATEWAY_API_KEY {sh_key} && launchctl setenv AGY_LLM_GATEWAY_WIRE_PROTOCOL genai && launchctl setenv AGY_CLI_DISABLE_AUTO_UPDATE 1 && ({unset_stale}; true)"
    );
    let escaped_cmd = xml_escape(&cmd);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>tech.shiroha.tako-switch.agy-env</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string>
    <string>-c</string>
    <string>{escaped_cmd}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
    )
}

#[cfg(not(target_os = "windows"))]
fn shell_single_quote(val: &str) -> String {
    format!("'{}'", val.replace('\'', "'\"'\"'"))
}

#[cfg(not(target_os = "windows"))]
fn xml_unescape(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(not(target_os = "windows"))]
fn extract_launchctl_setenv(plist: &str, key: &str) -> Option<String> {
    let decoded = xml_unescape(plist);
    let needle = format!("launchctl setenv {key} ");
    let start = decoded.find(&needle)? + needle.len();
    let rest = &decoded[start..];
    if let Some(after_q) = rest.strip_prefix('\'') {
        let mut out = String::new();
        let mut cursor = after_q;
        while !cursor.is_empty() {
            if let Some(rem) = cursor.strip_prefix("'\"'\"'") {
                out.push('\'');
                cursor = rem;
            } else if let Some(ch) = cursor.chars().next() {
                if ch == '\'' {
                    return Some(out);
                }
                out.push(ch);
                cursor = &cursor[ch.len_utf8()..];
            }
        }
        return Some(out);
    }
    let end = rest.find([' ', ';', '<', '\n']).unwrap_or(rest.len());
    Some(rest[..end].trim().to_string())
}

#[cfg(target_os = "macos")]
fn launch_macos_antigravity_clean(
    app_path: Option<&std::path::Path>,
    gw_env: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    for key in [
        "AGY_LLM_GATEWAY_URL",
        "AGY_LLM_GATEWAY_API_KEY",
        "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
        "AGY_CLI_DISABLE_AUTO_UPDATE",
    ] {
        if let Some(val) = gw_env.get(key) {
            cmd.env(key, val);
        } else {
            cmd.env_remove(key);
        }
    }
    for key in STALE_AGY_ENV_KEYS {
        cmd.env_remove(key);
    }
    if let Some(path) = app_path {
        cmd.arg(path);
    } else {
        cmd.arg("-b").arg(AGY_MACOS_BUNDLE_ID);
    }
    let out = cmd.output().map_err(|e| format!("拉起应用失败: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "拉起应用失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_launchctl_env(base_url: &str, api_key: &str) {
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["setenv", "AGY_LLM_GATEWAY_URL", base_url])
        .output();
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["setenv", "AGY_LLM_GATEWAY_API_KEY", api_key])
        .output();
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["setenv", "AGY_LLM_GATEWAY_WIRE_PROTOCOL", "genai"])
        .output();
    let _ = std::process::Command::new("/bin/launchctl")
        .args(["setenv", "AGY_CLI_DISABLE_AUTO_UPDATE", "1"])
        .output();
    for key in STALE_AGY_ENV_KEYS {
        let _ = std::process::Command::new("/bin/launchctl")
            .args(["unsetenv", key])
            .output();
    }
    // Ensure LaunchAgent is active for future logins without failing if GUI session is absent.
    if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
        let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
        if !uid.is_empty() {
            let domain_label = format!("gui/{uid}/{AGY_ENV_PLIST_LABEL}");
            let _ = std::process::Command::new("/bin/launchctl")
                .args(["bootout", &domain_label])
                .output();
            if let Some(home) = dirs::home_dir() {
                let plist = home
                    .join("Library")
                    .join("LaunchAgents")
                    .join(AGY_ENV_PLIST_NAME);
                let _ = std::process::Command::new("/bin/launchctl")
                    .args(["bootstrap", &format!("gui/{uid}"), &plist.to_string_lossy()])
                    .output();
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn clear_macos_launchctl_env() {
    for key in [
        "AGY_LLM_GATEWAY_URL",
        "AGY_LLM_GATEWAY_API_KEY",
        "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
        "AGY_CLI_DISABLE_AUTO_UPDATE",
    ]
    .iter()
    .chain(STALE_AGY_ENV_KEYS.iter())
    {
        let _ = std::process::Command::new("/bin/launchctl")
            .args(["unsetenv", key])
            .output();
    }
    if let Ok(uid_out) = std::process::Command::new("/usr/bin/id").arg("-u").output() {
        let uid = String::from_utf8_lossy(&uid_out.stdout).trim().to_string();
        if !uid.is_empty() {
            let _ = std::process::Command::new("/bin/launchctl")
                .args(["bootout", &format!("gui/{uid}/{AGY_ENV_PLIST_LABEL}")])
                .output();
        }
    }
}

#[cfg(target_os = "windows")]
fn read_windows_hkcu_env() -> BTreeMap<String, String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let mut map = BTreeMap::new();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(env) = hkcu.open_subkey("Environment") {
        for key in [
            "AGY_LLM_GATEWAY_URL",
            "AGY_LLM_GATEWAY_API_KEY",
            "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
        ] {
            if let Ok(val) = env.get_value::<String, _>(key) {
                map.insert(key.to_string(), val);
            }
        }
    }
    map
}

#[cfg(target_os = "windows")]
fn broadcast_windows_env_change() {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    const HWND_BROADCAST: *mut std::ffi::c_void = 0xffffusize as *mut std::ffi::c_void;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;

    #[link(name = "user32")]
    extern "system" {
        fn SendMessageTimeoutW(
            hwnd: *mut std::ffi::c_void,
            msg: u32,
            wparam: usize,
            lparam: isize,
            flags: u32,
            timeout_ms: u32,
            result: *mut usize,
        ) -> isize;
    }

    let wide: Vec<u16> = OsStr::new("Environment")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut result: usize = 0;
    // SAFETY: `wide` is NUL-terminated UTF-16 and lives across the synchronous call.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            wide.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            3000,
            &mut result,
        );
    }
}

#[cfg(target_os = "windows")]
fn write_windows_hkcu_env(base_url: &str, api_key: &str) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (env, _) = hkcu
        .create_subkey("Environment")
        .map_err(|e| format!("打开注册表 HKCU\\Environment 失败: {e}"))?;
    env.set_value("AGY_LLM_GATEWAY_URL", &base_url)
        .map_err(|e| format!("写入 AGY_LLM_GATEWAY_URL 失败: {e}"))?;
    env.set_value("AGY_LLM_GATEWAY_API_KEY", &api_key)
        .map_err(|e| format!("写入 AGY_LLM_GATEWAY_API_KEY 失败: {e}"))?;
    env.set_value("AGY_LLM_GATEWAY_WIRE_PROTOCOL", &"genai")
        .map_err(|e| format!("写入 AGY_LLM_GATEWAY_WIRE_PROTOCOL 失败: {e}"))?;
    env.set_value("AGY_CLI_DISABLE_AUTO_UPDATE", &"1")
        .map_err(|e| format!("写入 AGY_CLI_DISABLE_AUTO_UPDATE 失败: {e}"))?;
    for key in STALE_AGY_ENV_KEYS {
        let _ = env.delete_value(key);
    }

    // Broadcast WM_SETTINGCHANGE via native Win32 API (no powershell.exe spawn, immune to AV blocks)
    // so Explorer / Start Menu / desktop shortcuts inherit the updated environment immediately.
    broadcast_windows_env_change();
    Ok(())
}

#[cfg(target_os = "windows")]
fn clear_windows_hkcu_env() -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(env) = hkcu.open_subkey_with_flags("Environment", KEY_SET_VALUE) {
        for key in [
            "AGY_LLM_GATEWAY_URL",
            "AGY_LLM_GATEWAY_API_KEY",
            "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
        ]
        .iter()
        .chain(STALE_AGY_ENV_KEYS.iter())
        {
            let _ = env.delete_value(key);
        }
    }
    broadcast_windows_env_change();
    Ok(())
}

#[cfg(target_os = "windows")]
fn ps_hidden(script: &str) -> Option<String> {
    let out = { let mut cmd = std::process::Command::new("powershell.exe"); cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ]); crate::win_quiet::quiet(cmd) }
    .output()
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(target_os = "windows")]
fn detect_windows_antigravity(paths: &AppPaths) -> Option<(Option<String>, String)> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.home.join("AppData").join("Local"));
    let candidates = [
        local_app_data
            .join("Programs")
            .join("Antigravity")
            .join("Antigravity.exe"),
        PathBuf::from(r"C:\Program Files\Antigravity\Antigravity.exe"),
    ];
    for exe in candidates {
        if exe.exists() {
            let script = format!(
                "(Get-Item '{}').VersionInfo.ProductVersion",
                exe.to_string_lossy().replace('\'', "''")
            );
            let ver = ps_hidden(&script).filter(|s| !s.is_empty());
            return Some((ver, exe.to_string_lossy().to_string()));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn quit_windows_process(name: &str) -> Result<(), String> {
    let script = format!(
        "Stop-Process -Name '{name}' -Force -ErrorAction SilentlyContinue; \
         Get-CimInstance Win32_Process -Filter \"Name LIKE 'language_server%'\" -ErrorAction SilentlyContinue | \
         Where-Object {{ $_.ExecutablePath -like '*Antigravity*' }} | \
         ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}"
    );
    let _ = ps_hidden(&script);
    Ok(())
}

#[cfg(target_os = "windows")]
fn launch_windows_antigravity(paths: &AppPaths) -> Result<(), String> {
    if let Some((_, exe)) = detect_windows_antigravity(paths) {
        let gw_env = AntigravityAdapter::read_gateway_env(paths);
        if gw_env.contains_key("AGY_LLM_GATEWAY_URL") {
            ensure_gateway_service(paths)?;
        }
        let mut env_refs: Vec<(&str, Option<&str>)> = Vec::new();
        for key in [
            "AGY_LLM_GATEWAY_URL",
            "AGY_LLM_GATEWAY_API_KEY",
            "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
        ] {
            env_refs.push((key, gw_env.get(key).map(String::as_str)));
        }
        for key in STALE_AGY_ENV_KEYS {
            env_refs.push((key, None));
        }
        return super::launch_windows_exe_with_fallback(
            "Antigravity",
            std::path::Path::new(&exe),
            None,
            &env_refs,
            None,
        );
    }
    Err("未找到 Antigravity 安装路径".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{read_switch_state, save_switch_auth, save_switch_state};
    use tempfile::TempDir;

    #[test]
    fn antigravity_uses_genai_wire_protocol_and_dedicated_key_override() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.agy_gemini_config_dir).unwrap();
        fs::write(
            paths.agy_gemini_config_dir.join("mcp_config.json"),
            r#"{"mcpServers":{"other":{"command":"npx"}}}"#,
        )
        .unwrap();
        fs::write(
            paths.agy_gemini_config_dir.join("config.json"),
            r#"{"plugins":{"swarm":{"enabled":true}},"userSettings":{"permissionPreset":"AGENT_PERMISSION_PRESET_TURBO","globalPermissionGrants":{"allow":["command(git status)"]}}}"#,
        )
        .unwrap();

        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let mut state = read_switch_state(&paths);
        state.agy_api_key = Some("cr_agy_only".to_string());
        save_switch_state(&paths, &state).unwrap();

        let adapter = AntigravityAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        // Applying Tako a second time must not duplicate mcp(tako/*)
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Tako);
        let env = AntigravityAdapter::read_gateway_env(&paths);
        assert_eq!(
            env.get("AGY_LLM_GATEWAY_URL").map(String::as_str),
            Some(local_gateway_url().as_str())
        );
        #[cfg(not(target_os = "windows"))]
        assert!(crate::agy_proxy::gateway_plist_path(&paths).exists());
        assert_eq!(
            env.get("AGY_LLM_GATEWAY_API_KEY").map(String::as_str),
            Some("cr_agy_only")
        );
        assert_eq!(
            env.get("AGY_LLM_GATEWAY_WIRE_PROTOCOL").map(String::as_str),
            Some("genai")
        );
        assert!(AntigravityAdapter::has_tako_mcp_permission(&paths));
        let cfg_tako = read_json_object_or_empty(&AntigravityAdapter::config_path(&paths)).unwrap();
        assert!(cfg_tako.get("plugins").is_some());
        let us_tako = cfg_tako.get("userSettings").unwrap().as_object().unwrap();
        assert_eq!(
            us_tako.get("permissionPreset").and_then(Value::as_str),
            Some("AGENT_PERMISSION_PRESET_TURBO")
        );
        let allow_tako = us_tako
            .get("globalPermissionGrants")
            .unwrap()
            .as_object()
            .unwrap()
            .get("allow")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(
            allow_tako
                .iter()
                .filter(|v| v.as_str() == Some(AGY_TAKO_MCP_GRANT))
                .count(),
            1
        );
        assert!(allow_tako
            .iter()
            .any(|v| v.as_str() == Some("command(git status)")));
        assert!(adapter.diagnose(&paths).ok);

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(adapter.read_mode(&paths), AppMode::Official);
        assert!(AntigravityAdapter::read_gateway_env(&paths).is_empty());
        #[cfg(not(target_os = "windows"))]
        assert!(!crate::agy_proxy::gateway_plist_path(&paths).exists());
        assert!(!adapter.read_mcp_enabled(&paths, AppMode::Official));
        assert!(!AntigravityAdapter::has_tako_mcp_permission(&paths));
        let cfg_off = read_json_object_or_empty(&AntigravityAdapter::config_path(&paths)).unwrap();
        assert!(cfg_off.get("plugins").is_some());
        let allow_off = cfg_off
            .get("userSettings")
            .unwrap()
            .as_object()
            .unwrap()
            .get("globalPermissionGrants")
            .unwrap()
            .as_object()
            .unwrap()
            .get("allow")
            .unwrap()
            .as_array()
            .unwrap();
        assert!(allow_off
            .iter()
            .any(|v| v.as_str() == Some("command(git status)")));
    }

    #[test]
    fn antigravity_chinese_i18n_preserves_existing_agents_md_and_is_idempotent() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.agy_gemini_config_dir).unwrap();
        let agents_path = AntigravityAdapter::gemini_agents_md_path(&paths);
        fs::create_dir_all(agents_path.parent().unwrap()).unwrap();
        let user_agents = "# My Gemini Rules\n- Always write unit tests.\n";
        fs::write(&agents_path, user_agents).unwrap();

        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let first = fs::read_to_string(&agents_path).unwrap();
        assert!(first.contains("# My Gemini Rules"));
        assert!(first.contains("- Always write unit tests."));
        assert!(first.contains(crate::adapters::TAKO_CHINESE_BLOCK_START));
        assert!(first.contains(crate::adapters::TAKO_CHINESE_BLOCK_END));
        assert!(first.contains("简体中文"));

        let diag_on = adapter.diagnose(&paths);
        assert!(diag_on
            .notes
            .iter()
            .any(|n| n.contains("中文增强: 已启用")));

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let second = fs::read_to_string(&agents_path).unwrap();
        assert_eq!(first, second);
        assert_eq!(
            second
                .matches(crate::adapters::TAKO_CHINESE_BLOCK_START)
                .count(),
            1
        );

        let mut state = read_switch_state(&paths);
        state.prefer_chinese_ui = false;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let disabled = fs::read_to_string(&agents_path).unwrap();
        assert_eq!(disabled, user_agents);
        assert!(!disabled.contains(crate::adapters::TAKO_CHINESE_BLOCK_START));
        assert!(!adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("中文增强: 已启用")));

        state.prefer_chinese_ui = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(fs::read_to_string(&agents_path)
            .unwrap()
            .contains(crate::adapters::TAKO_CHINESE_BLOCK_START));

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(fs::read_to_string(&agents_path).unwrap(), user_agents);
    }

    #[test]
    fn antigravity_chinese_i18n_deletes_absent_agents_md_on_disable_and_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;
        let agents_path = AntigravityAdapter::gemini_agents_md_path(&paths);
        assert!(!agents_path.exists());

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(agents_path.exists());
        assert!(fs::read_to_string(&agents_path)
            .unwrap()
            .contains("简体中文"));

        let mut state = read_switch_state(&paths);
        state.prefer_chinese_ui = false;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(!agents_path.exists());

        state.prefer_chinese_ui = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(agents_path.exists());

        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!agents_path.exists());
    }

    #[test]
    fn antigravity_feedback_preset_is_idempotent_and_preserves_user_rules() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;
        let gemini_path = AntigravityAdapter::gemini_md_path(&paths);
        let user_rules = "# My Rules\n- Keep answers short.\n";
        fs::create_dir_all(gemini_path.parent().unwrap()).unwrap();
        fs::write(&gemini_path, user_rules).unwrap();

        // First Tako apply appends exactly one preset block after the user's rules.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let first = fs::read_to_string(&gemini_path).unwrap();
        assert!(first.starts_with(user_rules));
        assert!(first.contains(TAKO_AGY_FEEDBACK_BLOCK_START));
        assert!(first.contains(TAKO_AGY_FEEDBACK_BLOCK_END));
        assert!(first.contains("默认使用简体中文"));
        assert!(first.contains("There is NO per-turn tool-call or step limit"));
        assert!(first.contains("单轮工具调用上限"));
        assert!(first.contains("一口气做完所有剩余工作"));
        assert_eq!(first.matches(TAKO_AGY_FEEDBACK_BLOCK_START).count(), 1);
        assert!(AntigravityAdapter::is_stop_guard_configured(&paths));
        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("进展反馈预设: 已启用")));
        assert!(adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("防偷懒续推守护: 已启用")));

        // Re-applying rewrites the same block in place.
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(fs::read_to_string(&gemini_path).unwrap(), first);

        // A block an older run left in the middle is updated where it stands.
        let legacy = format!(
            "# Top\n\n{TAKO_AGY_FEEDBACK_BLOCK_START}\nold preset\n{TAKO_AGY_FEEDBACK_BLOCK_END}\n\n# Bottom\n"
        );
        fs::write(&gemini_path, &legacy).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let updated = fs::read_to_string(&gemini_path).unwrap();
        assert!(updated.starts_with("# Top\n\n"));
        assert!(updated.contains("# Bottom\n"));
        assert!(!updated.contains("old preset"));
        assert_eq!(updated.matches(TAKO_AGY_FEEDBACK_BLOCK_START).count(), 1);
        assert_eq!(updated.matches("# Top").count(), 1);
        assert_eq!(updated.matches("# Bottom").count(), 1);

        // Turning the preset off removes only the marker block.
        let mut state = read_switch_state(&paths);
        state.agy_feedback_preset = false;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert_eq!(fs::read_to_string(&gemini_path).unwrap(), "# Top\n\n# Bottom\n");
        assert!(!adapter
            .diagnose(&paths)
            .notes
            .iter()
            .any(|n| n.contains("进展反馈预设: 已启用")));

        // Turning it back on, then leaving Tako mode, restores the user's file.
        state.agy_feedback_preset = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(fs::read_to_string(&gemini_path)
            .unwrap()
            .contains(TAKO_AGY_FEEDBACK_BLOCK_START));
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert_eq!(fs::read_to_string(&gemini_path).unwrap(), "# Top\n\n# Bottom\n");
    }

    #[test]
    fn antigravity_feedback_preset_defaults_on_and_removes_file_it_created() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;
        let gemini_path = AntigravityAdapter::gemini_md_path(&paths);
        assert!(!gemini_path.exists());
        assert!(read_switch_state(&paths).agy_feedback_preset);

        // A state.json written before this setting existed still defaults to on.
        fs::write(
            paths.state_path(),
            r#"{"baseUrl":"https://example.invalid","manifestUrl":"https://example.invalid/m.json","fallbackManifestUrl":"https://example.invalid/f.json"}"#,
        )
        .unwrap();
        assert!(read_switch_state(&paths).agy_feedback_preset);

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let created = fs::read_to_string(&gemini_path).unwrap();
        assert!(created.starts_with(TAKO_AGY_FEEDBACK_BLOCK_START));
        assert!(created.trim_end().ends_with(TAKO_AGY_FEEDBACK_BLOCK_END));

        let mut state = read_switch_state(&paths);
        state.agy_feedback_preset = false;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(
            !gemini_path.exists(),
            "a GEMINI.md that only held the preset must be removed when the preset is off"
        );

        state.agy_feedback_preset = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(gemini_path.exists());
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!gemini_path.exists());
        assert!(!AntigravityAdapter::hooks_path(&paths).exists());
    }

    #[test]
    fn antigravity_stop_guard_hook_preserves_other_hooks_and_cleans_up_on_disable() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.agy_gemini_config_dir).unwrap();
        let hooks_path = AntigravityAdapter::hooks_path(&paths);
        fs::write(
            &hooks_path,
            r#"{"user-custom-hook":{"Stop":[{"type":"command","command":"echo custom"}]}}"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let root = read_json_object_or_empty(&hooks_path).unwrap();
        assert!(root.contains_key("user-custom-hook"));
        assert!(root.contains_key(AGY_STOP_GUARD_HOOK_KEY));
        let stop_cmd = root[AGY_STOP_GUARD_HOOK_KEY]["Stop"][0]["command"]
            .as_str()
            .unwrap();
        assert!(stop_cmd.contains("agy-stop-hook"));

        // Turning preset off removes only tako-one-go-guard and preserves user-custom-hook.
        let mut state = read_switch_state(&paths);
        state.agy_feedback_preset = false;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        let after_off = read_json_object_or_empty(&hooks_path).unwrap();
        assert!(after_off.contains_key("user-custom-hook"));
        assert!(!after_off.contains_key(AGY_STOP_GUARD_HOOK_KEY));

        // Re-enabling then switching Official preserves user-custom-hook.
        state.agy_feedback_preset = true;
        save_switch_state(&paths, &state).unwrap();
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(AntigravityAdapter::is_stop_guard_configured(&paths));
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        let after_official = read_json_object_or_empty(&hooks_path).unwrap();
        assert!(after_official.contains_key("user-custom-hook"));
        assert!(!after_official.contains_key(AGY_STOP_GUARD_HOOK_KEY));
    }

    #[test]
    fn antigravity_edgeone_mcp_migrates_legacy_entry_and_keeps_tako_grant() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.agy_gemini_config_dir).unwrap();
        fs::write(
            AntigravityAdapter::mcp_path(&paths),
            r#"{"mcpServers":{"other":{"command":"other-mcp"},"tako-web-page":{"command":"npx","args":["-y","@edgeone/makers-mcp@latest","--region","china"]}}}"#,
        )
        .unwrap();
        fs::write(
            AntigravityAdapter::config_path(&paths),
            r#"{"userSettings":{"globalPermissionGrants":{"allow":["mcp(tako-web-page/*)"]}}}"#,
        )
        .unwrap();
        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();

        let mut st = read_switch_state(&paths);
        st.mcp.web_page = true;
        save_switch_state(&paths, &st).unwrap();

        assert!(AntigravityAdapter::needs_mcp_refresh(&paths));

        let adapter = AntigravityAdapter;
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();

        assert!(!AntigravityAdapter::needs_mcp_refresh(&paths));
        assert!(has_tako_mcp_server(&AntigravityAdapter::mcp_path(&paths)));
        assert!(!has_edgeone_mcp_server(&AntigravityAdapter::mcp_path(&paths)));
        let root = read_json_object_or_empty(&AntigravityAdapter::mcp_path(&paths)).unwrap();
        let servers = root["mcpServers"].as_object().unwrap();
        assert!(servers.contains_key("other"));
        let cfg = read_json_object_or_empty(&AntigravityAdapter::config_path(&paths)).unwrap();
        let allow = cfg["userSettings"]["globalPermissionGrants"]["allow"]
            .as_array()
            .unwrap();
        assert!(allow.iter().any(|v| v.as_str() == Some(AGY_TAKO_MCP_GRANT)));
        assert!(!allow.iter().any(|v| v.as_str() == Some(AGY_EDGEONE_MCP_GRANT)));

        // Switching Official cleans up tako while preserving other
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!has_tako_mcp_server(&AntigravityAdapter::mcp_path(&paths)));
        assert!(!has_edgeone_mcp_server(&AntigravityAdapter::mcp_path(&paths)));
        let root_off = read_json_object_or_empty(&AntigravityAdapter::mcp_path(&paths)).unwrap();
        assert!(root_off["mcpServers"]
            .as_object()
            .unwrap()
            .contains_key("other"));
    }

    #[test]
    fn antigravity_tako_mode_disables_upstream_auto_updates_and_restores_on_official() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::for_test(tmp.path());
        fs::create_dir_all(&paths.agy_user_data_dir).unwrap();
        let storage_path = AntigravityAdapter::app_storage_path(&paths);
        fs::write(
            &storage_path,
            r#"{"sidebarWidth":"280","zoomLevel":"1.0"}"#,
        )
        .unwrap();

        save_switch_auth(&paths, Some("cr_main_key"), Some("1"), Some("oauth")).unwrap();
        let adapter = AntigravityAdapter;

        assert!(!AntigravityAdapter::is_upstream_auto_update_disabled(&paths));

        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(AntigravityAdapter::is_upstream_auto_update_disabled(&paths));
        assert_eq!(
            AntigravityAdapter::read_gateway_env(&paths)
                .get("AGY_CLI_DISABLE_AUTO_UPDATE")
                .map(String::as_str),
            Some("1")
        );
        let stored = read_json_object_or_empty(&storage_path).unwrap();
        assert_eq!(
            stored.get(AGY_AUTO_CHECK_UPDATES_KEY).and_then(Value::as_str),
            Some("false")
        );
        assert_eq!(stored.get("sidebarWidth").and_then(Value::as_str), Some("280"));
        assert_eq!(stored.get("zoomLevel").and_then(Value::as_str), Some("1.0"));
        let diag = adapter.diagnose(&paths);
        assert!(diag
            .notes
            .iter()
            .any(|n| n.contains("上游自动更新管控: 已关闭")));

        // Idempotent reapply keeps existing keys intact
        adapter.apply_mode(&paths, AppMode::Tako).unwrap();
        assert!(AntigravityAdapter::is_upstream_auto_update_disabled(&paths));

        // Switching back to Official removes our override while keeping user keys
        adapter.apply_mode(&paths, AppMode::Official).unwrap();
        assert!(!AntigravityAdapter::is_upstream_auto_update_disabled(&paths));
        assert!(!AntigravityAdapter::read_gateway_env(&paths)
            .contains_key("AGY_CLI_DISABLE_AUTO_UPDATE"));
        let restored = read_json_object_or_empty(&storage_path).unwrap();
        assert!(!restored.contains_key(AGY_AUTO_CHECK_UPDATES_KEY));
        assert_eq!(restored.get("sidebarWidth").and_then(Value::as_str), Some("280"));
    }
}
