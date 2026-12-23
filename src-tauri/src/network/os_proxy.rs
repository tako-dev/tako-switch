//! OS-native system proxy and environment variable readers (macOS, Windows, Linux).

use std::collections::HashSet;

/// Raw OS system proxy settings (before redaction/liveness check).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawOsProxySettings {
    pub enabled: bool,
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub pac_url: Option<String>,
    pub bypass_list: Vec<String>,
}


/// Parse `scutil --proxy` output on macOS into structured proxy settings.
pub fn parse_macos_scutil_proxy(output: &str) -> RawOsProxySettings {
    let mut http_enable = false;
    let mut http_host: Option<String> = None;
    let mut http_port: Option<u16> = None;
    let mut https_enable = false;
    let mut https_host: Option<String> = None;
    let mut https_port: Option<u16> = None;
    let mut socks_enable = false;
    let mut socks_host: Option<String> = None;
    let mut socks_port: Option<u16> = None;
    let mut pac_enable = false;
    let mut pac_url: Option<String> = None;
    let mut bypass_list: Vec<String> = Vec::new();
    let mut in_exceptions = false;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if in_exceptions {
            if line == "}" {
                in_exceptions = false;
                continue;
            }
            if let Some((_, val)) = line.split_once(':') {
                let entry = val.trim();
                if !entry.is_empty() {
                    bypass_list.push(entry.to_string());
                }
            }
            continue;
        }
        if line.starts_with("ExceptionsList") && line.contains('{') {
            in_exceptions = true;
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "HTTPEnable" => http_enable = val == "1",
            "HTTPProxy" if !val.is_empty() => http_host = Some(val.to_string()),
            "HTTPPort" => http_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "HTTPSEnable" => https_enable = val == "1",
            "HTTPSProxy" if !val.is_empty() => https_host = Some(val.to_string()),
            "HTTPSPort" => https_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "SOCKSEnable" => socks_enable = val == "1",
            "SOCKSProxy" if !val.is_empty() => socks_host = Some(val.to_string()),
            "SOCKSPort" => socks_port = val.parse::<u16>().ok().filter(|p| *p > 0),
            "ProxyAutoConfigEnable" => pac_enable = val == "1",
            "ProxyAutoConfigURLString" if !val.is_empty() => pac_url = Some(val.to_string()),
            _ => {}
        }
    }

    let format_host_port = |scheme: &str, host: Option<String>, port: Option<u16>| -> Option<String> {
        let h = host?;
        if h.contains("://") {
            return Some(h);
        }
        let h_fmt = if h.contains(':') && !h.starts_with('[') {
            format!("[{h}]")
        } else {
            h
        };
        match port {
            Some(p) => Some(format!("{scheme}://{h_fmt}:{p}")),
            None => Some(format!("{scheme}://{h_fmt}")),
        }
    };

    let http_proxy = if http_enable {
        format_host_port("http", http_host, http_port)
    } else {
        None
    };
    let https_proxy = if https_enable {
        format_host_port("http", https_host, https_port)
    } else {
        None
    };
    let socks_proxy = if socks_enable {
        format_host_port("socks5", socks_host, socks_port)
    } else {
        None
    };
    let pac = if pac_enable { pac_url } else { None };
    let enabled =
        http_proxy.is_some() || https_proxy.is_some() || socks_proxy.is_some() || pac.is_some();

    RawOsProxySettings {
        enabled,
        http_proxy,
        https_proxy,
        socks_proxy,
        pac_url: pac,
        bypass_list,
    }
}

