//! 远程命令规范化、硬黑名单、通配符凭据防护、风险分级器与输出脱敏。

use super::ExecRiskLevel;
use crate::remote_bridge::redact_uplink_secrets;

const SENSITIVE_NAMES: &[&str] = &[
    ".tako",
    "tako-switch",
    "device.json",
    "auth.json",
    ".ssh",
    "id_ed25519",
    "id_rsa",
    "id_ecdsa",
    ".aws",
    "credentials",
    "keychain",
    "login data",
    "local state",
    "key4.db",
    "logins.json",
    "cookies",
    "cookies.sqlite",
    "shadow",
];

const HIGH_RISK_BINS: &[&str] = &[
    "rm", "rmdir", "unlink", "kill", "killall", "pkill", "taskkill",
    "chmod", "chown", "chgrp", "launchctl", "systemctl", "sc", "reg",
    "brew", "winget", "choco", "apt", "apt-get", "mv", "cp", "sudo", "su",
    "defaults", "netsh", "crontab", "tee", "dd", "diskutil", "powershell",
    "pwsh", "python", "python3", "perl", "ruby", "node", "osascript", "curl", "wget",
];

const SHELL_INTERPRETERS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "python", "python3",
    "perl", "ruby", "node", "pwsh", "powershell", "cmd", "cmd.exe",
    "iex", "invoke-expression",
];

pub fn is_valid_pin(pin: &str) -> bool {
    if pin.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{00ad}'
                    | '\u{200b}'..='\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2060}'..='\u{206f}'
                    | '\u{feff}'
            )
    }) {
        return false;
    }
    let trimmed = pin.trim();
    let len = trimmed.chars().count();
    (4..=32).contains(&len)
}

