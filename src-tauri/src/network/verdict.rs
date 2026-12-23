//! Diagnosis verdict decision engine and strictly redacted support summary builder.

use super::sanitize::sanitize_diagnostic_text;
use super::{
    DiagnosisVerdict, DiagnosticAction, DiagnosticActionKind, EffectiveRoute,
    ProbeErrorCategory, RouteProbeResult, SystemProxySnapshot, SCOPE_NOTE_ZH,
    SHIROHA_BYPASS_DOMAIN_RULE,
};
use crate::config::ProxyMode;

const PROXY_SLOWER_ABS_MS: u64 = 350;
const PROXY_SLOWER_MIN_MS: u64 = 500;
const DIRECT_FAST_CEIL_MS: u64 = 1200;
const PROXY_SLOW_FLOOR_MS: u64 = 2000;
const DIRECT_SLOW_TUN_HINT_MS: u64 = 2000;

/// Pure diagnosis decision engine producing Chinese conclusions & one-click remediation actions.
pub fn analyze_diagnostics(
    current_mode: ProxyMode,
    sys: &SystemProxySnapshot,
    direct: &RouteProbeResult,
    proxy: &RouteProbeResult,
) -> DiagnosisVerdict {
    if sys.is_dead_port || proxy.error_category == ProbeErrorCategory::DeadProxyPort {
        let hp = sys
            .proxy_host_port
            .as_deref()
            .or(proxy.proxy_endpoint.as_deref())
            .unwrap_or("本地代理端口");
        let mut actions = Vec::new();
        let detail = if direct.ok {
            let d_ms = direct.total_ms.unwrap_or(0);
            actions.push(mode_action("switch-auto", "切换为智能择优（推荐）", ProxyMode::Auto, true));
            actions.push(mode_action("switch-direct", "强制直连（绕过代理）", ProxyMode::Direct, false));
            format!(
                "检测到残留系统代理端口（{hp}）未监听，请清理系统代理或重启代理软件。当前直连 Tako 正常（{d_ms} ms），可一键切换连接模式立即恢复。"
            )
        } else {
            format!(
                "检测到残留系统代理端口（{hp}）未监听，请清理系统代理或重启代理软件；同时当前直连也不可达（{}），请检查本机网络。",
                direct.error_category.label_zh()
            )
        };
        return DiagnosisVerdict {
            code: "dead_proxy_port".to_string(),
            severity: if !direct.ok || current_mode == ProxyMode::System {
                "error"
            } else {
                "warning"
            }
            .to_string(),
            headline: "检测到残留系统代理端口未监听".to_string(),
            detail,
            recommended_mode: direct.ok.then_some(ProxyMode::Auto),
            bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
            actions,
        };
    }

    if direct.ok && proxy.configured {
        let d_ms = direct.total_ms.unwrap_or(0);
        let p_ms = proxy.total_ms.unwrap_or(0);
        let proxy_slower = proxy.ok
            && ((p_ms >= PROXY_SLOWER_MIN_MS
                && p_ms > d_ms.saturating_add(PROXY_SLOWER_ABS_MS)
                && p_ms * 10 > d_ms * 18)
                || (p_ms >= PROXY_SLOW_FLOOR_MS && d_ms <= DIRECT_FAST_CEIL_MS));
        if !proxy.ok || proxy_slower {
            let reason = if !proxy.ok {
                format!("代理通道异常（{}）", proxy.error_category.label_zh())
            } else {
                format!("代理耗时 {p_ms} ms 明显偏慢")
            };
            return DiagnosisVerdict {
                code: "direct_faster".to_string(),
                severity: if current_mode == ProxyMode::System { "warning" } else { "ok" }
                    .to_string(),
                headline: "直连更快且正常，建议绕过代理".to_string(),
                detail: format!(
                    "直连 Tako 耗时 {d_ms} ms，而{reason}。建议启用「智能择优」或「强制直连」，并在 Clash / FlClash / 蜂窝等代理软件中将 {SHIROHA_BYPASS_DOMAIN_RULE} 加入绕过/直连规则。"
                ),
                recommended_mode: Some(ProxyMode::Auto),
                bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
                actions: vec![
                    mode_action("switch-auto", "切换为智能择优", ProxyMode::Auto, current_mode != ProxyMode::Auto),
                    mode_action("switch-direct", "强制直连（绕过代理）", ProxyMode::Direct, false),
                    bypass_rule_action(),
                ],
            };
        }
    }

    if !direct.ok && proxy.configured && proxy.ok {
        let p_ms = proxy.total_ms.unwrap_or(0);
        return DiagnosisVerdict {
            code: "proxy_only".to_string(),
            severity: if current_mode == ProxyMode::Direct { "warning" } else { "ok" }.to_string(),
            headline: "直连失败，当前系统代理通路正常".to_string(),
            detail: format!(
                "直连 Tako 失败（{}），经当前系统代理连通正常（{p_ms} ms）。建议保持走系统代理，或启用「智能择优」在直连受阻时自动回退代理。",
                direct.error_category.label_zh()
            ),
            recommended_mode: Some(ProxyMode::System),
            bypass_rule_domain: None,
            actions: vec![
                mode_action("switch-system", "切回跟随系统代理", ProxyMode::System, current_mode != ProxyMode::System),
                mode_action("switch-auto", "启用智能择优（自动回退）", ProxyMode::Auto, false),
            ],
        };
    }

    if direct.ok && proxy.configured && proxy.ok {
        let d_ms = direct.total_ms.unwrap_or(0);
        let p_ms = proxy.total_ms.unwrap_or(0);
        if d_ms >= 1500 && p_ms * 10 < d_ms * 6 {
            let mut actions = Vec::new();
            if current_mode != ProxyMode::Auto {
                actions.push(mode_action("switch-auto", "启用智能择优", ProxyMode::Auto, true));
            }
            if current_mode != ProxyMode::System {
                actions.push(mode_action("switch-system", "跟随系统代理", ProxyMode::System, false));
            }
            return DiagnosisVerdict {
                code: "proxy_faster".to_string(),
                severity: "ok".to_string(),
                headline: "系统代理明显更快，推荐智能择优".to_string(),
                detail: format!(
                    "直连耗时 {d_ms} ms，经系统代理仅需 {p_ms} ms。「智能择优」会自动优先走更快通道并在代理关闭时平滑切回直连。"
                ),
                recommended_mode: Some(ProxyMode::Auto),
                bypass_rule_domain: None,
                actions,
            };
        }
        return DiagnosisVerdict {
            code: "healthy".to_string(),
            severity: "ok".to_string(),
            headline: "网络连接正常".to_string(),
            detail: format!("直连（{d_ms} ms）与系统代理（{p_ms} ms）均连通正常，Tako 网关访问畅通。"),
            recommended_mode: Some(ProxyMode::Auto),
            bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
            actions: if current_mode != ProxyMode::Auto {
                vec![mode_action("switch-auto", "启用智能择优", ProxyMode::Auto, false)]
            } else {
                Vec::new()
            },
        };
    }

    if direct.ok && !proxy.configured {
        let d_ms = direct.total_ms.unwrap_or(0);
        // Slow direct with no OS HTTP proxy configured often indicates Clash/FlClash TUN virtual NIC interception.
        if d_ms >= DIRECT_SLOW_TUN_HINT_MS {
            return DiagnosisVerdict {
                code: "direct_slow_possible_tun".to_string(),
                severity: "warning".to_string(),
                headline: "直连偏慢，可能被 TUN 虚拟网卡代理接管".to_string(),
                detail: format!(
                    "当前未开启系统 HTTP 代理，但直连 Tako 耗时达 {d_ms} ms。若正在使用 Clash / FlClash / 加速器 TUN 模式（虚拟网卡会接管所有直连流量），请将 {SHIROHA_BYPASS_DOMAIN_RULE} 加入代理软件的直连/绕过规则。"
                ),
                recommended_mode: Some(ProxyMode::Auto),
                bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
                actions: vec![bypass_rule_action()],
            };
        }
        return DiagnosisVerdict {
            code: "healthy".to_string(),
            severity: "ok".to_string(),
            headline: "网络连接正常".to_string(),
            detail: format!(
                "直连 Tako 网关正常（{d_ms} ms，HTTP {}），当前未启用系统代理。",
                direct.http_status.unwrap_or(200)
            ),
            recommended_mode: Some(ProxyMode::Auto),
            bypass_rule_domain: None,
            actions: Vec::new(),
        };
    }

    let (detail, actions) = if proxy.configured {
        (
            format!(
                "直连（{}）与系统代理（{}）均无法访问 Tako 网关。请检查本机网络、代理节点状态，或点击「复制脱敏诊断摘要」发给客服协助定位。",
                direct.error_category.label_zh(),
                proxy.error_category.label_zh()
            ),
            vec![bypass_rule_action()],
        )
    } else {
        (
            format!(
                "直连 Tako 网关失败（{}），且未检测到系统 HTTP 代理。若开启了 Clash / FlClash TUN 虚拟网卡模式，请将 {SHIROHA_BYPASS_DOMAIN_RULE} 加入直连/绕过规则，或复制脱敏诊断摘要发给客服。",
                direct.error_category.label_zh()
            ),
            vec![bypass_rule_action()],
        )
    };
    DiagnosisVerdict {
        code: "all_failed".to_string(),
        severity: "error".to_string(),
        headline: "无法连接到 Tako 网关".to_string(),
        detail,
        recommended_mode: None,
        bypass_rule_domain: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
        actions,
    }
}

