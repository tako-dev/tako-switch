import { useEffect, useRef, useState } from "react";
import {
  Check,
  CheckCircle2,
  Clock,
  Copy,
  ExternalLink,
  Paperclip,
  UserCheck,
} from "lucide-react";
import { api, TAKO_SUPPORT_URL, type FeedbackReceipt } from "../lib/api";
import {
  classifyReceiptDisplayMode,
  isSafeExternalHttpUrl,
} from "../lib/feedback-attachments";

interface FeedbackReceiptViewProps {
  receipt: FeedbackReceipt;
  loggedIn: boolean;
  accountLabel: string | null;
  onSubmitAnother: () => void;
  onClose: () => void;
}

export function FeedbackReceiptView({
  receipt,
  loggedIn,
  accountLabel,
  onSubmitAnother,
  onClose,
}: FeedbackReceiptViewProps) {
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const mode = classifyReceiptDisplayMode(receipt);
  const ticketNo = receipt.ticketNo?.trim() || null;
  const safeTicketUrl =
    receipt.ticketUrl && isSafeExternalHttpUrl(receipt.ticketUrl)
      ? receipt.ticketUrl
      : null;
  const copyTarget = ticketNo ?? `#${receipt.id}`;
  const attachmentsCount = receipt.attachmentsCount ?? 0;

  const handleCopy = () => {
    void navigator.clipboard
      ?.writeText(copyTarget)
      .then(() => {
        setCopied(true);
        if (copyTimerRef.current !== null) {
          window.clearTimeout(copyTimerRef.current);
        }
        copyTimerRef.current = window.setTimeout(() => {
          setCopied(false);
          copyTimerRef.current = null;
        }, 1800);
      })
      .catch(() => {
        // Ignore clipboard permission errors cleanly without unhandled rejections.
      });
  };

  return (
    <div
      data-testid="feedback-receipt-view"
      data-receipt-mode={mode}
      className="px-6 py-7 flex flex-col items-center text-center gap-4 overflow-y-auto subtle-scroll"
    >
      {/* Status icon */}
      <div
        className="w-12 h-12 rounded-full flex items-center justify-center shrink-0"
        style={
          mode === "pending"
            ? { backgroundColor: "var(--warning-soft)", color: "var(--warning)" }
            : { backgroundColor: "var(--success-soft)", color: "var(--success)" }
        }
      >
        {mode === "pending" ? (
          <Clock className="h-6 w-6" />
        ) : (
          <CheckCircle2 className="h-6 w-6" />
        )}
      </div>

      {/* Heading & description */}
      <div className="max-w-[440px]">
        <div className="text-[15.5px] font-semibold text-[var(--text-primary)]">
          {mode === "synced"
            ? "反馈已提交，站内工单已创建！"
            : mode === "pending"
              ? "反馈已收妥，站内工单正在自动生成中"
              : "感谢你的反馈，已收到！"}
        </div>
        <div className="text-[12.5px] text-[var(--text-secondary)] mt-1 leading-relaxed">
          {mode === "synced"
            ? "你可以随时使用下方工单号在 Tako 站内追踪客服回复与处理进度。"
            : mode === "pending"
              ? "我们已安全保存你的问题描述与附件，系统正在后台自动同步创建站内工单，无需重复提交。"
              : "我们已在运维中台记录你的反馈，并会尽快查看处理。"}
        </div>
      </div>

      {/* Ticket / Receipt Detail Card */}
      <div
        data-testid="feedback-receipt-card"
        className="w-full max-w-[440px] rounded-[12px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3.5 text-left flex flex-col gap-2.5"
      >
        <div className="flex items-center justify-between gap-2">
          <div className="min-w-0">
            <div className="text-[11px] text-[var(--text-muted)]">
              {ticketNo ? "站内工单号" : "反馈编号"}
            </div>
            <div
              data-testid="feedback-receipt-ticket-no"
              className="text-[15px] font-mono font-semibold text-[var(--text-primary)] tracking-tight mt-0.5 break-all"
            >
              {copyTarget}
            </div>
          </div>

          <span
            data-testid="feedback-receipt-status-badge"
            className="shrink-0 px-2 py-0.5 rounded-full text-[11px] font-medium border"
            style={
              mode === "synced"
                ? {
                    backgroundColor: "var(--success-soft)",
                    borderColor: "var(--success-border)",
                    color: "var(--success)",
                  }
                : mode === "pending"
                  ? {
                      backgroundColor: "var(--warning-soft)",
                      borderColor: "var(--warning-border)",
                      color: "var(--warning)",
                    }
                  : {
                      backgroundColor: "var(--bg-subtle)",
                      borderColor: "var(--border)",
                      color: "var(--text-secondary)",
                    }
            }
          >
            {mode === "synced"
              ? "已同步工单"
              : mode === "pending"
                ? "工单生成中"
                : "已收妥"}
          </span>
        </div>

        {(ticketNo || attachmentsCount > 0 || loggedIn) && (
          <div className="pt-2 border-t border-[var(--border)]/70 flex flex-wrap items-center gap-x-3 gap-y-1 text-[11.5px] text-[var(--text-secondary)]">
            {ticketNo && (
              <span className="font-mono text-[var(--text-muted)]">反馈 #{receipt.id}</span>
            )}
            {attachmentsCount > 0 && (
              <span
                data-testid="feedback-receipt-attachments-count"
                className="inline-flex items-center gap-1"
              >
                <Paperclip className="h-3 w-3 text-[var(--text-muted)]" />
                <span>已附带 {attachmentsCount} 个附件</span>
              </span>
            )}
            {loggedIn && (
              <span className="inline-flex items-center gap-1 text-[var(--success)]">
                <UserCheck className="h-3 w-3" />
                <span>已关联账号{accountLabel ? `（${accountLabel}）` : ""}</span>
              </span>
            )}
          </div>
        )}
      </div>

      {/* Actions */}
      <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
        <button
          type="button"
          data-testid="feedback-copy-ticket-btn"
          onClick={handleCopy}
          className="h-8.5 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer"
        >
          {copied ? (
            <>
              <Check className="h-3.5 w-3.5 text-[var(--success)]" />
              <span>{ticketNo ? "已复制工单号" : "已复制编号"}</span>
            </>
          ) : (
            <>
              <Copy className="h-3.5 w-3.5" />
              <span>{ticketNo ? "复制工单号" : `复制 #${receipt.id}`}</span>
            </>
          )}
        </button>

        {safeTicketUrl ? (
          <button
            type="button"
            data-testid="feedback-open-ticket-btn"
            onClick={() => void api.openUrl(safeTicketUrl)}
            className="h-8.5 px-3.5 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            <span>查看工单进度</span>
          </button>
        ) : mode === "pending" && loggedIn ? (
          <button
            type="button"
            data-testid="feedback-open-support-center-btn"
            onClick={() => void api.openUrl(TAKO_SUPPORT_URL)}
            className="h-8.5 px-3.5 rounded-[9px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:opacity-90 text-[var(--accent)] text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer"
          >
            <ExternalLink className="h-3.5 w-3.5" />
            <span>前往站内工单中心</span>
          </button>
        ) : null}

        <button
          type="button"
          data-testid="feedback-submit-another-btn"
          onClick={onSubmitAnother}
          className="h-8.5 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer"
        >
          继续提交
        </button>

        <button
          type="button"
          data-testid="feedback-receipt-done-btn"
          onClick={onClose}
          className={`h-8.5 px-4 rounded-[9px] text-[12px] font-semibold cursor-pointer ${
            safeTicketUrl
              ? "border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
              : "bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white"
          }`}
        >
          完成
        </button>
      </div>
    </div>
  );
}
