use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshPrivacySettings {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_git_orgs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_path_patterns: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshHubSettings {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeshConfigFile {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_device_id")]
    pub device_id: String,
    #[serde(default = "default_max_hops")]
    pub max_hops: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy: Option<MeshPrivacySettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<MeshHubSettings>,
}

fn default_true() -> bool {
    true
}

fn default_max_hops() -> u32 {
    3
}

fn default_device_id() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "local-device".to_string())
}

impl Default for MeshConfigFile {
    fn default() -> Self {
        Self {
            enabled: true,
            device_id: default_device_id(),
            max_hops: 3,
            privacy: None,
            hub: None,
        }
    }
}

pub fn resolve_tako_home() -> PathBuf {
    if let Ok(explicit) = std::env::var("TAKO_HOME") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".tako")
}

pub fn mesh_config_path(tako_home: &Path) -> PathBuf {
    tako_home.join("mesh.json")
}

pub fn load_mesh_config_from(tako_home: &Path) -> MeshConfigFile {
    let path = mesh_config_path(tako_home);
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => MeshConfigFile::default(),
    }
}

pub fn save_mesh_config_to(tako_home: &Path, cfg: &MeshConfigFile) -> Result<(), String> {
    fs::create_dir_all(tako_home).map_err(|e| format!("failed to create ~/.tako: {e}"))?;
    let path = mesh_config_path(tako_home);
    let text = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("failed to serialize mesh.json: {e}"))?;
    fs::write(&path, format!("{text}\n"))
        .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn resolve_tako_cli_invocation(tako_home: &Path) -> Option<(PathBuf, Vec<String>)> {
    let bun_name = if cfg!(windows) { "bun.exe" } else { "bun" };
    let bun_bin = tako_home.join("bun").join("bin").join(bun_name);
    let entry_js = tako_home
        .join("cli")
        .join("node_modules")
        .join("tako-cli")
        .join("dist")
        .join("index.js");
    if bun_bin.is_file() && entry_js.is_file() {
        return Some((bun_bin, vec![entry_js.to_string_lossy().into_owned()]));
    }
    let wrapper_name = if cfg!(windows) { "tako.cmd" } else { "tako" };
    let wrapper = tako_home.join("bin").join(wrapper_name);
    if wrapper.is_file() {
        return Some((wrapper, Vec::new()));
    }
    None
}

fn run_tako_cli_json(tako_home: &Path, sub_args: &[&str]) -> Result<Value, String> {
    let (program, mut args) = resolve_tako_cli_invocation(tako_home)
        .ok_or_else(|| "Tako CLI is not installed under ~/.tako".to_string())?;
    args.extend(sub_args.iter().map(|s| (*s).to_string()));
    let mut cmd = Command::new(program);
    cmd.args(&args).env("TAKO_HOME", tako_home);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("failed to execute tako-cli: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("tako-cli exited with status {}", output.status)
        } else {
            stderr
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(stdout.trim())
        .map_err(|e| format!("invalid JSON from tako-cli: {e}"))
}

#[tauri::command]
pub async fn get_tako_mesh_status() -> Result<Value, String> {
    let tako_home = resolve_tako_home();
    let cfg = load_mesh_config_from(&tako_home);
    match run_tako_cli_json(&tako_home, &["mesh", "status"]) {
        Ok(val) => Ok(val),
        Err(cli_err) => Ok(serde_json::json!({
            "ok": true,
            "cliReady": false,
            "cliNotice": cli_err,
            "enabled": cfg.enabled,
            "deviceId": cfg.device_id,
            "hubConfigured": cfg.hub.as_ref().map(|h| !h.url.is_empty()).unwrap_or(false),
            "hubUrl": cfg.hub.as_ref().map(|h| h.url.clone()),
            "allowedGitOrgs": cfg.privacy.map(|p| p.allowed_git_orgs).unwrap_or_default(),
        })),
    }
}

#[tauri::command]
pub async fn list_tako_mesh_sessions() -> Result<Value, String> {
    let tako_home = resolve_tako_home();
    run_tako_cli_json(&tako_home, &["mesh", "list", "--json"])
}

#[tauri::command]
pub async fn set_tako_mesh_enabled(enabled: bool, sync_clients: Option<bool>) -> Result<Value, String> {
    let tako_home = resolve_tako_home();
    let mut cfg = load_mesh_config_from(&tako_home);
    cfg.enabled = enabled;
    save_mesh_config_to(&tako_home, &cfg)?;

    let mut sync_report = Value::Null;
    if sync_clients.unwrap_or(true) && resolve_tako_cli_invocation(&tako_home).is_some() {
        let mode = if enabled { "sync" } else { "unsync" };
        if let Ok(rep) = run_tako_cli_json(&tako_home, &["plugin", mode, "--only", "tako-mesh", "--json"]) {
            sync_report = rep;
        }
    }
    Ok(serde_json::json!({
        "ok": true,
        "enabled": cfg.enabled,
        "syncReport": sync_report,
    }))
}

#[tauri::command]
pub async fn configure_tako_mesh_hub(
    url: Option<String>,
    token_file: Option<String>,
    allowed_git_orgs: Option<Vec<String>>,
) -> Result<Value, String> {
    let tako_home = resolve_tako_home();
    let mut cfg = load_mesh_config_from(&tako_home);
    if let Some(raw_url) = url {
        let trimmed = raw_url.trim().to_string();
        if trimmed.is_empty() {
            cfg.hub = None;
        } else {
            cfg.hub = Some(MeshHubSettings {
                url: trimmed,
                token_file: token_file.filter(|s| !s.trim().is_empty()),
                token_env: None,
                poll_interval_ms: Some(5000),
            });
        }
    }
    if let Some(orgs) = allowed_git_orgs {
        let existing_excludes = cfg
            .privacy
            .map(|p| p.exclude_path_patterns)
            .unwrap_or_default();
        cfg.privacy = Some(MeshPrivacySettings {
            allowed_git_orgs: orgs,
            exclude_path_patterns: existing_excludes,
        });
    }
    save_mesh_config_to(&tako_home, &cfg)?;
    serde_json::to_value(&cfg).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_config_round_trip_preserves_privacy_and_hub_without_plaintext_secrets() {
        let tmp = std::env::temp_dir().join(format!("tako-switch-mesh-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let cfg = MeshConfigFile {
            enabled: true,
            device_id: "mac-workstation".to_string(),
            max_hops: 3,
            privacy: Some(MeshPrivacySettings {
                allowed_git_orgs: vec!["tako-dev".to_string(), "barrierml".to_string()],
                exclude_path_patterns: vec!["**/private-corp/**".to_string()],
            }),
            hub: Some(MeshHubSettings {
                url: "https://hub.example.com/api/mesh".to_string(),
                token_file: Some("~/.config/mesh/token".to_string()),
                token_env: None,
                poll_interval_ms: Some(5000),
            }),
        };

        save_mesh_config_to(&tmp, &cfg).unwrap();
        let loaded = load_mesh_config_from(&tmp);
        assert!(loaded.enabled);
        assert_eq!(loaded.device_id, "mac-workstation");
        assert_eq!(loaded.privacy.unwrap().allowed_git_orgs.len(), 2);
        assert_eq!(
            loaded.hub.unwrap().token_file.as_deref(),
            Some("~/.config/mesh/token")
        );

        let _ = fs::remove_dir_all(&tmp);
    }
}
