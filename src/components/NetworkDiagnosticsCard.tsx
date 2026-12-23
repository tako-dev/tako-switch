import { useCallback, useEffect, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  Globe,
  Loader2,
  RefreshCw,
  ShieldAlert,
  Wifi,
} from "lucide-react";
import {
  api,
  type ContextSync,
  type EffectiveRoute,
  type NetworkDiagnosticsReport,
  type NetworkRuntimeStatus,
  type ProxyMode,
  type SettingsPatch,
} from "../lib/api";
import {
  buildModePatch,
  effectiveRouteLabel,
  getCopyableSanitizedSummary,
  NETWORK_SCOPE_NOTE,
  pickAutoRouteFromReport,
  PROXY_MODE_OPTIONS,
  proxyModeDescription,
  proxyModeLabel,
  proxySourceLabel,
  resolveEffectiveProxyMode,
  SHIROHA_BYPASS_RULE,
} from "../lib/network-diagnostics";
import { NetworkRouteProbeCard } from "./NetworkRouteProbeCard";
import { SegmentedControl, StatusPill } from "./UiPrimitives";

async function writeClipboardText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Fall through to execCommand fallback for non-secure webview contexts.
  }
  try {
    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    const ok = document.execCommand("copy");
    document.body.removeChild(textarea);
    return ok;
  } catch {
    return false;
  }
}

export interface NetworkDiagnosticsCardProps {
  proxyMode?: ProxyMode;
  bypassSystemProxy?: boolean;
  savingSettings: boolean;
  onSavePatch: (
    patch: SettingsPatch,
    note?: string,
  ) => Promise<ContextSync | undefined>;
  autoRun?: boolean;
  compactHeader?: boolean;
  onRunDiagnostics?: () => Promise<NetworkDiagnosticsReport>;
  onLoadRuntimeStatus?: () => Promise<NetworkRuntimeStatus>;
}

