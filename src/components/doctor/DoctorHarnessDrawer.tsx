import { useCallback, useEffect, useRef, useState } from "react";
import { History, RotateCcw, Send, X } from "lucide-react";
import {
  planLedgerApi,
  type DoctorChatTurnMessage,
  type DoctorUndoReceipt,
  type ProposedPlanDraft,
} from "../../lib/planLedgerApi";
import { useHostSdk, type DoctorDrawerTab } from "../../sdk/hostSdk";
import { TakoBrandMark } from "../BrandIcons";
import {
  DoctorMessageBubble,
  DoctorWelcomeCard,
  maskSecretsClientSide,
  type DoctorChatItem,
} from "./DoctorChatWidgets";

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
  initialTab = "client-doctor",
  onClose,
  onApplyPlanDraft,
  onNotify,
}: DoctorHarnessDrawerProps) {
  const hostSdk = useHostSdk();
  const notify = onNotify ?? hostSdk.notify;

  const [messages, setMessages] = useState<DoctorChatItem[]>([]);
  const [inputText, setInputText] = useState("");
  const [sending, setSending] = useState(false);
  const [snapshots, setSnapshots] = useState<DoctorUndoReceipt[]>([]);
  const [showBackups, setShowBackups] = useState(false);
  const [undoneIds, setUndoneIds] = useState<Record<string, boolean>>({});
  const [undoBusyId, setUndoBusyId] = useState<string | null>(null);

  const scrollEndRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);

  const refreshSnapshots = useCallback(async () => {
    try {
      setSnapshots(await planLedgerApi.doctorListUndoSnapshots());
    } catch {
      // ignore non-critical snapshot list error in preview
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    void refreshSnapshots();
    window.setTimeout(() => inputRef.current?.focus(), 60);
  }, [open, refreshSnapshots]);

  useEffect(() => {
    scrollEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [messages, sending]);

  if (!open) return null;

  const dispatchPlansUpdated = () => {
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent("tako:plans-updated"));
    }
  };

  const sendUserMessage = async (rawContent: string) => {
    const trimmed = rawContent.trim();
    if (!trimmed || sending) return;
    const { masked, redacted } = maskSecretsClientSide(trimmed);
    const userMsgId = `u-${Date.now()}`;
    const historyPayload: DoctorChatTurnMessage[] = messages.slice(-8).map((m) => ({
      role: m.role,
      text: m.text,
    }));

    setInputText("");
    setMessages((prev) => [
      ...prev,
      { id: userMsgId, role: "user", text: masked, hadSecretRedacted: redacted },
    ]);
    setSending(true);

    try {
      const reply = await planLedgerApi.doctorChatTurn({
        userMessage: trimmed,
        history: historyPayload,
        allowAutoFix: true,
      });
      setMessages((prev) => [
        ...prev.map((m) =>
          m.id === userMsgId
            ? {
                ...m,
                text: reply.maskedUserText || m.text,
                hadSecretRedacted: Boolean(m.hadSecretRedacted || reply.hadSecretRedacted),
              }
            : m,
        ),
        {
          id: `a-${Date.now()}`,
          role: "assistant",
          text: reply.replyText,
          actions: reply.actions,
          createdPlan: reply.createdPlan ?? null,
          pendingPlanDraft: reply.pendingPlanDraft ?? null,
          suggestedReplies: reply.suggestedReplies,
        },
      ]);
      if (
        reply.createdPlan ||
        reply.actions.some((a) =>
          ["created_plan", "bound_client", "restored_official"].includes(a.kind),
        )
      ) {
        dispatchPlansUpdated();
      }
      await refreshSnapshots();
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      setMessages((prev) => [
        ...prev,
        {
          id: `a-err-${Date.now()}`,
          role: "assistant",
          text: `抱歉，刚才处理时遇到一点问题：${msg}。你可以换个说法再发一次，或直接把接口地址和密钥发给我。`,
        },
      ]);
    } finally {
      setSending(false);
    }
  };

  const handleUndoSnapshot = async (snapshotId: string) => {
    setUndoBusyId(snapshotId);
    try {
      await planLedgerApi.doctorUndoRepair(snapshotId);
      setUndoneIds((prev) => ({ ...prev, [snapshotId]: true }));
      notify("已撤销刚才的修改并恢复原配置");
      setMessages((prev) => [
        ...prev,
        {
          id: `a-undo-${Date.now()}`,
          role: "assistant",
          text: "已经帮你撤销刚才的修改，恢复到修改前的原样啦。",
        },
      ]);
      await refreshSnapshots();
    } catch (err) {
      notify(`撤回失败：${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setUndoBusyId(null);
    }
  };

  const handlePrefillThirdParty = () => {
    if (!inputText.trim()) setInputText("帮我把这个配给 Claude 用：");
    inputRef.current?.focus();
  };

  const greeting =
    initialTab === "import-doc"
      ? "嗨！直接把第三方的接口地址（https://...）和密钥（sk-...）一起发给我，顺带说一句「给 Claude 用」或「给 Codex 用」，我就能自动测通并帮你一步配好！"
      : "嗨！不管是软件打不开、连不上，还是想配第三方密钥、切回官方原版，直接用大白话告诉我就行，我来帮你自动搞定。";

  return (
    <div
      data-testid="doctor-harness-drawer"
      className="fixed inset-0 z-50 flex justify-end bg-[var(--backdrop)]"
      role="dialog"
      aria-modal="true"
      aria-label="Tako 智能助手"
    >
      <div className="w-full max-w-[520px] h-full bg-[var(--bg-card)] border-l border-[var(--border)] shadow-[var(--shadow-modal)] flex flex-col overflow-hidden">
        <div className="flex items-center justify-between gap-2 px-4 py-3 border-b border-[var(--border)] shrink-0">
          <div className="flex items-center gap-2.5 min-w-0">
            <span className="relative shrink-0 inline-flex">
              <TakoBrandMark className="h-8 w-8 rounded-[9px]" />
              <span className="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-full bg-[var(--success)] ring-2 ring-[var(--bg-card)]" />
            </span>
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <h2 className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
                  Tako 智能助手
                </h2>
                <span className="text-[10px] font-semibold px-1.5 py-0.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)]">
                  直接对话
                </span>
              </div>
              <p className="text-[11px] text-[var(--text-muted)] truncate">
                遇到问题直接说 · 自动查修可撤回 · 一句话配好第三方密钥
              </p>
            </div>
          </div>

          <div className="flex items-center gap-1.5 shrink-0">
            {snapshots.length > 0 && (
              <button
                type="button"
                data-testid="doctor-toggle-backups"
                onClick={() => setShowBackups((v) => !v)}
                className="h-7 px-2 rounded-[7px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:border-[var(--accent-border)] text-[11px] font-medium text-[var(--text-secondary)] inline-flex items-center gap-1 cursor-pointer"
              >
                <History className="h-3.5 w-3.5 text-[var(--accent)]" />
                <span>备份 ({snapshots.length})</span>
              </button>
            )}
            <button
              type="button"
              aria-label="关闭智能助手"
              onClick={onClose}
              className="h-7 w-7 rounded-[7px] inline-flex items-center justify-center text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        {showBackups && snapshots.length > 0 && (
          <div className="px-4 py-2.5 border-b border-[var(--border)] bg-[var(--bg-subtle)] flex flex-col gap-1.5 max-h-[150px] overflow-y-auto shrink-0">
            <div className="text-[11px] font-semibold text-[var(--text-secondary)]">
              最近自动备份（可随时一键还原）
            </div>
            {snapshots.map((snap) => (
              <div
                key={snap.snapshotId}
                className="rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 py-1.5 flex items-center justify-between gap-2"
              >
                <span className="text-[11px] text-[var(--text-primary)] truncate">
                  {fmtSnapshotTime(snap.createdAtMs)} 自动配置备份
                </span>
                <button
                  type="button"
                  disabled={undoBusyId === snap.snapshotId}
                  onClick={() => void handleUndoSnapshot(snap.snapshotId)}
                  className="h-[24px] px-2 rounded-[6px] border border-[var(--border)] bg-[var(--bg-subtle)] hover:text-[var(--accent)] text-[11px] font-medium inline-flex items-center gap-1 cursor-pointer shrink-0"
                >
                  <RotateCcw className="h-3 w-3" />
                  <span>撤回此修改</span>
                </button>
              </div>
            ))}
          </div>
        )}

        <div
          data-testid="doctor-chat-messages"
          className="flex-1 overflow-y-auto subtle-scroll px-4 py-3.5 flex flex-col gap-3"
        >
          <DoctorWelcomeCard
            greeting={greeting}
            sending={sending}
            onSendPrompt={(t) => void sendUserMessage(t)}
            onPrefillThirdParty={handlePrefillThirdParty}
          />

          {messages.map((msg) => (
            <DoctorMessageBubble
              key={msg.id}
              msg={msg}
              sending={sending}
              undoneIds={undoneIds}
              undoBusyId={undoBusyId}
              onUndoSnapshot={(id) => void handleUndoSnapshot(id)}
              onApplyDraft={(draft) => {
                onApplyPlanDraft?.(draft);
                onClose();
              }}
              onSendPrompt={(t) => void sendUserMessage(t)}
            />
          ))}

          {sending && (
            <div className="flex items-center gap-2.5 text-[12px] text-[var(--text-muted)]">
              <TakoBrandMark className="h-6 w-6 rounded-[7px] shrink-0 animate-pulse" />
              <span>正在帮你检查处理中...</span>
            </div>
          )}
          <div ref={scrollEndRef} />
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            void sendUserMessage(inputText);
          }}
          className="p-3 border-t border-[var(--border)] bg-[var(--bg-canvas)]/70 flex flex-col gap-2 shrink-0"
        >
          <div className="flex items-end gap-2">
            <textarea
              ref={inputRef}
              data-testid="doctor-chat-input"
              rows={2}
              value={inputText}
              onChange={(e) => setInputText(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  void sendUserMessage(inputText);
                }
              }}
              placeholder="直接说说遇到什么问题，或粘贴第三方地址与 sk-... 密钥（回车发送）"
              className="flex-1 rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] px-3 py-2 text-[12.5px] text-[var(--text-primary)] outline-none focus:border-[var(--accent)] resize-none leading-snug"
            />
            <button
              type="submit"
              data-testid="doctor-chat-send"
              disabled={sending || !inputText.trim()}
              className="tako-btn-press h-[38px] px-3.5 rounded-[10px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer shrink-0 disabled:opacity-45"
            >
              <Send className="h-3.5 w-3.5" />
              <span>发送</span>
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