/// 去除引号、反引号与 Windows `^` 转义并小写化：
/// - `backslash_to_slash = true` 保留 Windows 路径分隔形态（如 `C:\...\auth.json`、`hklm\sam`）
/// - `backslash_to_slash = false` 剥离所有 POSIX 词内反斜杠转义（如 `r\m`、`sh\utdown`、`id_r\sa`）
fn normalize_variant(cmd: &str, backslash_to_slash: bool) -> String {
    let mut out = String::with_capacity(cmd.len());
    for c in cmd.chars() {
        match c {
            '"' | '\'' | '`' | '^' => {}
            '\\' => {
                if backslash_to_slash {
                    out.push('/');
                }
            }
            _ => {
                for lc in c.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

fn token_basename(tok: &str) -> &str {
    let cleaned = tok.trim_matches(|c| matches!(c, '"' | '\'' | '(' | ')' | '{' | '}'));
    let after_slash = cleaned.rsplit(['/', '\\']).next().unwrap_or(cleaned);
    after_slash.trim_start_matches('\\')
}

fn is_home_or_root_target(tok: &str) -> bool {
    let t = tok.trim_matches(|c| matches!(c, '"' | '\'' | ' ')).to_ascii_lowercase();
    let t = t.replace('\\', "/");
    let stripped = t.trim_end_matches('/');
    matches!(
        t.as_str(),
        "/" | "/*" | "~" | "~/" | "~/*" | "$home" | "$home/" | "$home/*"
            | "${home}" | "${home}/" | "${home}/*" | "%userprofile%" | "%userprofile%/*"
            | "c:/" | "c:/*"
    ) || matches!(stripped, "/etc" | "/usr" | "/system" | "/bin" | "/sbin" | "/library")
}

/// 轻量通配符匹配（`*`、`?`、`[abc]`），用于拦截 `devic?.json` / `au*h.json` 等绕过。
pub(crate) fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (m, n) = (p.len(), t.len());
    if m > 64 {
        return false;
    }
    let mut dp = vec![vec![false; n + 1]; m + 1];
    dp[0][0] = true;
    for i in 1..=m {
        if p[i - 1] == '*' {
            dp[i][0] = dp[i - 1][0];
        }
    }
    let mut i = 1;
    while i <= m {
        if p[i - 1] == '[' {
            if let Some(close_rel) = p[i..].iter().position(|&c| c == ']') {
                let close = i + close_rel;
                let class = &p[i..close];
                let neg = class.first() == Some(&'!') || class.first() == Some(&'^');
                let chars = if neg { &class[1..] } else { class };
                for j in 1..=n {
                    let in_cls = chars.contains(&t[j - 1]);
                    if dp[i - 1][j - 1] && (if neg { !in_cls } else { in_cls }) {
                        dp[close + 1][j] = true;
                    }
                }
                i = close + 2;
                continue;
            }
        }
        for j in 1..=n {
            if p[i - 1] == '*' {
                dp[i][j] = dp[i - 1][j] || dp[i][j - 1];
            } else if p[i - 1] == '?' || p[i - 1] == t[j - 1] {
                dp[i][j] = dp[i - 1][j - 1];
            }
        }
        i += 1;
    }
    dp[m][n]
}

fn token_hits_sensitive_path(tok: &str) -> bool {
    let norm = tok.replace('\\', "/").to_ascii_lowercase();
    for seg in norm.split('/').filter(|s| !s.is_empty()) {
        if SENSITIVE_NAMES.contains(&seg) {
            return true;
        }
        if (seg.contains('*') || seg.contains('?') || seg.contains('['))
            && SENSITIVE_NAMES.iter().any(|target| glob_matches(seg, target))
        {
            return true;
        }
    }
    false
}

fn split_subcommands(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if matches!(ch, ';' | '|' | '&' | '\n' | '\r') {
            let t = cur.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

/// 永久硬黑名单（同时对 Windows 路径形态与 POSIX 去反斜杠转义形态做反混淆匹配，任一命中即拒绝）。
pub fn check_command_blacklist(cmd: &str) -> Option<&'static str> {
    for norm in [normalize_variant(cmd, true), normalize_variant(cmd, false)] {
        if let Some(reason) = check_blacklist_normalized(&norm, cmd) {
            return Some(reason);
        }
    }
    None
}

fn check_blacklist_normalized(norm: &str, cmd: &str) -> Option<&'static str> {
    let collapsed = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    let path_norm = collapsed.replace('\\', "/");

    let hard_substrings = [
        ("--no-preserve-root", "禁止绕过根目录保护"),
        ("mkfs", "禁止格式化文件系统"),
        ("diskutil erase", "禁止擦除磁盘"),
        ("diskutil zerodisk", "禁止清零磁盘"),
        ("diskutil partitiondisk", "禁止重写磁盘分区"),
        ("rd /s /q c:/", "禁止递归删除系统盘"),
        ("del /f /s /q c:/", "禁止递归删除系统盘"),
        ("of=/dev/", "禁止裸设备块写入"),
        ("find-generic-password", "禁止读取系统钥匙串密码"),
        ("find-internet-password", "禁止读取系统钥匙串密码"),
        ("dump-keychain", "禁止导出系统钥匙串"),
        ("login data", "禁止读取浏览器凭据库"),
        ("local state", "禁止读取浏览器密钥文件"),
        ("key4.db", "禁止读取浏览器密钥库"),
        ("logins.json", "禁止读取浏览器密码文件"),
        ("cookies.sqlite", "禁止读取浏览器 Cookie 数据库"),
        ("/cookies", "禁止读取浏览器 Cookie 数据库"),
        (".ssh/id_", "禁止读取 SSH 私钥"),
        ("id_ed25519", "禁止读取 SSH 私钥"),
        ("id_rsa", "禁止读取 SSH 私钥"),
        ("id_ecdsa", "禁止读取 SSH 私钥"),
        (".aws/credentials", "禁止读取云账号凭据"),
        ("auth.json", "禁止读取 Tako Switch 认证文件"),
        ("device.json", "禁止读取 Tako Switch 设备密钥文件"),
        ("/etc/shadow", "禁止读取系统密码哈希"),
        ("reg save hklm/sam", "禁止导出 Windows SAM 注册表"),
    ];
    for (pat, reason) in hard_substrings {
        if path_norm.contains(pat) || collapsed.contains(pat) {
            return Some(reason);
        }
    }

    let subcmds = split_subcommands(norm);
    let mut cd_home_or_root = false;

    for seg in &subcmds {
        let words: Vec<&str> = seg.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let bin = token_basename(words[0]);

        // 任何位置出现关机/重启/凭据导出/嵌套求值命令即拦截
        for w in &words {
            let base = token_basename(w);
            if matches!(base, "shutdown" | "reboot" | "halt" | "poweroff" | "cmdkey" | "vaultcmd") {
                return Some("禁止关机/重启或导出凭据库命令");
            }
            if matches!(base, "iex" | "invoke-expression") {
                return Some("禁止动态解码执行脚本");
            }
            if token_hits_sensitive_path(w) {
                return Some("禁止访问凭据、密钥库或 Tako Switch 敏感配置路径");
            }
        }

        if bin == "format" {
            return Some("禁止磁盘格式化命令");
        }
        if bin == "security" && words.iter().skip(1).any(|w| matches!(*w, "export" | "dump-keychain" | "find-generic-password" | "find-internet-password")) {
            return Some("禁止访问系统钥匙串");
        }
        if bin == "cd" && words.get(1).is_some_and(|w| is_home_or_root_target(w)) {
            cd_home_or_root = true;
        }
        if bin == "rm" {
            let recursive = words.iter().skip(1).any(|w| {
                *w == "--recursive" || (w.starts_with('-') && !w.starts_with("--") && w.contains('r'))
            });
            if recursive && words.iter().skip(1).any(|w| {
                is_home_or_root_target(w) || (cd_home_or_root && matches!(*w, "." | "./" | "*"))
            }) {
                return Some("禁止根目录或主目录递归删除");
            }
        }
        if bin == "find" && words.iter().skip(1).any(|w| *w == "-delete") {
            return Some("禁止使用 find -delete 批量删除");
        }
        if bin == "base64" && words.iter().skip(1).any(|w| matches!(*w, "-d" | "--decode")) {
            return Some("禁止 base64 解码绕过执行");
        }
        if matches!(bin, "powershell" | "pwsh")
            && words.iter().skip(1).any(|w| matches!(*w, "-encodedcommand" | "-enc" | "-ec" | "-e"))
        {
            return Some("禁止 PowerShell 编码命令执行");
        }
        if matches!(bin, "sh" | "bash" | "zsh" | "dash") && words.iter().skip(1).any(|w| *w == "-c") {
            return Some("禁止嵌套 Shell -c 命令执行");
        }
        if matches!(bin, "cmd" | "cmd.exe") && words.iter().skip(1).any(|w| *w == "/c") {
            return Some("禁止嵌套 cmd /c 命令执行");
        }
        if bin == "eval" {
            return Some("禁止 eval 动态求值执行");
        }
    }

    // 拦截下载后管道执行脚本
    if (collapsed.contains("curl ") || collapsed.contains("wget ")) && cmd.contains('|') {
        for after in norm.split('|').skip(1) {
            let bin = token_basename(after.split_whitespace().next().unwrap_or(""));
            if SHELL_INTERPRETERS.contains(&bin) {
                return Some("禁止远程下载并直接管道执行脚本");
            }
        }
    }
    None
}

fn is_ps_env_dump(args: &[&str]) -> bool {
    for raw in args {
        let a = raw.trim();
        if a == "-E" || a == "--environment" {
            return true;
        }
        if a.starts_with('-') {
            if a.contains('E') {
                return true;
            }
        } else if a.chars().all(|c| c.is_ascii_alphabetic()) && a.contains('e') {
            // BSD 风格 `ps e` / `ps eww` / `ps auxe` 会导出所有进程环境变量
            return true;
        }
    }
    false
}

/// 风险分级：只读白名单直通（不含任何 shell 元字符）；高危/含元字符/脚本解释器归 `HighRisk`；其余归 `Standard`。
pub fn classify_command_risk(cmd: &str) -> (ExecRiskLevel, &'static str) {
    let trimmed = cmd.trim();
    let has_shell_meta = [";", "&&", "||", "|", "`", "$(", ">", "<", "\n", "\r", "&"]
        .iter()
        .any(|m| trimmed.contains(m))
        || (cfg!(not(target_os = "windows")) && trimmed.contains('\\'));
    let path_norm = normalize_variant(trimmed, true);
    let unesc_norm = normalize_variant(trimmed, false);

    for norm in [&path_norm, &unesc_norm] {
        for seg in split_subcommands(norm) {
            let words: Vec<&str> = seg.split_whitespace().collect();
            if words.is_empty() {
                continue;
            }
            let bin = token_basename(words[0]);
            if HIGH_RISK_BINS.contains(&bin)
                || (bin == "npm" && words.get(1).is_some_and(|w| matches!(*w, "install" | "uninstall" | "i" | "ci")))
                || (matches!(bin, "pip" | "pip3") && words.get(1).is_some_and(|w| matches!(*w, "install" | "uninstall")))
            {
                return (ExecRiskLevel::HighRisk, "涉及文件修改、脚本执行、进程终止或系统变更");
            }
        }
    }
    if has_shell_meta {
        return (ExecRiskLevel::HighRisk, "包含管道/重定向/串联或反斜杠转义等 Shell 元字符，按高风险处理");
    }

    let raw_words: Vec<&str> = trimmed.split_whitespace().collect();
    let norm_words: Vec<&str> = path_norm.split_whitespace().collect();
    if let Some(&first_raw) = norm_words.first() {
        let first = token_basename(first_raw);
        let second = norm_words.get(1).copied().unwrap_or("");
        let is_readonly = matches!(
            first,
            "uname" | "sw_vers" | "uptime" | "df" | "whoami" | "hostname"
                | "ifconfig" | "ipconfig" | "tasklist" | "systeminfo" | "netstat"
                | "ping" | "date" | "id" | "pwd" | "arch" | "vm_stat" | "free" | "lsblk"
        ) || (first == "ps" && !is_ps_env_dump(&raw_words[1..]))
            || (first == "lsof" && second.starts_with("-i"))
            || (first == "sysctl" && !norm_words[1..].iter().any(|a| *a == "-w" || a.contains('=')))
            || (first == "scutil" && norm_words.len() == 2 && second == "--proxy");
        if is_readonly {
            return (ExecRiskLevel::Readonly, "只读系统诊断命令");
        }
    }
    (ExecRiskLevel::Standard, "常规终端命令需确认后执行")
}

/// 对远控命令输出和审计摘要进行二次脱敏（含 64 位十六进制密钥/哈希串打码）。
pub fn redact_remote_output(input: &str) -> String {
    let base = redact_uplink_secrets(input);
    redact_long_hex_secrets(&base)
}

fn redact_long_hex_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_hexdigit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            let len = i - start;
            let end_boundary = i == bytes.len() || !bytes[i].is_ascii_alphanumeric();
            if len >= 64 && end_boundary {
                out.push_str("[REDACTED_HEX]");
            } else {
                out.push_str(&input[start..i]);
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// 清理子进程继承的敏感凭据环境变量，防止远控命令借环境变量泄漏密钥。
pub fn scrub_sensitive_env(cmd: &mut tokio::process::Command) {
    for (k, _) in std::env::vars() {
        let up = k.to_ascii_uppercase();
        if up.starts_with("TAKO_")
            || up.contains("SECRET")
            || up.contains("TOKEN")
            || up.contains("API_KEY")
            || up.contains("APIKEY")
            || up.contains("PASSWORD")
            || up.contains("PASSWD")
            || up.contains("CREDENTIAL")
            || up.starts_with("AWS_")
            || up.starts_with("OPENAI_")
            || up.starts_with("ANTHROPIC_")
            || up.starts_with("GITHUB_")
            || up.starts_with("GEMINI_")
        {
            cmd.env_remove(&k);
        }
    }
}
