import { Plus, Trash2 } from "lucide-react";
import type { BudgetWindowKind, ProtocolDialect } from "../../lib/planLedgerApi";

export interface MappingRow {
  id: string;
  pattern: string;
  upstream: string;
}

export type QuotaMode = "none" | "http_probe" | "local_budget";

const SMALL_CLS =
  "h-[30px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2 text-[11.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]";

const PROTOCOL_OPTIONS: { value: ProtocolDialect; label: string }[] = [
  { value: "open_ai_chat", label: "OpenAI 兼容协议（DeepSeek / Kimi / OpenRouter 等）" },
  { value: "anthropic_messages", label: "Anthropic Messages 协议（Claude 兼容接口）" },
  { value: "gemini_native", label: "Google Gemini 原生协议" },
  { value: "open_ai_responses", label: "OpenAI Responses 协议（Codex 接口）" },
];

const BUDGET_WINDOWS: { value: BudgetWindowKind; label: string }[] = [
  { value: "rolling5h", label: "每 5 小时" },
  { value: "daily", label: "每天" },
  { value: "weekly", label: "每周" },
  { value: "monthly30d", label: "每 30 天" },
];

export interface PlanAdvancedFieldsProps {
  protocol: ProtocolDialect;
  setProtocol: (next: ProtocolDialect) => void;
  rows: MappingRow[];
  setRows: React.Dispatch<React.SetStateAction<MappingRow[]>>;
  defaultUpstreamModel: string;
  setDefaultUpstreamModel: (next: string) => void;
  quotaMode: QuotaMode;
  setQuotaMode: (next: QuotaMode) => void;
  probeEndpoint: string;
  setProbeEndpoint: (next: string) => void;
  probeRemainPath: string;
  setProbeRemainPath: (next: string) => void;
  probeTotalPath: string;
  setProbeTotalPath: (next: string) => void;
  probeCurrency: string;
  setProbeCurrency: (next: string) => void;
  budgetWindow: BudgetWindowKind;
  setBudgetWindow: (next: BudgetWindowKind) => void;
  budgetMaxTokens: string;
  setBudgetMaxTokens: (next: string) => void;
  budgetMaxRequests: string;
  setBudgetMaxRequests: (next: string) => void;
}

