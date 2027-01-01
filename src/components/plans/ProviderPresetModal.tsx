import { useMemo, useState } from "react";
import {
  Check,
  ChevronRight,
  Flame,
  Layers,
  Loader2,
  Plus,
  Search,
  Sparkles,
  X,
  Zap,
} from "lucide-react";
import {
  planLedgerApi,
  type ComputePlan,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import {
  CleanProviderLogo,
  VENDOR_PRESETS,
  type VendorPresetItem,
} from "./vendorPresets";

export interface ProviderPresetModalProps {
  open: boolean;
  initialMode?: "presets" | "paste";
  existingPlans: ComputePlan[];
  onClose: () => void;
  onSelectPreset: (preset: VendorPresetItem | null) => void;
  onSelectSmartDraft: (draft: ProposedPlanDraft) => void;
  onSmartImported: () => void;
  onOpenCloudSeats?: () => void;
  onNotify: (msg: string) => void;
}

export function ProviderPresetModal({
  open,
  initialMode = "presets",
  existingPlans,
  onClose,
  onSelectPreset,
  onSelectSmartDraft,
  onSmartImported,
  onNotify,
}: ProviderPresetModalProps) {
  const [mode, setMode] = useState<"presets" | "paste">(initialMode);
  const [query, setQuery] = useState("");
  const [pasteText, setPasteText] = useState("");
  const [analyzing, setAnalyzing] = useState(false);
  const [parsedDraft, setParsedDraft] = useState<ProposedPlanDraft | null>(null);
  const [pasteError, setPasteError] = useState<string | null>(null);

  const existingHosts = useMemo(() => {
    const hosts = new Set<string>();
    for (const p of existingPlans) {
      if (!p.baseUrl) continue;
      try {
        hosts.add(new URL(p.baseUrl).host.toLowerCase());
      } catch {
        hosts.add(p.baseUrl.toLowerCase());
      }
    }
    return hosts;
  }, [existingPlans]);

  if (!open) return null;

  const q = query.trim().toLowerCase();
  const filteredPresets = VENDOR_PRESETS.filter(
    (item) =>
      !q ||
      item.name.toLowerCase().includes(q) ||
      item.hostLabel.toLowerCase().includes(q) ||
      item.id.includes(q) ||
      item.models.some((m) => m.toLowerCase().includes(q)),
  );
  const mainstreamList = filteredPresets.filter((p) => p.category === "mainstream");
  const relayList = filteredPresets.filter((p) => p.category === "relay");

  const isPresetAdded = (preset: VendorPresetItem) => {
    try {
      return existingHosts.has(new URL(preset.baseUrl).host.toLowerCase());
    } catch {
      return false;
    }
  };

  const handleAnalyzePaste = async () => {
    const text = pasteText.trim();
    if (!text) {
      setPasteError("请先粘贴服务商给你的配置文档、环境变量或一句需求");
      return;
    }
    setAnalyzing(true);
    setPasteError(null);
    try {
      const reply = await planLedgerApi.doctorChatTurn({
        userMessage: text,
        history: [],
        allowAutoFix: true,
      });
      if (reply.createdPlan) {
        onNotify(`已自动导入并启用：${reply.createdPlan.name}`);
        window.dispatchEvent(new CustomEvent("tako:plans-updated"));
        onSmartImported();
        onClose();
        return;
      }
      if (reply.pendingPlanDraft) {
        setParsedDraft(reply.pendingPlanDraft);
        return;
      }
      const draft = await planLedgerApi.doctorAnalyzePlanDoc(text, null, true);
      setParsedDraft(draft);
    } catch (err) {
      setPasteError(err instanceof Error ? err.message : String(err));
    } finally {
      setAnalyzing(false);
    }
  };

  const renderPresetCard = (preset: VendorPresetItem) => {
    const added = isPresetAdded(preset);
    const hasDual = Boolean(preset.anthropicBaseUrl);
    return (
      <button
        key={preset.id}
        type="button"
        data-testid={`preset-vendor-${preset.id}`}
        onClick={() => onSelectPreset(preset)}
        className={`group rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent)] hover:shadow-xs px-3 py-2.5 flex items-center justify-between gap-2.5 text-left cursor-pointer transition ${
          added ? "opacity-85" : ""
        }`}
      >
        <div className="flex items-center gap-2.5 min-w-0">
          <span className="h-8 w-8 rounded-[9px] border border-[var(--border)] bg-[var(--bg-subtle)]/65 inline-flex items-center justify-center shrink-0">
            <CleanProviderLogo
              name={preset.name}
              baseUrl={preset.baseUrl}
              protocol={preset.protocol}
              className="h-4.5 w-4.5"
            />
          </span>
          <div className="min-w-0">
            <div className="flex items-center gap-1.5 min-w-0">
              <span className="text-[12.5px] font-bold text-[var(--text-primary)] truncate">
                {preset.name}
              </span>
              {hasDual && !added && (
                <span
                  title="已内置官方原生 Anthropic + OpenAI 双通道"
                  className="text-[9.5px] font-semibold px-1.5 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center gap-0.5 shrink-0"
                >
                  <Zap className="h-2.5 w-2.5" />
                  <span>双通道</span>
                </span>
              )}
            </div>
            <div className="text-[11px] text-[var(--text-muted)] truncate mt-0.5 font-mono">
              {preset.models.slice(0, 2).join(" · ")}
            </div>
          </div>
        </div>
        {added ? (
          <span className="h-5 w-5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <Check className="h-3 w-3" />
          </span>
        ) : (
          <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)] group-hover:text-[var(--accent)] shrink-0 transition" />
        )}
      </button>
    );
  };

  if (mode === "paste") {
    return (
      <div
        data-testid="smart-paste-modal"
        className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3"
        role="dialog"
        aria-modal="true"
      >
        <div className="tako-modal-enter w-full max-w-[500px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-4 flex flex-col gap-3.5">
          <div className="flex items-center justify-between pb-2.5 border-b border-[var(--border)]">
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-[var(--accent)]" />
              <span className="text-[14.5px] font-bold text-[var(--text-primary)]">
                粘贴配置文档 / 一句话导入
              </span>
              <span className="text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)]">
                AI 自动识别
              </span>
            </div>
            <button
              type="button"
              onClick={onClose}
              className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <p className="text-[12px] text-[var(--text-secondary)]">
            把商家发你的接入文档、环境变量或 curl 命令整段粘进来，自动识别端点、测通并填好映射：
          </p>

          <textarea
            data-testid="smart-paste-textarea"
            rows={4}
            value={pasteText}
            onChange={(e) => {
              setPasteText(e.target.value);
              setParsedDraft(null);
              setPasteError(null);
            }}
            placeholder={
              "例如：\nANTHROPIC_BASE_URL=https://open.bigmodel.cn/api/anthropic\nANTHROPIC_AUTH_TOKEN=sk-...\n帮我配给 Claude Code 用"
            }
            className="w-full rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/70 p-3 font-mono text-[12px] leading-relaxed text-[var(--text-primary)] outline-none focus:border-[var(--accent)] resize-none"
          />

          {pasteError && (
            <div className="rounded-[9px] border border-[var(--danger-border)] bg-[var(--danger-soft)] px-3 py-2 text-[12px] text-[var(--danger)]">
              {pasteError}
            </div>
          )}

          {parsedDraft && (
            <div className="rounded-[10px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/55 px-3 py-2.5 text-[12px] text-[var(--text-primary)] flex flex-col gap-1">
              <div className="font-semibold flex items-center gap-1.5 text-[var(--accent)]">
                <Check className="h-3.5 w-3.5 shrink-0" />
                <span>已自动识别：{parsedDraft.name}</span>
              </div>
              <div className="text-[11px] opacity-90">
                {parsedDraft.baseUrl}
                {parsedDraft.probeVerified
                  ? ` · 连通性探测通过${parsedDraft.probeLatencyMs ? ` (${parsedDraft.probeLatencyMs} ms)` : ""}`
                  : ""}
              </div>
            </div>
          )}

          <div className="flex items-center justify-between pt-2 border-t border-[var(--border)]">
            <button
              type="button"
              onClick={() => setMode("presets")}
              className="text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              ← 返回厂商列表
            </button>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={onClose}
                className="h-[31px] px-3 rounded-[8px] text-[12px] text-[var(--text-secondary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                取消
              </button>
              {parsedDraft ? (
                <button
                  type="button"
                  data-testid="smart-paste-confirm-btn"
                  onClick={() => onSelectSmartDraft(parsedDraft)}
                  className="h-[31px] px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold cursor-pointer"
                >
                  继续确认客户端映射 →
                </button>
              ) : (
                <button
                  type="button"
                  data-testid="smart-paste-run-btn"
                  disabled={analyzing}
                  onClick={() => void handleAnalyzePaste()}
                  className="h-[31px] px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  {analyzing && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
                  <span>{analyzing ? "识别测通中..." : "一键识别并生效"}</span>
                </button>
              )}
            </div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      data-testid="provider-preset-wall"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3"
      role="dialog"
      aria-modal="true"
    >
      <div className="tako-modal-enter w-full max-w-[780px] max-h-[88vh] rounded-[16px] border border-[var(--border)] bg-[var(--bg-canvas)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden">
        {/* Top Bar */}
        <div className="px-5 pt-4 pb-3 border-b border-[var(--border)] bg-[var(--bg-card)] flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-[15px] font-bold text-[var(--text-primary)]">
              选择你的自带密钥所属厂商
            </h2>
            <p className="text-[11.5px] text-[var(--text-muted)] mt-0.5">
              点选厂商后已自动配好双通道与三档模型，只需粘贴 1 行 API Key
            </p>
          </div>

          <div className="flex items-center gap-2.5">
            <div className="relative flex items-center">
              <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 pointer-events-none" />
              <input
                type="text"
                data-testid="preset-wall-search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜厂商或模型 (如 glm-5)..."
                className="h-[31px] w-[176px] sm:w-[205px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 pl-8 pr-2.5 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)] focus:bg-[var(--bg-card)]"
              />
            </div>

            <button
              type="button"
              data-testid="preset-switch-to-paste"
              onClick={() => setMode("paste")}
              className="h-[31px] px-3 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:bg-[var(--accent-border)] text-[12px] font-semibold text-[var(--accent)] inline-flex items-center gap-1.5 cursor-pointer whitespace-nowrap transition"
            >
              <Sparkles className="h-3.5 w-3.5" />
              <span>粘贴文档自动识别</span>
            </button>

            <button
              type="button"
              onClick={onClose}
              aria-label="关闭"
              className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-5 py-4 flex flex-col gap-4 subtle-scroll">
          {mainstreamList.length > 0 && (
            <div className="flex flex-col gap-2">
              <div className="inline-flex items-center gap-1.5 text-[12px] font-bold text-[var(--text-primary)]">
                <Flame className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>主流模型官方直连与包月 Coding Plan</span>
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-2 min-[740px]:grid-cols-3 gap-2.5">
                {mainstreamList.map(renderPresetCard)}
              </div>
            </div>
          )}

          <div className="flex flex-col gap-2">
            <div className="inline-flex items-center gap-1.5 text-[12px] font-bold text-[var(--text-primary)]">
              <Layers className="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>聚合平台与任意自定义兼容接口</span>
            </div>
            <div className="grid grid-cols-1 sm:grid-cols-2 min-[740px]:grid-cols-3 gap-2.5">
              {relayList.map(renderPresetCard)}

              <button
                type="button"
                data-testid="preset-custom-provider"
                onClick={() => onSelectPreset(null)}
                className="group rounded-[12px] border border-dashed border-[var(--border-strong)] hover:border-[var(--accent)] bg-[var(--bg-card)]/60 px-3 py-2.5 flex items-center justify-between gap-2.5 text-left cursor-pointer transition"
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <span className="h-8 w-8 rounded-[9px] border border-dashed border-[var(--border-strong)] inline-flex items-center justify-center text-[var(--text-secondary)] shrink-0">
                    <Plus className="h-4 w-4" />
                  </span>
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-bold text-[var(--text-primary)] truncate">
                      自定义兼容接口
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)] truncate mt-0.5">
                      手填任意 Base URL 与模型
                    </div>
                  </div>
                </div>
                <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)] group-hover:text-[var(--accent)] shrink-0" />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
