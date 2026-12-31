import { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  History,
  RefreshCw,
  RotateCcw,
  ShieldCheck,
  Sparkles,
  Stethoscope,
  Wrench,
  X,
  XCircle,
} from "lucide-react";
import {
  planLedgerApi,
  type ClientHealthFinding,
  type DoctorUndoReceipt,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { useHostSdk, type DoctorDrawerTab } from "../../sdk/hostSdk";

export interface DoctorHarnessDrawerProps {
  open: boolean;
  initialTab?: DoctorDrawerTab;
  onClose: () => void;
  onApplyPlanDraft?: (draft: ProposedPlanDraft) => void;
  onNotify?: (msg: string) => void;
}

function fmtSnapshotTime(tsMs: number): string {
  if (!tsMs) return "--";
  const d = new Date(tsMs);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

export function DoctorHarnessDrawer({
  open,
  initialTab = "import-doc",
  onClose,
  onApplyPlanDraft,
  onNotify,
}: DoctorHarnessDrawerProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [activeTab, setActiveTab] = useState<DoctorDrawerTab>(initialTab);
  const [docText, setDocText] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [analyzing, setAnalyzing] = useState(false);
  const [analyzeError, setAnalyzeError] = useState<string | null>(null);
  const [draft, setDraft] = useState<ProposedPlanDraft | null>(null);

  const [findings, setFindings] = useState<ClientHealthFinding[]>([]);
  const [snapshots, setSnapshots] = useState<DoctorUndoReceipt[]>([]);
  const [diagnosing, setDiagnosing] = useState(false);
  const [repairBusyPath, setRepairBusyPath] = useState<string | null>(null);
  const [undoBusyId, setUndoBusyId] = useState<string | null>(null);
  const [healthError, setHealthError] = useState<string | null>(null);

  useEffect(() => {
    if (open) setActiveTab(initialTab);
  }, [open, initialTab]);

  const loadHealthData = useCallback(async () => {
    setDiagnosing(true);
    setHealthError(null);
    try {
      const [found, snaps] = await Promise.all([
        planLedgerApi.doctorDiagnoseClients(),
        planLedgerApi.doctorListUndoSnapshots(),
      ]);
      setFindings(found);
      setSnapshots(snaps);
    } catch (err) {
      setHealthError(err instanceof Error ? err.message : String(err));
    } finally {
      setDiagnosing(false);
    }
  }, []);

  useEffect(() => {
    if (open && activeTab === "client-doctor") void loadHealthData();
  }, [open, activeTab, loadHealthData]);

  if (!open) return null;

  const handleAnalyzeDoc = async () => {
    if (!docText.trim()) { setAnalyzeError("请先粘贴供应商 API 文档或 curl 调用示例"); return; }
    setAnalyzing(true);
    setAnalyzeError(null);
    try {
      const res = await planLedgerApi.doctorAnalyzePlanDoc(docText, apiKey.trim() || null, true);
      setDraft(res);
      notify("文档解析与只读连通性探针已完成");
    } catch (err) {
      setAnalyzeError(err instanceof Error ? err.message : String(err));
    } finally {
      setAnalyzing(false);
    }
  };

  const handleRepair = async (finding: ClientHealthFinding) => {
    setRepairBusyPath(finding.targetPath);
    try {
      const receipt = await planLedgerApi.doctorRepairClientConfig(finding.targetPath);
      notify(`已完成修复并留存快照：${receipt.snapshotId}`);
      await loadHealthData();
    } catch (err) {
      notify(`自动修复失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setRepairBusyPath(null);
    }
  };

  const handleUndo = async (snap: DoctorUndoReceipt) => {
    setUndoBusyId(snap.snapshotId);
    try {
      await planLedgerApi.doctorUndoRepair(snap.snapshotId);
      notify("已撤销修改并恢复原始配置文件");
      await loadHealthData();
    } catch (err) {
      notify(`撤销恢复失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setUndoBusyId(null);
    }
  };

  const tabBtnCls = (active: boolean) =>
    `h-[30px] px-3 rounded-[8px] text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer transition ${
      active
        ? "border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]"
        : "border border-[var(--border)] bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
    }`;

  return (
    <div data-testid="doctor-harness-drawer" className="fixed inset-0 z-50 flex justify-end bg-[var(--backdrop)]" role="dialog" aria-modal="true">
      <div className="w-full max-w-[540px] h-full bg-[var(--bg-card)] border-l border-[var(--border)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden">
        <div className="flex items-center justify-between px-4 py-3 border-b border-[var(--border)]">
          <div className="flex items-center gap-2">
            <Stethoscope className="h-4 w-4 text-[var(--accent)]" />
            <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">智能配号与配置医生</h2>
          </div>
          <button type="button" onClick={onClose} className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="px-4 pt-3 pb-2 border-b border-[var(--border)] flex flex-wrap items-center gap-2">
          <button type="button" data-testid="doctor-tab-import" onClick={() => setActiveTab("import-doc")} className={tabBtnCls(activeTab === "import-doc")}>
            <Sparkles className="h-3.5 w-3.5" /><span>✨ 粘贴文档自动配置</span>
          </button>
          <button type="button" data-testid="doctor-tab-health" onClick={() => setActiveTab("client-doctor")} className={tabBtnCls(activeTab === "client-doctor")}>
            <Wrench className="h-3.5 w-3.5" /><span>🩺 客户端配置自检修复</span>
          </button>
        </div>

        <div className="flex-1 overflow-y-auto px-4 py-3.5 flex flex-col gap-3">
          {activeTab === "import-doc" ? (
            <>
              <div className="rounded-[9px] border border-[var(--success-border)] bg-[var(--success-soft)] px-3 py-2 text-[11.5px] text-[var(--success)] flex items-start gap-2">
                <ShieldCheck className="h-4 w-4 shrink-0 mt-0.5" />
                <span>密钥由本地 Rust 句柄隔离代持（零明文进大模型上下文），仅发起同源只读 HTTPS 探针</span>
              </div>

              <label className="flex flex-col gap-1">
                <span className="text-[12px] font-medium text-[var(--text-secondary)]">粘贴供应商 API 文档或 curl 示例</span>
                <textarea
                  data-testid="doctor-doc-textarea"
                  rows={6}
                  value={docText}
                  onChange={(e) => setDocText(e.target.value)}
                  placeholder="直接粘贴服务商接入说明、Base URL、模型列表或 curl 命令..."
                  className="w-full rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] p-2.5 text-[12px] font-mono text-[var(--text-primary)] outline-none focus:border-[var(--accent)] resize-y"
                />
              </label>

              <label className="flex flex-col gap-1">
                <span className="text-[12px] font-medium text-[var(--text-secondary)]">API Key（可选，用于只读连通性实测）</span>
                <input
                  type="password"
                  data-testid="doctor-apikey-input"
                  value={apiKey}
                  onChange={(e) => setApiKey(e.target.value)}
                  placeholder="sk-..."
                  className="h-[34px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] px-2.5 text-[12px] font-mono text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
                />
              </label>

              {analyzeError && (
                <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">{analyzeError}</div>
              )}

              <button
                type="button"
                data-testid="doctor-run-analyze-btn"
                disabled={analyzing}
                onClick={() => void handleAnalyzeDoc()}
                className="tako-btn-press h-[34px] px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12.5px] font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-50"
              >
                <Sparkles className="h-3.5 w-3.5" />
                <span>{analyzing ? "正在解析并执行只读探针..." : "智能解析并实测连通性"}</span>
              </button>

              {draft && (
                <div className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="min-w-0">
                      <div className="text-[13px] font-semibold text-[var(--text-primary)]">{draft.name}</div>
                      <div className="text-[11px] font-mono text-[var(--text-muted)] break-all">{draft.baseUrl} · {draft.protocol}</div>
                    </div>
                    <span className={`text-[10.5px] font-semibold px-2 py-0.5 rounded-full border ${
                      draft.probeVerified
                        ? "border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]"
                        : "border-[var(--warning-border)] bg-[var(--warning-soft)] text-[var(--warning)]"
                    }`}>
                      {draft.probeVerified
                        ? `连通已验证${typeof draft.probeLatencyMs === "number" ? ` · ${draft.probeLatencyMs}ms` : ""}`
                        : "未实测连通"}
                    </span>
                  </div>

                  {draft.discoveredModels.length > 0 && (
                    <div className="flex flex-col gap-1">
                      <span className="text-[11px] text-[var(--text-muted)]">已发现上游模型（{draft.discoveredModels.length}）</span>
                      <div className="flex flex-wrap gap-1">
                        {draft.discoveredModels.slice(0, 12).map((m) => (
                          <span key={m} className="px-1.5 py-0.5 rounded-[5px] border border-[var(--border)] bg-[var(--bg-card)] text-[10.5px] font-mono text-[var(--text-secondary)]">{m}</span>
                        ))}
                      </div>
                    </div>
                  )}

                  {draft.warnings.length > 0 && (
                    <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)] px-2.5 py-2 flex flex-col gap-1">
                      {draft.warnings.map((w, i) => (
                        <div key={i} className="text-[11px] text-[var(--warning)] flex items-start gap-1.5">
                          <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" /><span>{w}</span>
                        </div>
                      ))}
                    </div>
                  )}

                  {draft.toolTrace.length > 0 && (
                    <div className="flex flex-col gap-1 pt-1 border-t border-[var(--border)]">
                      <span className="text-[11px] font-medium text-[var(--text-secondary)]">受控诊断执行轨迹（{draft.toolTrace.length} 步）</span>
                      {draft.toolTrace.map((step, idx) => (
                        <div key={`${step.tool}-${idx}`} className="rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-1.5 flex items-start gap-2 text-[11px]">
                          {step.ok
                            ? <CheckCircle2 className="h-3.5 w-3.5 text-[var(--success)] shrink-0 mt-0.5" />
                            : <XCircle className="h-3.5 w-3.5 text-[var(--danger)] shrink-0 mt-0.5" />}
                          <div className="min-w-0">
                            <span className="font-mono font-semibold text-[var(--text-primary)]">{step.tool}</span>
                            <span className="text-[var(--text-secondary)]"> — {step.summary}</span>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}

                  <button
                    type="button"
                    data-testid="doctor-apply-draft-btn"
                    onClick={() => { onApplyPlanDraft?.(draft); onClose(); }}
                    className="tako-btn-press h-[32px] px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-semibold cursor-pointer"
                  >
                    一键导入为算力套餐
                  </button>
                </div>
              )}
            </>
          ) : (
            <>
              <div className="flex items-center justify-between">
                <span className="text-[12px] font-semibold text-[var(--text-primary)]">本机客户端配置体检结果</span>
                <button type="button" disabled={diagnosing} onClick={() => void loadHealthData()} className="h-[26px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50">
                  <RefreshCw className={`h-3 w-3 ${diagnosing ? "animate-spin" : ""}`} /><span>重新体检</span>
                </button>
              </div>

              {healthError && (
                <div className="rounded-[8px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">体检失败：{healthError}</div>
              )}

              <div data-testid="doctor-findings-list" className="flex flex-col gap-2">
                {findings.length === 0 ? (
                  <div className="rounded-[10px] border border-[var(--success-border)] bg-[var(--success-soft)] px-3 py-3 text-[12px] text-[var(--success)] flex items-center gap-2">
                    <CheckCircle2 className="h-4 w-4 shrink-0" />
                    <span>{diagnosing ? "正在扫描客户端配置..." : "未发现异常，所有客户端配置状态健康"}</span>
                  </div>
                ) : (
                  findings.map((finding, idx) => {
                    const sevCls = finding.severity === "error"
                      ? "border-[var(--danger-border)] bg-[var(--danger-soft)] text-[var(--danger)]"
                      : finding.severity === "warn"
                        ? "border-[var(--warning-border)] bg-[var(--warning-soft)] text-[var(--warning)]"
                        : "border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-secondary)]";
                    return (
                      <div key={`${finding.clientId}-${finding.issueCode}-${idx}`} className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)] p-3 flex flex-col gap-1.5">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-1.5">
                            <span className="text-[12px] font-semibold text-[var(--text-primary)]">{finding.clientId}</span>
                            <span className={`text-[10px] font-semibold px-1.5 py-0.5 rounded-full border ${sevCls}`}>{finding.issueCode}</span>
                          </div>
                          {finding.canAutoRepair && (
                            <button
                              type="button"
                              data-testid={`doctor-repair-btn-${idx}`}
                              disabled={repairBusyPath === finding.targetPath}
                              onClick={() => void handleRepair(finding)}
                              className="tako-btn-press h-[26px] px-2.5 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11px] font-semibold inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                            >
                              <Wrench className="h-3 w-3" />
                              <span>{repairBusyPath === finding.targetPath ? "修复中..." : "自动修复（留存快照）"}</span>
                            </button>
                          )}
                        </div>
                        <p className="text-[11.5px] text-[var(--text-secondary)]">{finding.summary}</p>
                        <div className="text-[10.5px] font-mono text-[var(--text-muted)] break-all">{finding.targetPath}</div>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="pt-2 border-t border-[var(--border)] flex flex-col gap-2">
                <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[var(--text-primary)]">
                  <History className="h-3.5 w-3.5 text-[var(--accent)]" />
                  <span>修复快照回滚（{snapshots.length}）</span>
                </div>
                {snapshots.length === 0 ? (
                  <div className="text-[11.5px] text-[var(--text-muted)]">暂无历史修复快照。执行自动修复前会自动备份原配置文件。</div>
                ) : (
                  snapshots.map((snap) => (
                    <div key={snap.snapshotId} className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)] px-3 py-2 flex flex-wrap items-center justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-[11.5px] font-medium text-[var(--text-primary)]">{snap.summary}</div>
                        <div className="text-[10.5px] text-[var(--text-muted)] font-mono">
                          {fmtSnapshotTime(snap.createdAtMs)} · 备份 {snap.filesBackedUp.length} 个文件
                        </div>
                      </div>
                      <button
                        type="button"
                        data-testid={`doctor-undo-btn-${snap.snapshotId}`}
                        disabled={undoBusyId === snap.snapshotId}
                        onClick={() => void handleUndo(snap)}
                        className="h-[26px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:text-[var(--accent)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
                      >
                        <RotateCcw className="h-3 w-3" />
                        <span>{undoBusyId === snap.snapshotId ? "恢复中..." : "撤销恢复原文件"}</span>
                      </button>
                    </div>
                  ))
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
