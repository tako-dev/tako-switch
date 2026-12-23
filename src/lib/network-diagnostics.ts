import type {
  EffectiveRoute,
  NetworkDiagnosticsReport,
  ProbeErrorCategory,
  ProxyMode,
  RouteProbeResult,
} from "./api";

export const SHIROHA_BYPASS_RULE = "*.shiroha.tech";
export const NETWORK_SCOPE_NOTE =
  "覆盖范围：Tako Switch 与内置本地网关（127.0.0.1:18419）；浏览器与直连外网的外部 CLI 需在代理软件中配置 *.shiroha.tech 绕过。";

export function pickAutoRouteFromReport(
  report: NetworkDiagnosticsReport,
): EffectiveRoute {
  const directMs =
    report.direct.ok && typeof report.direct.totalMs === "number"
      ? report.direct.totalMs
      : null;
  const proxyUsable =
    report.systemProxyProbe.configured &&
    report.systemProxyProbe.ok &&
    !report.systemProxy.isDeadPort &&
    !report.systemProxy.targetBypassedByRule &&
    report.systemProxy.effectiveProxySource !== "pac";
  const systemMs =
    proxyUsable && typeof report.systemProxyProbe.totalMs === "number"
      ? report.systemProxyProbe.totalMs
      : null;

  if (directMs !== null && systemMs !== null) {
    return systemMs + 50 < directMs ? "system" : "direct";
  }
  if (directMs !== null) return "direct";
  if (systemMs !== null) return "system";
  return "direct";
}

export const PROXY_MODE_OPTIONS: { id: ProxyMode; label: string }[] = [
  { id: "auto", label: "智能择优" },
  { id: "direct", label: "强制直连" },
  { id: "system", label: "跟随代理" },
];

export function resolveEffectiveProxyMode(state?: {
  proxyMode?: ProxyMode;
  bypassSystemProxy?: boolean;
} | null): ProxyMode {
  if (
    state?.proxyMode === "auto" ||
    state?.proxyMode === "direct" ||
    state?.proxyMode === "system"
  ) {
    return state.proxyMode;
  }
  if (state?.bypassSystemProxy === false) {
    return "system";
  }
  if (state?.bypassSystemProxy === true) {
    return "direct";
  }
  return "auto";
}

export function proxyModeLabel(mode: ProxyMode): string {
  switch (mode) {
    case "auto":
      return "智能择优";
    case "direct":
      return "强制直连";
    case "system":
      return "跟随系统代理";
  }
}

export function proxyModeDescription(mode: ProxyMode): string {
  switch (mode) {
    case "auto":
      return "自动探测直连与系统代理，优先走健康且更快的通路，单路异常时平滑回退另一路。";
    case "direct":
      return "始终绕过系统代理直连 Tako 网关，避免 Clash/FlClash 等代理触发海外 DNS 超时。";
    case "system":
      return "始终跟随当前系统代理与环境变量，适合运营商直连香港受阻的网络环境。";
  }
}

export function effectiveRouteLabel(route: EffectiveRoute): string {
  return route === "direct" ? "直连" : "系统代理";
}

export function formatLatencyMs(ms?: number | null): string {
  if (ms === null || ms === undefined || Number.isNaN(ms)) return "—";
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)} s`;
  return `${Math.round(ms)} ms`;
}

export function formatStageTimings(probe: RouteProbeResult): string {
  const parts: string[] = [];
  if (typeof probe.dnsMs === "number") parts.push(`DNS ${probe.dnsMs}ms`);
  if (typeof probe.tcpMs === "number") parts.push(`TCP ${probe.tcpMs}ms`);
  if (typeof probe.ttfbMs === "number") parts.push(`首字节 ${probe.ttfbMs}ms`);
  return parts.join(" · ");
}

export function probeErrorCategoryLabel(category: ProbeErrorCategory): string {
  switch (category) {
    case "ok":
      return "连通正常";
    case "no_proxy_configured":
      return "未开启代理";
    case "dead_proxy_port":
      return "端口未监听";
    case "proxy_error":
      return "代理异常";
    case "dns_error":
      return "DNS 失败";
    case "timeout":
      return "请求超时";
    case "tls_error":
      return "TLS 异常";
    case "connect_error":
      return "连接失败";
    case "http_error":
      return "HTTP 异常";
    default:
      return "连接异常";
  }
}

export function buildModePatch(mode: ProxyMode): {
  proxyMode: ProxyMode;
  bypassSystemProxy: boolean;
} {
  return {
    proxyMode: mode,
    bypassSystemProxy: mode !== "system",
  };
}

export function proxySourceLabel(source: string): string {
  switch (source) {
    case "env":
      return "环境变量";
    case "os_https":
      return "系统 HTTPS 代理";
    case "os_http":
      return "系统 HTTP 代理";
    case "os_socks":
      return "系统 SOCKS 代理";
    case "pac":
      return "系统 PAC 脚本";
    default:
      return "未启用";
  }
}

export function getCopyableSanitizedSummary(
  report: NetworkDiagnosticsReport,
): string {
  return report.sanitizedSummary.trim();
}
