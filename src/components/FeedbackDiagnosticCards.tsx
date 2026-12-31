import { ChevronDown, FileText, Loader2, RefreshCw, ShieldCheck } from "lucide-react";
import type { RuntimeLogPreview } from "../lib/api";
import { formatBytes } from "../lib/feedback-attachments";
import { ToggleSwitch } from "./UiPrimitives";

interface FeedbackDiagnosticCardsProps {
  disabled: boolean;
  includeDiagnostics: boolean;
  onToggleDiagnostics: (next: boolean) => void;
  showDiagPreview: boolean;
  onToggleDiagPreview: () => void;
  loadingDiag: boolean;
  diagPreview: string | null;
  includeRuntimeLogs: boolean;
  onToggleRuntimeLogs: (next: boolean) => void;
  showLogPreview: boolean;
  onToggleLogPreview: () => void;
  loadingLog: boolean;
  logPreview: RuntimeLogPreview | null;
  logPreviewError: string | null;
  onRefreshLogPreview: () => void;
}

export function FeedbackDiagnosticCards({
  disabled,
  includeDiagnostics,
  onToggleDiagnostics,
  showDiagPreview,
  onToggleDiagPreview,
  loadingDiag,
  diagPreview,
  includeRuntimeLogs,
  onToggleRuntimeLogs,
  showLogPreview,
  onToggleLogPreview,
  loadingLog,
  logPreview,
  logPreviewError,
  onRefreshLogPreview,
}: FeedbackDiagnosticCardsProps) {
  return (
    <>
      {/* Diagnostics Toggle + Preview */}
      <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3 flex flex-col gap-2">
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5">
              <ShieldCheck className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
              <span>附带脱敏诊断信息</span>
            </div>
            <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
              仅含版本号、系统架构、客户端安装/汉化/MCP 开关状态，不含任何 Key、Token 或个人路径。
            </div>
          </div>
          <ToggleSwitch
            checked={includeDiagnostics}
            disabled={disabled}
            ariaLabel="附带脱敏诊断信息"
            onChange={onToggleDiagnostics}
          />
        </div>

        {includeDiagnostics && (
          <div className="pt-1 border-t border-[var(--border)]/70">
            <button
              type="button"
              data-testid="feedback-diag-preview-btn"
              onClick={onToggleDiagPreview}
              className="text-[11.5px] text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer"
            >
              <ChevronDown
                className={`h-3.5 w-3.5 transition-transform ${
                  showDiagPreview ? "rotate-180" : ""
                }`}
              />
              <span>
                {showDiagPreview ? "收起诊断信息预览" : "查看将要附带的脱敏诊断信息"}
              </span>
            </button>
            {showDiagPreview && (
              <div
                data-testid="feedback-diag-preview"
                className="mt-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] p-2.5 max-h-[140px] overflow-auto subtle-scroll"
              >
                {loadingDiag ? (
                  <div className="text-[11px] text-[var(--text-muted)] inline-flex items-center gap-1.5">
                    <Loader2 className="h-3 w-3 animate-spin" />
                    <span>正在生成脱敏快照...</span>
                  </div>
                ) : (
                  <pre className="text-[10.5px] font-mono text-[var(--text-secondary)] whitespace-pre-wrap break-all leading-relaxed">
                    {diagPreview ?? "{}"}
                  </pre>
                )}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Sanitized Runtime Logs Toggle + Preview */}
      <div
        data-testid="feedback-runtime-log-card"
        className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3 flex flex-col gap-2"
      >
        <div className="flex items-center justify-between gap-3">
          <div className="min-w-0">
            <div className="text-[12px] font-medium text-[var(--text-primary)] flex flex-wrap items-center gap-1.5">
              <FileText className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span>附带近期脱敏运行日志</span>
              <span className="px-1.5 py-0.2 rounded-[5px] text-[10px] font-medium bg-[var(--success-soft)] text-[var(--success)]">
                本机前置脱敏
              </span>
            </div>
            <div className="text-[11px] text-[var(--text-muted)] mt-0.5 leading-snug">
              采集近期客户端与本地网关错误日志，上传前已在本机剥离 API Key、Token、Cookie、密码、私钥与个人路径（≤ 512 KB）。
            </div>
          </div>
          <ToggleSwitch
            checked={includeRuntimeLogs}
            disabled={disabled}
            ariaLabel="附带近期脱敏运行日志"
            onChange={onToggleRuntimeLogs}
          />
        </div>

        {includeRuntimeLogs && (
          <div className="pt-1 border-t border-[var(--border)]/70">
            <div className="flex items-center justify-between gap-2">
              <button
                type="button"
                data-testid="feedback-runtime-log-preview-btn"
                onClick={onToggleLogPreview}
                className="text-[11.5px] text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer"
              >
                <ChevronDown
                  className={`h-3.5 w-3.5 transition-transform ${
                    showLogPreview ? "rotate-180" : ""
                  }`}
                />
                <span>
                  {showLogPreview ? "收起运行日志预览" : "查看将要附带的脱敏运行日志"}
                </span>
              </button>
              {showLogPreview && (
                <button
                  type="button"
                  data-testid="feedback-runtime-log-refresh-btn"
                  disabled={loadingLog}
                  onClick={onRefreshLogPreview}
                  className="text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-45"
                >
                  <RefreshCw className={`h-3 w-3 ${loadingLog ? "animate-spin" : ""}`} />
                  <span>刷新</span>
                </button>
              )}
            </div>

            {showLogPreview && (
              <div
                data-testid="feedback-runtime-log-preview"
                className="mt-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] overflow-hidden"
              >
                {logPreview && (
                  <div className="px-2.5 py-1.5 border-b border-[var(--border)]/70 bg-[var(--bg-subtle)]/60 flex flex-wrap items-center justify-between gap-2 text-[10.5px] text-[var(--text-muted)] font-mono">
                    <span>{logPreview.filename}</span>
                    <span>
                      {logPreview.lineCount} 行 · {formatBytes(logPreview.byteSize)} ·{" "}
                      {logPreview.sourceCount} 处来源
                      {logPreview.truncated ? " · 已截断" : ""}
                    </span>
                  </div>
                )}
                <div className="p-2.5 max-h-[155px] overflow-auto subtle-scroll">
                  {loadingLog ? (
                    <div className="text-[11px] text-[var(--text-muted)] inline-flex items-center gap-1.5">
                      <Loader2 className="h-3 w-3 animate-spin" />
                      <span>正在采集并脱敏运行日志...</span>
                    </div>
                  ) : logPreviewError ? (
                    <div className="text-[11px] text-[var(--danger)]">{logPreviewError}</div>
                  ) : (
                    <pre className="text-[10.5px] font-mono text-[var(--text-secondary)] whitespace-pre-wrap break-all leading-relaxed">
                      {logPreview?.content || "暂无近期运行日志"}
                    </pre>
                  )}
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </>
  );
}
