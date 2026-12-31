import {
  CheckCircle2,
  KeyRound,
  RotateCcw,
  ShieldCheck,
  Sliders,
  Sparkles,
  Stethoscope,
  Wallet,
} from "lucide-react";
import type {
  ComputePlan,
  DoctorActionCard,
  ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { TakoBrandMark } from "../BrandIcons";
import {
  ClientTargetIcon,
  ComputePlanBrandIcon,
  ModelNameIcon,
} from "../plans/PlanAndClientIcons";

export interface DoctorChatItem {
  id: string;
  role: "user" | "assistant";
  text: string;
  hadSecretRedacted?: boolean;
  actions?: DoctorActionCard[];
  createdPlan?: ComputePlan | null;
  pendingPlanDraft?: ProposedPlanDraft | null;
  suggestedReplies?: string[];
}

export function maskSecretsClientSide(input: string): {
  masked: string;
  redacted: boolean;
} {
  let redacted = false;
  const maskOne = (tok: string) => {
    const clean = tok.trim();
    if (clean.length <= 8) return "•••";
    redacted = true;
    const p = clean.startsWith("sk-") && clean.length > 10 ? 6 : 4;
    return `${clean.slice(0, p)}•••${clean.slice(-4)}`;
  };
  let out = input.replace(
    /\b(sk-[A-Za-z0-9_.:+/=-]{9,}|cr_[A-Za-z0-9_.:+/=-]{9,}|gsk_[A-Za-z0-9_.:+/=-]{9,}|xai-[A-Za-z0-9_.:+/=-]{9,}|AIza[A-Za-z0-9_.:+/=-]{16,})/g,
    (m) => maskOne(m),
  );
  out = out.replace(
    /\b(Bearer\s+)([A-Za-z0-9_.:+/=-]{10,})/gi,
    (_m, pfx: string, tok: string) => {
      if (tok.includes("•••")) return `${pfx}${tok}`;
      return `${pfx}${maskOne(tok)}`;
    },
  );
  out = out.replace(
    /\b((?:x-api-key|api[_-]?key)\s*[:=]\s*["']?)([A-Za-z0-9_.:+/=-]{6,})/gi,
    (_m, pfx: string, tok: string) => {
      if (tok.includes("•••")) return `${pfx}${tok}`;
      return `${pfx}${maskOne(tok)}`;
    },
  );
  return { masked: out, redacted };
}

function renderActionIcon(action: DoctorActionCard) {
  if (action.clientId) return <ClientTargetIcon clientId={action.clientId} size="md" />;
  if (action.planKind || action.protocol || action.baseUrl) {
    return (
      <ComputePlanBrandIcon
        kind={action.planKind ?? "third_party_token_plan"}
        protocol={action.protocol}
        name={action.title}
        baseUrl={action.baseUrl}
        size="md"
      />
    );
  }
  if (action.kind === "quota_report") {
    return (
      <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
        <Wallet className="h-4 w-4" />
      </span>
    );
  }
  if (action.kind === "undone_change") {
    return (
      <span className="h-7 w-7 rounded-[8px] bg-[var(--warning-soft)] text-[var(--warning)] inline-flex items-center justify-center shrink-0">
        <RotateCcw className="h-4 w-4" />
      </span>
    );
  }
  return (
    <span className="h-7 w-7 rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
      <CheckCircle2 className="h-4 w-4" />
    </span>
  );
}

export function DoctorWelcomeCard({
  greeting,
  sending,
  onSendPrompt,
  onPrefillThirdParty,
}: {
  greeting: string;
  sending: boolean;
  onSendPrompt: (text: string) => void;
  onPrefillThirdParty: () => void;
}) {
  return (
    <div className="flex items-start gap-2.5">
      <TakoBrandMark className="h-7 w-7 rounded-[8px] shrink-0 mt-0.5" />
      <div className="flex-1 min-w-0 flex flex-col gap-2.5">
        <div className="rounded-[13px] rounded-tl-[4px] border border-[var(--border)] bg-[var(--bg-subtle)] px-3.5 py-2.5 text-[12.5px] text-[var(--text-primary)] leading-relaxed">
          {greeting}
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
          <button
            type="button"
            data-testid="doctor-quick-check"
            disabled={sending}
            onClick={() => onSendPrompt("软件打不开或连不上，帮我全面检查修好")}
            className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:bg-[var(--bg-subtle)] p-2.5 text-left flex items-center gap-2.5 transition cursor-pointer disabled:opacity-50"
          >
            <span className="h-8 w-8 rounded-[8px] bg-[var(--success-soft)] text-[var(--success)] inline-flex items-center justify-center shrink-0">
              <Stethoscope className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                软件连不上 / 报错
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                一键全面体检并自动修复
              </div>
            </div>
          </button>

          <button
            type="button"
            data-testid="doctor-quick-thirdparty"
            disabled={sending}
            onClick={onPrefillThirdParty}
            className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:bg-[var(--bg-subtle)] p-2.5 text-left flex items-center gap-2.5 transition cursor-pointer disabled:opacity-50"
          >
            <span className="h-8 w-8 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <KeyRound className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                配第三方接口和 Key
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                直接粘贴地址与密钥自动配好
              </div>
            </div>
          </button>

          <button
            type="button"
            data-testid="doctor-quick-official"
            disabled={sending}
            onClick={() => onSendPrompt("帮我把软件恢复成官方原版")}
            className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:bg-[var(--bg-subtle)] p-2.5 text-left flex items-center gap-2.5 transition cursor-pointer disabled:opacity-50"
          >
            <span className="h-8 w-8 rounded-[8px] bg-[var(--coral-soft)] text-[var(--coral)] inline-flex items-center justify-center shrink-0">
              <RotateCcw className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                恢复成官方原版
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                切回软件自带官方直连模式
              </div>
            </div>
          </button>

          <button
            type="button"
            data-testid="doctor-quick-quota"
            disabled={sending}
            onClick={() => onSendPrompt("看看我现在还剩多少额度和今日用量")}
            className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:bg-[var(--bg-subtle)] p-2.5 text-left flex items-center gap-2.5 transition cursor-pointer disabled:opacity-50"
          >
            <span className="h-8 w-8 rounded-[8px] bg-[var(--warning-soft)] text-[var(--warning)] inline-flex items-center justify-center shrink-0">
              <Wallet className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate">
                查剩余额度与用量
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] truncate">
                查看当前余额与今日消耗
              </div>
            </div>
          </button>
        </div>
      </div>
    </div>
  );
}

export function DoctorMessageBubble({
  msg,
  sending,
  undoneIds,
  undoBusyId,
  onUndoSnapshot,
  onApplyDraft,
  onSendPrompt,
}: {
  msg: DoctorChatItem;
  sending: boolean;
  undoneIds: Record<string, boolean>;
  undoBusyId: string | null;
  onUndoSnapshot: (snapshotId: string) => void;
  onApplyDraft: (draft: ProposedPlanDraft) => void;
  onSendPrompt: (text: string) => void;
}) {
  if (msg.role === "user") {
    return (
      <div className="flex flex-col items-end gap-1">
        <div className="max-w-[85%] rounded-[13px] rounded-tr-[4px] bg-[var(--accent)] text-[var(--on-accent)] px-3.5 py-2 text-[12.5px] leading-relaxed break-words whitespace-pre-wrap">
          {msg.text}
        </div>
        {msg.hadSecretRedacted && (
          <span className="inline-flex items-center gap-1 text-[10.5px] text-[var(--success)]">
            <ShieldCheck className="h-3 w-3" />
            <span>密钥已自动打码并安全保存在本机</span>
          </span>
        )}
      </div>
    );
  }

  return (
    <div className="flex items-start gap-2.5">
      <TakoBrandMark className="h-7 w-7 rounded-[8px] shrink-0 mt-0.5" />
      <div className="flex-1 min-w-0 flex flex-col gap-2">
        <div className="rounded-[13px] rounded-tl-[4px] border border-[var(--border)] bg-[var(--bg-subtle)] px-3.5 py-2.5 text-[12.5px] text-[var(--text-primary)] leading-relaxed whitespace-pre-wrap">
          {msg.text.replace(/\*\*/g, "")}
        </div>

        {msg.actions && msg.actions.length > 0 && (
          <div className="flex flex-col gap-1.5">
            {msg.actions.map((act, idx) => {
              const snapId = act.undoSnapshotId;
              const isUndone = snapId ? Boolean(undoneIds[snapId]) : false;
              return (
                <div
                  key={`${act.kind}-${idx}`}
                  className="rounded-[11px] border border-[var(--border)] bg-[var(--bg-card)] p-2.5 flex items-start justify-between gap-2.5 shadow-[var(--shadow-card)]"
                >
                  <div className="flex items-start gap-2.5 min-w-0">
                    {renderActionIcon(act)}
                    <div className="min-w-0">
                      <div className="text-[12px] font-semibold text-[var(--text-primary)]">
                        {act.title}
                      </div>
                      <div className="text-[11px] text-[var(--text-secondary)] leading-snug mt-0.5">
                        {act.detail}
                      </div>
                    </div>
                  </div>

                  {snapId && (
                    <button
                      type="button"
                      data-testid={`doctor-undo-btn-${snapId}`}
                      disabled={isUndone || undoBusyId === snapId}
                      onClick={() => onUndoSnapshot(snapId)}
                      className="shrink-0 h-[26px] px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:border-[var(--accent-border)] hover:text-[var(--accent)] text-[11px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-45"
                    >
                      <RotateCcw className="h-3 w-3" />
                      <span>
                        {isUndone ? "已撤回" : undoBusyId === snapId ? "撤回中..." : "撤销修改"}
                      </span>
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {msg.pendingPlanDraft && (
          <div className="rounded-[11px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/55 p-3 flex flex-col gap-2">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 min-w-0">
                <ComputePlanBrandIcon
                  kind="third_party_token_plan"
                  protocol={msg.pendingPlanDraft.protocol}
                  name={msg.pendingPlanDraft.name}
                  baseUrl={msg.pendingPlanDraft.baseUrl}
                  size="md"
                />
                <div className="min-w-0">
                  <div className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate">
                    {msg.pendingPlanDraft.name}
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] font-mono truncate">
                    {msg.pendingPlanDraft.baseUrl}
                  </div>
                </div>
              </div>
              <span className="shrink-0 text-[10.5px] font-semibold px-2 py-0.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] text-[var(--success)]">
                {msg.pendingPlanDraft.probeVerified ? "已测通" : "已识别"}
              </span>
            </div>

            {msg.pendingPlanDraft.discoveredModels.length > 0 && (
              <div className="flex flex-wrap items-center gap-1">
                {msg.pendingPlanDraft.discoveredModels.slice(0, 5).map((m) => (
                  <span
                    key={m}
                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] text-[10.5px] text-[var(--text-secondary)]"
                  >
                    <ModelNameIcon model={m} size="sm" />
                    <span className="font-mono truncate max-w-[130px]">{m}</span>
                  </span>
                ))}
              </div>
            )}

            <button
              type="button"
              data-testid="doctor-apply-draft-btn"
              onClick={() => onApplyDraft(msg.pendingPlanDraft!)}
              className="tako-btn-press h-[30px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[11.5px] font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer"
            >
              {msg.createdPlan ? (
                <>
                  <Sliders className="h-3.5 w-3.5" />
                  <span>微调模型映射与高级参数</span>
                </>
              ) : (
                <>
                  <Sparkles className="h-3.5 w-3.5" />
                  <span>打开配置卡片补填并启用</span>
                </>
              )}
            </button>
          </div>
        )}

        {msg.suggestedReplies && msg.suggestedReplies.length > 0 && (
          <div className="flex flex-wrap gap-1.5 pt-0.5">
            {msg.suggestedReplies.map((chip) => (
              <button
                key={chip}
                type="button"
                disabled={sending}
                onClick={() => onSendPrompt(chip)}
                className="h-[26px] px-2.5 rounded-full border border-[var(--border)] bg-[var(--bg-card)] hover:border-[var(--accent-border)] hover:text-[var(--accent)] text-[11px] font-medium text-[var(--text-secondary)] cursor-pointer transition disabled:opacity-50"
              >
                {chip}
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