export function PlanAdvancedFields({
  protocol,
  setProtocol,
  rows,
  setRows,
  defaultUpstreamModel,
  setDefaultUpstreamModel,
  quotaMode,
  setQuotaMode,
  probeEndpoint,
  setProbeEndpoint,
  probeRemainPath,
  setProbeRemainPath,
  probeTotalPath,
  setProbeTotalPath,
  probeCurrency,
  setProbeCurrency,
  budgetWindow,
  setBudgetWindow,
  budgetMaxTokens,
  setBudgetMaxTokens,
  budgetMaxRequests,
  setBudgetMaxRequests,
}: PlanAdvancedFieldsProps) {
  return (
    <div className="flex flex-col gap-2.5 rounded-[11px] border border-[var(--border)] bg-[var(--bg-subtle)]/65 p-3">
      <label className="flex flex-col gap-1">
        <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
          接口协议格式
        </span>
        <select
          data-testid="plan-select-protocol"
          value={protocol}
          onChange={(e) => setProtocol(e.target.value as ProtocolDialect)}
          className={`${SMALL_CLS} h-[32px]`}
        >
          {PROTOCOL_OPTIONS.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      </label>

      <div
        data-testid="plan-model-mappings"
        className="flex flex-col gap-1.5 pt-2 border-t border-[var(--border)]"
      >
        <div className="flex items-center justify-between">
          <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">
            模型名称映射
          </span>
          <button
            type="button"
            onClick={() =>
              setRows((prev) => [
                ...prev,
                { id: `row-${Date.now()}-${prev.length}`, pattern: "", upstream: "" },
              ])
            }
            className="h-[24px] px-2 rounded-[6px] border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[11px] font-medium text-[var(--accent)] inline-flex items-center gap-1 cursor-pointer"
          >
            <Plus className="h-3 w-3" />
            <span>添加映射</span>
          </button>
        </div>
        {rows.map((row) => (
          <div key={row.id} className="grid grid-cols-[1fr_1fr_auto] gap-1.5 items-center">
            <input
              type="text"
              value={row.pattern}
              onChange={(e) =>
                setRows((p) =>
                  p.map((r) => (r.id === row.id ? { ...r, pattern: e.target.value } : r)),
                )
              }
              placeholder="入站匹配 (如 claude-*)"
              className={`${SMALL_CLS} font-mono`}
            />
            <input
              type="text"
              value={row.upstream}
              onChange={(e) =>
                setRows((p) =>
                  p.map((r) => (r.id === row.id ? { ...r, upstream: e.target.value } : r)),
                )
              }
              placeholder="上游真实模型 ID"
              className={`${SMALL_CLS} font-mono`}
            />
            <button
              type="button"
              onClick={() => setRows((p) => p.filter((r) => r.id !== row.id))}
              className="h-[30px] w-[30px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[var(--text-muted)] hover:text-[var(--danger)] inline-flex items-center justify-center cursor-pointer"
            >
              <Trash2 className="h-3.5 w-3.5" />
            </button>
          </div>
        ))}
        <input
          type="text"
          value={defaultUpstreamModel}
          onChange={(e) => setDefaultUpstreamModel(e.target.value)}
          placeholder="默认模型名（选填）"
          className={`${SMALL_CLS} font-mono`}
        />
      </div>

      <div className="flex flex-col gap-1.5 pt-2 border-t border-[var(--border)]">
        <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">余额查询</span>
        <select
          data-testid="plan-quota-mode"
          value={quotaMode}
          onChange={(e) => setQuotaMode(e.target.value as QuotaMode)}
          className={`${SMALL_CLS} h-[32px]`}
        >
          <option value="none">不查询余额</option>
          <option value="http_probe">从服务商接口读取余额</option>
          <option value="local_budget">按本地周期预算估算</option>
        </select>

        {quotaMode === "http_probe" && (
          <div className="grid grid-cols-2 gap-1.5">
            <input
              type="text"
              value={probeEndpoint}
              onChange={(e) => setProbeEndpoint(e.target.value)}
              placeholder="余额接口路径"
              className={`${SMALL_CLS} font-mono`}
            />
            <input
              type="text"
              value={probeRemainPath}
              onChange={(e) => setProbeRemainPath(e.target.value)}
              placeholder="剩余字段路径"
              className={`${SMALL_CLS} font-mono`}
            />
            <input
              type="text"
              value={probeTotalPath}
              onChange={(e) => setProbeTotalPath(e.target.value)}
              placeholder="总额字段 (选填)"
              className={`${SMALL_CLS} font-mono`}
            />
            <input
              type="text"
              value={probeCurrency}
              onChange={(e) => setProbeCurrency(e.target.value)}
              placeholder="币种 (USD / CNY)"
              className={SMALL_CLS}
            />
          </div>
        )}

        {quotaMode === "local_budget" && (
          <div className="grid grid-cols-3 gap-1.5">
            <select
              value={budgetWindow}
              onChange={(e) => setBudgetWindow(e.target.value as BudgetWindowKind)}
              className={SMALL_CLS}
            >
              {BUDGET_WINDOWS.map((w) => (
                <option key={w.value} value={w.value}>
                  {w.label}
                </option>
              ))}
            </select>
            <input
              type="number"
              min={0}
              value={budgetMaxTokens}
              onChange={(e) => setBudgetMaxTokens(e.target.value)}
              placeholder="Token 上限"
              className={SMALL_CLS}
            />
            <input
              type="number"
              min={0}
              value={budgetMaxRequests}
              onChange={(e) => setBudgetMaxRequests(e.target.value)}
              placeholder="次数上限"
              className={SMALL_CLS}
            />
          </div>
        )}
      </div>
    </div>
  );
}