fn mode_action(id: &str, label: &str, mode: ProxyMode, primary: bool) -> DiagnosticAction {
    DiagnosticAction {
        id: id.to_string(),
        label: label.to_string(),
        kind: DiagnosticActionKind::SetProxyMode,
        primary,
        target_mode: Some(mode),
        copy_text: None,
    }
}

fn bypass_rule_action() -> DiagnosticAction {
    DiagnosticAction {
        id: "copy-bypass-rule".to_string(),
        label: format!("复制 {SHIROHA_BYPASS_DOMAIN_RULE} 绕过规则"),
        kind: DiagnosticActionKind::CopyBypassRule,
        primary: false,
        target_mode: None,
        copy_text: Some(SHIROHA_BYPASS_DOMAIN_RULE.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_sanitized_summary(
    checked_at: &str,
    sanitized_target_url: &str,
    current_mode: ProxyMode,
    active_route: EffectiveRoute,
    sys: &SystemProxySnapshot,
    direct: &RouteProbeResult,
    proxy: &RouteProbeResult,
    verdict: &DiagnosisVerdict,
) -> String {
    let mut lines = vec![
        "Tako Switch 网络诊断摘要（已脱敏）".to_string(),
        format!(
            "版本: v{} | 系统: {}/{} | 时间: {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            checked_at
        ),
        format!(
            "连接模式: {} | 当前通路: {} | 目标: {}",
            current_mode.as_str(),
            active_route.as_str(),
            sanitized_target_url
        ),
        SCOPE_NOTE_ZH.to_string(),
    ];

    let proxy_state = if sys.is_dead_port {
        format!(
            "异常（端口未监听: {}）",
            sys.proxy_host_port.as_deref().unwrap_or("unknown")
        )
    } else if sys.enabled {
        format!(
            "已开启（来源: {}, 端点: {}, 端口存活: {}, 命中绕过规则: {}）",
            sys.effective_proxy_source,
            sys.effective_proxy_url.as_deref().unwrap_or("PAC/未指定"),
            match sys.port_reachable {
                Some(true) => "是",
                Some(false) => "否",
                None => "未知",
            },
            if sys.target_bypassed_by_rule { "是" } else { "否" }
        )
    } else {
        "未开启".to_string()
    };
    lines.push(format!("系统代理: {proxy_state}"));

    if sys.env_proxies.is_empty() {
        lines.push("代理环境变量: 无".to_string());
    } else {
        let env_desc: Vec<String> = sys
            .env_proxies
            .iter()
            .map(|e| format!("{}={} ({})", e.name, e.value, e.source))
            .collect();
        lines.push(format!("代理环境变量: {}", env_desc.join(", ")));
    }
    lines.push(format!("直连探测: {}", format_probe_summary_line(direct)));
    lines.push(format!("系统代理探测: {}", format_probe_summary_line(proxy)));
    lines.push(format!("诊断结论: {} [{}]", verdict.headline, verdict.code));

    sanitize_diagnostic_text(&lines.join("\n"))
}

fn format_probe_summary_line(p: &RouteProbeResult) -> String {
    if !p.configured {
        return p
            .error_detail
            .clone()
            .unwrap_or_else(|| "未配置代理（已跳过）".to_string());
    }
    let status = p
        .http_status
        .map(|s| format!("HTTP {s}"))
        .unwrap_or_else(|| "-".to_string());
    let mut timings = Vec::new();
    if let Some(v) = p.dns_ms {
        timings.push(format!("DNS {v}ms"));
    }
    if let Some(v) = p.tcp_ms {
        timings.push(format!("TCP {v}ms"));
    }
    if let Some(v) = p.ttfb_ms {
        timings.push(format!("TTFB {v}ms"));
    }
    if let Some(v) = p.total_ms {
        timings.push(format!("总计 {v}ms"));
    }
    let timing_str = if timings.is_empty() {
        "-".to_string()
    } else {
        timings.join(" / ")
    };
    if p.ok {
        format!("成功 | {status} | {timing_str}")
    } else {
        format!("失败 ({}) | {status} | {timing_str}", p.error_category.label_zh())
    }
}