/// Parse Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings` values.
pub fn parse_windows_internet_settings(
    proxy_enable: bool,
    proxy_server: Option<&str>,
    proxy_override: Option<&str>,
    auto_config_url: Option<&str>,
) -> RawOsProxySettings {
    let mut http_proxy = None;
    let mut https_proxy = None;
    let mut socks_proxy = None;

    if proxy_enable {
        if let Some(raw) = proxy_server.map(str::trim).filter(|s| !s.is_empty()) {
            if raw.contains('=') {
                for entry in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    let Some((proto, addr)) = entry.split_once('=') else {
                        continue;
                    };
                    let proto = proto.trim().to_ascii_lowercase();
                    let addr = addr.trim();
                    if addr.is_empty() {
                        continue;
                    }
                    let with_scheme = |default_scheme: &str| {
                        if addr.contains("://") {
                            addr.to_string()
                        } else {
                            format!("{default_scheme}://{addr}")
                        }
                    };
                    match proto.as_str() {
                        "http" => http_proxy = Some(with_scheme("http")),
                        "https" => https_proxy = Some(with_scheme("http")),
                        "socks" | "socks5" => socks_proxy = Some(with_scheme("socks5")),
                        _ => {}
                    }
                }
            } else {
                let normalized = if raw.contains("://") {
                    raw.to_string()
                } else {
                    format!("http://{raw}")
                };
                http_proxy = Some(normalized.clone());
                https_proxy = Some(normalized);
            }
        }
    }

    let pac_url = auto_config_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let bypass_list: Vec<String> = proxy_override
        .unwrap_or_default()
        .split([';', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let enabled =
        http_proxy.is_some() || https_proxy.is_some() || socks_proxy.is_some() || pac_url.is_some();

    RawOsProxySettings {
        enabled,
        http_proxy,
        https_proxy,
        socks_proxy,
        pac_url,
        bypass_list,
    }
}

pub(crate) fn read_os_system_proxy_blocking(is_test: bool) -> RawOsProxySettings {
    if is_test {
        return RawOsProxySettings::default();
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("/usr/sbin/scutil")
            .arg("--proxy")
            .output()
        {
            if out.status.success() {
                return parse_macos_scutil_proxy(&String::from_utf8_lossy(&out.stdout));
            }
        }
        RawOsProxySettings::default()
    }
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(key) =
            hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings")
        else {
            return RawOsProxySettings::default();
        };
        let proxy_enable = key.get_value::<u32, _>("ProxyEnable").unwrap_or(0) != 0;
        let proxy_server = key.get_value::<String, _>("ProxyServer").ok();
        let proxy_override = key.get_value::<String, _>("ProxyOverride").ok();
        let auto_config_url = key.get_value::<String, _>("AutoConfigURL").ok();
        parse_windows_internet_settings(
            proxy_enable,
            proxy_server.as_deref(),
            proxy_override.as_deref(),
            auto_config_url.as_deref(),
        )
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        RawOsProxySettings::default()
    }
}

pub(crate) fn read_raw_env_proxies_blocking(
    is_test: bool,
    include_user_env: bool,
) -> Vec<(String, String, &'static str)> {
    const KEYS: &[&str] = &[
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
        "NO_PROXY",
        "no_proxy",
    ];
    let mut entries: Vec<(String, String, &'static str)> = Vec::new();
    let mut seen_upper: HashSet<String> = HashSet::new();

    for &k in KEYS {
        if let Ok(val) = std::env::var(k) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && seen_upper.insert(k.to_ascii_uppercase()) {
                entries.push((k.to_string(), trimmed.to_string(), "process"));
            }
        }
    }

    if !is_test && include_user_env {
        #[cfg(windows)]
        {
            use winreg::enums::HKEY_CURRENT_USER;
            use winreg::RegKey;
            if let Ok(env_key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment") {
                for &k in &["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"] {
                    if seen_upper.contains(k) {
                        continue;
                    }
                    if let Ok(val) = env_key.get_value::<String, _>(k) {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() && seen_upper.insert(k.to_string()) {
                            entries.push((k.to_string(), trimmed.to_string(), "user_env"));
                        }
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            for &k in &["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY", "NO_PROXY"] {
                if seen_upper.contains(k) {
                    continue;
                }
                if let Ok(out) = std::process::Command::new("/bin/launchctl")
                    .args(["getenv", k])
                    .output()
                {
                    if out.status.success() {
                        let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if !val.is_empty() && seen_upper.insert(k.to_string()) {
                            entries.push((k.to_string(), val, "user_env"));
                        }
                    }
                }
            }
        }
    }
    entries
}