export function NetworkDiagnosticsCard({
  proxyMode,
  bypassSystemProxy,
  savingSettings,
  onSavePatch,
  autoRun = false,
  compactHeader = false,
  onRunDiagnostics,
  onLoadRuntimeStatus,
}: NetworkDiagnosticsCardProps) {
  const effectiveMode = resolveEffectiveProxyMode({
    proxyMode,
    bypassSystemProxy,
  });

  const [running, setRunning] = useState(false);
  const [report, setReport] = useState<NetworkDiagnosticsReport | null>(null);
  const [runtimeStatus, setRuntimeStatus] = useState<NetworkRuntimeStatus | null>(
    null,
  );
  const [runError, setRunError] = useState<string | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const loadRuntime = useCallback(async () => {
    try {
      const status = await (onLoadRuntimeStatus
        ? onLoadRuntimeStatus()
        : api.getNetworkRuntimeStatus());
      setRuntimeStatus(status);
    } catch {
      // Non-blocking in preview/mock contexts.
    }
  }, [onLoadRuntimeStatus]);

  const handleRunDiagnostics = useCallback(async () => {
    setRunning(true);
    setRunError(null);
    try {
      const next = await (onRunDiagnostics
        ? onRunDiagnostics()
        : api.runNetworkDiagnostics());
      setReport(next);
      setRuntimeStatus({
        proxyMode: next.currentMode,
        activeRoute: next.activeRoute,
        autoDecided: next.currentMode === "auto",
        lastDirectMs: next.direct.ok ? next.direct.totalMs ?? null : null,
        lastSystemMs: next.systemProxyProbe.ok
          ? next.systemProxyProbe.totalMs ?? null
          : null,
        systemProxyEnabled: next.systemProxy.enabled,
        proxyHostPort: next.systemProxy.proxyHostPort ?? null,
        isDeadPort: next.systemProxy.isDeadPort,
      });
    } catch (err) {
      setRunError(err instanceof Error ? err.message : String(err));
    } finally {
      setRunning(false);
    }
  }, [onRunDiagnostics]);

  useEffect(() => {
    void loadRuntime();
  }, [loadRuntime, effectiveMode]);

  useEffect(() => {
    if (autoRun) {
      void handleRunDiagnostics();
    }
  }, [autoRun, handleRunDiagnostics]);

  const handleSwitchMode = async (next: ProxyMode) => {
    await onSavePatch(
      buildModePatch(next),
      `连接模式已切换为「${proxyModeLabel(next)}」`,
    );
    const computeNextActive = (
      prevReport: NetworkDiagnosticsReport | null,
    ): EffectiveRoute => {
      if (next === "direct") return "direct";
      if (next === "system") return "system";
      return prevReport ? pickAutoRouteFromReport(prevReport) : "direct";
    };
    const nextRoute = computeNextActive(report);
    setReport((prev) =>
      prev
        ? {
            ...prev,
            currentMode: next,
            activeRoute: nextRoute,
          }
        : prev,
    );
    setRuntimeStatus((prev) =>
      prev
        ? {
            ...prev,
            proxyMode: next,
            activeRoute: nextRoute,
            autoDecided: next === "auto",
          }
        : prev,
    );
  };

  const handleCopy = async (id: string, text: string) => {
    const ok = await writeClipboardText(text);
    if (ok) {
      setCopiedId(id);
      window.setTimeout(() => {
        setCopiedId((cur) => (cur === id ? null : cur));
      }, 1800);
    }
  };

  // Always derive displayed active route consistently with the live effectiveMode so
  // switching from `system` -> `auto` or `direct` never lingers on a stale probe route.
  const activeRoute: EffectiveRoute =
    effectiveMode === "direct"
      ? "direct"
      : effectiveMode === "system"
        ? "system"
        : report
          ? pickAutoRouteFromReport(report)
          : runtimeStatus?.activeRoute ?? "direct";

  const verdictTone =
    report?.verdict.severity === "error"
      ? "error"
      : report?.verdict.severity === "warning"
        ? "warn"
        : "ok";

  return (
    <section
      data-testid="network-diagnostics-card"
      className={
        compactHeader
          ? "flex flex-col gap-3"
          : "tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden flex flex-col"
      }
    >
      {!compactHeader && (
        <div className="tako-panel-head border-b border-[var(--border)] flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2 min-w-0">
            <Wifi className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <div className="flex items-center gap-2 flex-wrap min-w-0">
              <h2 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                网络连接与一键诊断
              </h2>
              <span data-testid="network-diag-active-route-pill">
                {runtimeStatus?.isDeadPort && effectiveMode === "system" ? (
                  <StatusPill tone="warn">检测到死端口</StatusPill>
                ) : (
                  <StatusPill tone="accent">
                    当前走{effectiveRouteLabel(activeRoute)}
                  </StatusPill>
                )}
              </span>
            </div>
          </div>

          <button
            type="button"
            data-testid="network-diag-run-btn"
            disabled={running}
            onClick={() => void handleRunDiagnostics()}
            className="h-7 px-3 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60 shrink-0"
          >
            {running ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : report ? (
              <RefreshCw className="h-3.5 w-3.5" />
            ) : (
              <Activity className="h-3.5 w-3.5" />
            )}
            <span>
              {running ? "正在并发探测..." : report ? "重新诊断" : "一键网络诊断"}
            </span>
          </button>
        </div>
      )}

      <div
        className={
          compactHeader
            ? "flex flex-col gap-3"
            : "tako-panel-body py-3 flex flex-col gap-3"
        }
      >
        <div className="flex flex-wrap items-center justify-between gap-2.5">
          <div className="min-w-0 flex-1 basis-[260px]">
            <div className="text-[12.5px] font-medium text-[var(--text-primary)]">
              Tako 网关连接模式
            </div>
            <div
              data-testid="settings-proxy-mode-desc"
              className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug"
            >
              {proxyModeDescription(effectiveMode)}
            </div>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <SegmentedControl
              testId="settings-proxy-mode"
              options={PROXY_MODE_OPTIONS}
              value={effectiveMode}
              disabled={savingSettings}
              onChange={(next) => void handleSwitchMode(next)}
            />
            {compactHeader && (
              <button
                type="button"
                data-testid="network-diag-run-btn"
                disabled={running}
                onClick={() => void handleRunDiagnostics()}
                className="h-[var(--density-ctrl-sm-h)] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-semibold inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60 shrink-0"
              >
                {running ? (
                  <Loader2 className="h-3 w-3 animate-spin" />
                ) : (
                  <RefreshCw className="h-3 w-3" />
                )}
                <span>{running ? "探测中..." : "重新诊断"}</span>
              </button>
            )}
          </div>
        </div>

        <div
          data-testid="network-diag-scope-note"
          className="text-[10.5px] text-[var(--text-muted)] leading-snug"
        >
          {NETWORK_SCOPE_NOTE}
        </div>

        {runError && (
          <div
            data-testid="network-diag-error"
            className="rounded-[9px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[11.5px] text-[var(--danger)] flex items-center gap-2"
          >
            <ShieldAlert className="h-4 w-4 shrink-0" />
            <span className="break-words">诊断执行失败：{runError}</span>
          </div>
        )}

        {!report && !running && !runError && (
          <div className="rounded-[9px] border border-dashed border-[var(--border-strong)] bg-[var(--bg-canvas)]/55 px-3 py-2.5 flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-[var(--text-secondary)]">
            <span className="min-w-0">
              点击「一键网络诊断」并发实测直连 vs 系统代理延迟、检测死端口与代理环境变量，并提供一键修复建议。
            </span>
            {runtimeStatus?.systemProxyEnabled && runtimeStatus.proxyHostPort && (
              <span className="font-mono text-[11px] text-[var(--text-muted)] shrink-0">
                系统代理：{runtimeStatus.proxyHostPort}
                {runtimeStatus.isDeadPort ? "（未监听）" : ""}
              </span>
            )}
          </div>
        )}

        {running && !report && (
          <div
            data-testid="network-diag-loading"
            className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)]/60 px-3 py-4 flex items-center justify-center gap-2 text-[12px] text-[var(--text-secondary)]"
          >
            <Loader2 className="h-4 w-4 animate-spin text-[var(--accent)]" />
            <span>正在并发探测直连与系统代理链路，请稍候...</span>
          </div>
        )}

        {report && (
          <div data-testid="network-diag-report" className="flex flex-col gap-2.5">
            <div
              data-testid="network-diag-verdict"
              data-code={report.verdict.code}
              className={`rounded-[10px] border px-3 py-2.5 flex flex-col gap-2 ${
                verdictTone === "error"
                  ? "border-[var(--danger-border)] bg-[var(--danger-soft)]"
                  : verdictTone === "warn"
                    ? "border-[var(--warning-border)] bg-[var(--warning-soft)]"
                    : "border-[var(--success-border)] bg-[var(--success-soft)]/70"
              }`}
            >
              <div className="flex items-start gap-2 min-w-0">
                {verdictTone === "error" ? (
                  <ShieldAlert className="h-4 w-4 text-[var(--danger)] shrink-0 mt-0.5" />
                ) : verdictTone === "warn" ? (
                  <AlertTriangle className="h-4 w-4 text-[var(--warning)] shrink-0 mt-0.5" />
                ) : (
                  <CheckCircle2 className="h-4 w-4 text-[var(--success)] shrink-0 mt-0.5" />
                )}
                <div className="min-w-0 flex-1">
                  <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                    {report.verdict.headline}
                  </div>
                  <div className="text-[11.5px] text-[var(--text-secondary)] mt-0.5 leading-relaxed break-words">
                    {report.verdict.detail}
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                {report.verdict.actions.map((action) => {
                  if (action.kind === "set_proxy_mode" && action.targetMode) {
                    const targetMode = action.targetMode;
                    const alreadyActive = effectiveMode === targetMode;
                    return (
                      <button
                        key={action.id}
                        type="button"
                        data-testid={`network-diag-action-${action.id}`}
                        disabled={savingSettings || alreadyActive}
                        onClick={() => void handleSwitchMode(targetMode)}
                        className={`h-7 px-2.5 rounded-[7px] text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer disabled:opacity-55 ${
                          action.primary && !alreadyActive
                            ? "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
                            : "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                        }`}
                      >
                        {alreadyActive && (
                          <Check className="h-3 w-3 text-[var(--success)]" />
                        )}
                        <span>
                          {alreadyActive
                            ? `已是${proxyModeLabel(targetMode)}`
                            : action.label}
                        </span>
                      </button>
                    );
                  }
                  if (action.kind === "copy_bypass_rule") {
                    const ruleText = action.copyText || SHIROHA_BYPASS_RULE;
                    const copied = copiedId === action.id;
                    return (
                      <button
                        key={action.id}
                        type="button"
                        data-testid={`network-diag-action-${action.id}`}
                        onClick={() => void handleCopy(action.id, ruleText)}
                        className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer"
                      >
                        {copied ? (
                          <Check className="h-3 w-3 text-[var(--success)]" />
                        ) : (
                          <Copy className="h-3 w-3 text-[var(--text-secondary)]" />
                        )}
                        <span>{copied ? `已复制 ${ruleText}` : action.label}</span>
                      </button>
                    );
                  }
                  return null;
                })}

                <button
                  type="button"
                  data-testid="network-diag-copy-summary"
                  onClick={() =>
                    void handleCopy(
                      "sanitized-summary",
                      getCopyableSanitizedSummary(report),
                    )
                  }
                  className="h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer ml-auto"
                >
                  {copiedId === "sanitized-summary" ? (
                    <Check className="h-3 w-3 text-[var(--success)]" />
                  ) : (
                    <Copy className="h-3 w-3" />
                  )}
                  <span>
                    {copiedId === "sanitized-summary"
                      ? "已复制脱敏摘要"
                      : "复制脱敏诊断摘要"}
                  </span>
                </button>
              </div>
            </div>

            <div className="grid grid-cols-1 min-[600px]:grid-cols-2 gap-2.5">
              <NetworkRouteProbeCard
                title="直连（绕过系统代理）"
                testId="network-diag-direct-card"
                probe={report.direct}
                isActiveRoute={activeRoute === "direct"}
              />
              <NetworkRouteProbeCard
                title="走当前系统代理"
                testId="network-diag-proxy-card"
                probe={report.systemProxyProbe}
                isActiveRoute={activeRoute === "system"}
                bypassedByRuleNote={report.systemProxy.targetBypassedByRule}
              />
            </div>

            <div
              data-testid="network-diag-env-strip"
              className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)]/55 px-3 py-2 flex flex-col gap-1.5 text-[11px]"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5 text-[var(--text-secondary)] min-w-0">
                  <Globe className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0" />
                  <span className="font-medium text-[var(--text-primary)]">
                    系统代理：
                  </span>
                  <span className="truncate">
                    {report.systemProxy.enabled
                      ? `${proxySourceLabel(report.systemProxy.effectiveProxySource)}${
                          report.systemProxy.proxyHostPort
                            ? ` (${report.systemProxy.proxyHostPort})`
                            : ""
                        }`
                      : "未开启"}
                  </span>
                  {report.systemProxy.proxyHostPort && (
                    <span
                      className={`px-1.5 py-0.5 rounded text-[10px] font-semibold shrink-0 ${
                        report.systemProxy.isDeadPort
                          ? "bg-[var(--danger-soft)] text-[var(--danger)]"
                          : "bg-[var(--success-soft)] text-[var(--success)]"
                      }`}
                    >
                      {report.systemProxy.isDeadPort
                        ? "死端口 / 未监听"
                        : `端口存活${
                            typeof report.systemProxy.portCheckMs === "number"
                              ? ` ${report.systemProxy.portCheckMs}ms`
                              : ""
                          }`}
                    </span>
                  )}
                  {report.systemProxy.targetBypassedByRule && (
                    <span className="px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] text-[10px] font-semibold shrink-0">
                      已命中绕过规则（实际走直连）
                    </span>
                  )}
                </div>
                <span className="font-mono text-[10.5px] text-[var(--text-muted)] truncate">
                  {report.targetUrl}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-1.5 text-[var(--text-muted)]">
                <span>代理环境变量：</span>
                {report.systemProxy.envProxies.length === 0 ? (
                  <span>无（HTTP_PROXY / HTTPS_PROXY / ALL_PROXY 未设置）</span>
                ) : (
                  report.systemProxy.envProxies.map((envItem) => (
                    <span
                      key={`${envItem.source}-${envItem.name}`}
                      className="inline-flex items-center px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] border border-[var(--border)] font-mono text-[10.5px] text-[var(--text-secondary)] max-w-full truncate"
                    >
                      <span className="font-semibold text-[var(--text-primary)]">
                        {envItem.name}
                      </span>
                      <span className="truncate">={envItem.value}</span>
                    </span>
                  ))
                )}
              </div>
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
