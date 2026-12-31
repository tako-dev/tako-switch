import { useMemo, useState } from "react";
import { Check, Loader2, Plus, Search, Sparkles, X } from "lucide-react";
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
  onOpenCloudSeats,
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
      item.id.includes(q),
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

  if (mode === "paste") {
    return (
      <div
        data-testid="smart-paste-modal"
        className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--backdrop)] p-3"
        role="dialog"
        aria-modal="true"
      >
        <div className="tako-modal-enter w-full max-w-[480px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-4 flex flex-col gap-3.5">
          <div className="flex items-center justify-between pb-2.5 border-b border-[var(--border)]">
            <div className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-[var(--coral)]" />
              <span className="text-[14.5px] font-bold text-[var(--text-primary)]">
                粘贴配置 / 一句话导入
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
            直接粘贴商家发你的文档、环境变量或 curl 命令，不用自己拆字段：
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
            <div className="rounded-[10px] border border-[var(--success-border)] bg-[var(--success-soft)] px-3 py-2.5 text-[12px] text-[var(--success)] flex flex-col gap-1">
              <div className="font-semibold flex items-center gap-1.5">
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
                  继续保存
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
                  <span>{analyzing ? "识别测通中..." : "一键导入并生效"}</span>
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
      <div className="tako-modal-enter w-full max-w-[760px] max-h-[88vh] rounded-[16px] border border-[var(--border)] bg-[var(--bg-canvas)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden">
        {/* Top Bar matching design-03-preset-wall.png */}
        <div className="px-5 pt-4 pb-2.5 flex flex-wrap items-center justify-between gap-3">
          <h2 className="text-[15px] font-bold text-[var(--text-primary)]">添加供应商</h2>

          <div className="flex items-center gap-3">
            <div className="relative flex items-center">
              <Search className="h-3.5 w-3.5 text-[var(--text-muted)] absolute left-2.5 pointer-events-none" />
              <input
                type="text"
                data-testid="preset-wall-search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="查找供应商..."
                className="h-[30px] w-[180px] sm:w-[210px] rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] pl-8 pr-2.5 text-[12px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
              />
            </div>

            <button
              type="button"
              data-testid="preset-switch-to-paste"
              onClick={() => setMode("paste")}
              className="text-[12.5px] font-semibold text-[var(--accent)] hover:underline cursor-pointer whitespace-nowrap"
            >
              粘贴导入...
            </button>

            <button
              type="button"
              onClick={onClose}
              className="text-[12.5px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              关闭
            </button>
          </div>
        </div>

        <div className="flex-1 overflow-y-auto px-5 pb-5 pt-1 flex flex-col gap-3.5 subtle-scroll">
          {!q && (
            <div className="flex flex-col gap-2">
              <div className="text-[11.5px] font-semibold text-[var(--text-muted)]">
                Tako 与包月席位 · 免填密钥，即开即用
              </div>
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2">
                <div className="rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)] px-3 py-2.5 flex items-center justify-between opacity-80">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <CleanProviderLogo kind="tako_payg" className="h-5 w-5" />
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                        Tako 按量钱包
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] truncate">
                        全模型即开即用
                      </div>
                    </div>
                  </div>
                  <Check className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                </div>

                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    onOpenCloudSeats?.();
                  }}
                  className="rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] px-3 py-2.5 flex items-center justify-between text-left cursor-pointer transition"
                >
                  <div className="flex items-center gap-2.5 min-w-0">
                    <CleanProviderLogo kind="cloud_seats" className="h-5 w-5" />
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                        云端包月坐席
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] truncate">
                        Gemini + Claude 席位
                      </div>
                    </div>
                  </div>
                  <Check className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />
                </button>

                <button
                  type="button"
                  data-testid="preset-custom-top"
                  onClick={() => onSelectPreset(null)}
                  className="rounded-[11px] border border-dashed border-[var(--border-strong)] hover:border-[var(--accent)] px-3 py-2.5 flex items-center gap-2.5 text-left cursor-pointer transition"
                >
                  <Plus className="h-4 w-4 text-[var(--text-secondary)] shrink-0" />
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                      自定义兼容接口
                    </div>
                    <div className="text-[11px] text-[var(--text-muted)] truncate">
                      手填任意 Base URL
                    </div>
                  </div>
                </button>
              </div>
            </div>
          )}

          {mainstreamList.length > 0 && (
            <div className="flex flex-col gap-2">
              <div className="text-[11.5px] font-semibold text-[var(--text-muted)]">
                主流模型厂商 · 已内置端点与兼容协议，只需填 API Key
              </div>
              <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
                {mainstreamList.map((preset) => {
                  const added = isPresetAdded(preset);
                  return (
                    <button
                      key={preset.id}
                      type="button"
                      data-testid={`preset-vendor-${preset.id}`}
                      onClick={() => onSelectPreset(preset)}
                      className={`rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] px-3 py-2.5 flex items-center justify-between gap-2 text-left cursor-pointer transition ${
                        added ? "opacity-80" : ""
                      }`}
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <CleanProviderLogo
                          name={preset.name}
                          baseUrl={preset.baseUrl}
                          protocol={preset.protocol}
                          className="h-5 w-5"
                        />
                        <div className="min-w-0">
                          <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                            {preset.name}
                          </div>
                          <div className="text-[11px] text-[var(--text-muted)] truncate">
                            {preset.hostLabel}
                          </div>
                        </div>
                      </div>
                      {added && <Check className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />}
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          <div className="flex flex-col gap-2">
            <div className="text-[11.5px] font-semibold text-[var(--text-muted)]">
              聚合中转与自定义 · 一个密钥背后多家供应商
            </div>
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-2">
              {relayList.map((preset) => {
                const added = isPresetAdded(preset);
                return (
                  <button
                    key={preset.id}
                    type="button"
                    data-testid={`preset-vendor-${preset.id}`}
                    onClick={() => onSelectPreset(preset)}
                    className={`rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--border-strong)] px-3 py-2.5 flex items-center justify-between gap-2 text-left cursor-pointer transition ${
                      added ? "opacity-80" : ""
                    }`}
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      <CleanProviderLogo
                        name={preset.name}
                        baseUrl={preset.baseUrl}
                        protocol={preset.protocol}
                        className="h-5 w-5"
                      />
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                          {preset.name}
                        </div>
                        <div className="text-[11px] text-[var(--text-muted)] truncate">
                          {preset.hostLabel}
                        </div>
                      </div>
                    </div>
                    {added && <Check className="h-3.5 w-3.5 text-[var(--success)] shrink-0" />}
                  </button>
                );
              })}

              <button
                type="button"
                data-testid="preset-custom-provider"
                onClick={() => onSelectPreset(null)}
                className="rounded-[11px] border border-dashed border-[var(--border-strong)] hover:border-[var(--accent)] px-3 py-2.5 flex items-center gap-2.5 text-left cursor-pointer transition"
              >
                <Plus className="h-4 w-4 text-[var(--text-secondary)] shrink-0" />
                <div className="min-w-0">
                  <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                    自定义接口
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] truncate">
                    任意兼容 Base URL
                  </div>
                </div>
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
