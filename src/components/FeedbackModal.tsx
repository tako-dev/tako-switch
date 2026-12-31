import { useCallback, useEffect, useRef, useState } from "react";
import {
  ExternalLink,
  Loader2,
  MessageSquare,
  Send,
  User,
  UserCheck,
  X,
} from "lucide-react";
import {
  api,
  TAKO_FEEDBACK_URL,
  type AccountStatus,
  type FeedbackCategory,
  type FeedbackReceipt,
  type RuntimeLogPreview,
} from "../lib/api";
import {
  extractClipboardImageFiles,
  MAX_FEEDBACK_SCREENSHOTS,
  MAX_TOTAL_SCREENSHOTS_BYTES,
  processScreenshotFile,
  type FeedbackScreenshotDraft,
} from "../lib/feedback-attachments";
import { FeedbackAttachmentsSection } from "./FeedbackAttachmentsSection";
import { FeedbackDiagnosticCards } from "./FeedbackDiagnosticCards";
import { FeedbackReceiptView } from "./FeedbackReceiptView";

interface FeedbackModalProps {
  open: boolean;
  onClose: () => void;
  account?: AccountStatus | null;
}

const CATEGORIES: { id: FeedbackCategory; label: string }[] = [
  { id: "bug", label: "Bug / 异常" },
  { id: "install", label: "安装 / 下载" },
  { id: "i18n", label: "界面汉化" },
  { id: "mcp", label: "MCP 能力" },
  { id: "feature", label: "功能建议" },
  { id: "other", label: "其他" },
];

export function FeedbackModal({ open, onClose, account }: FeedbackModalProps) {
  const [category, setCategory] = useState<FeedbackCategory>("bug");
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [contact, setContact] = useState("");
  const [screenshots, setScreenshots] = useState<FeedbackScreenshotDraft[]>([]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);

  const [includeDiagnostics, setIncludeDiagnostics] = useState(true);
  const [showDiagPreview, setShowDiagPreview] = useState(false);
  const [diagPreview, setDiagPreview] = useState<string | null>(null);
  const [loadingDiag, setLoadingDiag] = useState(false);

  const [includeRuntimeLogs, setIncludeRuntimeLogs] = useState(true);
  const [showLogPreview, setShowLogPreview] = useState(false);
  const [logPreview, setLogPreview] = useState<RuntimeLogPreview | null>(null);
  const [logPreviewError, setLogPreviewError] = useState<string | null>(null);
  const [loadingLog, setLoadingLog] = useState(false);

  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [receipt, setReceipt] = useState<FeedbackReceipt | null>(null);

  const submittingRef = useRef(false);
  const openRef = useRef(open);
  openRef.current = open;
  const sessionGenRef = useRef(0);
  const screenshotsRef = useRef<FeedbackScreenshotDraft[]>(screenshots);
  screenshotsRef.current = screenshots;
  const diagReqIdRef = useRef(0);
  const logReqIdRef = useRef(0);

  const loggedIn = Boolean(account?.loggedIn);
  const accountLabel =
    account?.userName?.trim() ||
    account?.displayLabel?.trim() ||
    account?.maskedKey?.trim() ||
    null;

  useEffect(() => {
    if (!open) {
      sessionGenRef.current += 1;
      diagReqIdRef.current += 1;
      logReqIdRef.current += 1;
      setLoadingDiag(false);
      setLoadingLog(false);
      setReceipt(null);
      setError(null);
      setAttachmentError(null);
      setDiagPreview(null);
      setShowDiagPreview(false);
      setLogPreview(null);
      setLogPreviewError(null);
      setShowLogPreview(false);
      return;
    }
    setError(null);
    setAttachmentError(null);
  }, [open]);

  const addImageFiles = useCallback(
    async (files: File[], source: "select" | "drop" | "paste") => {
      if (!openRef.current || submittingRef.current || files.length === 0) return;
      const gen = sessionGenRef.current;
      setAttachmentError(null);

      let firstError: string | null = null;

      for (const file of files) {
        if (!openRef.current || submittingRef.current || sessionGenRef.current !== gen) {
          return;
        }
        const preList = screenshotsRef.current;
        if (preList.length >= MAX_FEEDBACK_SCREENSHOTS) {
          firstError ??= `最多只能上传 ${MAX_FEEDBACK_SCREENSHOTS} 张截图，超出部分已忽略`;
          break;
        }
        const preBytes = preList.reduce((acc, item) => acc + item.sizeBytes, 0);
        const res = await processScreenshotFile(file, preBytes, preList.length + 1, source);
        if (!openRef.current || submittingRef.current || sessionGenRef.current !== gen) {
          return;
        }
        if (!res.ok) {
          firstError ??= res.reason;
          continue;
        }
        // Re-check latest ref after async decode so concurrent paste/drop/delete never clobber state.
        const latest = screenshotsRef.current;
        if (latest.length >= MAX_FEEDBACK_SCREENSHOTS) {
          firstError ??= `最多只能上传 ${MAX_FEEDBACK_SCREENSHOTS} 张截图，超出部分已忽略`;
          break;
        }
        const latestBytes = latest.reduce((acc, item) => acc + item.sizeBytes, 0);
        if (latestBytes + res.draft.sizeBytes > MAX_TOTAL_SCREENSHOTS_BYTES) {
          firstError ??= `加入「${res.draft.filename}」后截图总大小超过 14 MB 限制，请压缩或删减截图`;
          continue;
        }
        const next = [...latest, res.draft];
        screenshotsRef.current = next;
        setScreenshots(next);
      }

      if (
        firstError &&
        openRef.current &&
        !submittingRef.current &&
        sessionGenRef.current === gen
      ) {
        setAttachmentError(firstError);
      }
    },
    [],
  );

  // Support Cmd/Ctrl + V clipboard screenshot paste anywhere inside the open form.
  useEffect(() => {
    if (!open || receipt) return;
    const onPaste = (e: ClipboardEvent) => {
      if (submittingRef.current) return;
      const imageFiles = extractClipboardImageFiles(e.clipboardData);
      if (imageFiles.length === 0) return;
      e.preventDefault();
      void addImageFiles(imageFiles, "paste");
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [open, receipt, addImageFiles]);

  // Lazy load sanitized diagnostics preview (monotonic request ID avoids cleanup race).
  useEffect(() => {
    if (!open || !showDiagPreview || diagPreview !== null) return;
    const reqId = ++diagReqIdRef.current;
    setLoadingDiag(true);
    api
      .getSanitizedDiagnosticsPreview()
      .then((data) => {
        if (diagReqIdRef.current === reqId) {
          setDiagPreview(JSON.stringify(data, null, 2));
          setLoadingDiag(false);
        }
      })
      .catch((err) => {
        if (diagReqIdRef.current === reqId) {
          setDiagPreview(`无法读取诊断信息预览: ${String(err)}`);
          setLoadingDiag(false);
        }
      });
  }, [open, showDiagPreview, diagPreview]);

  // Lazy load sanitized runtime log preview (monotonic request ID avoids cleanup race).
  useEffect(() => {
    if (!open || !showLogPreview || logPreview !== null || logPreviewError !== null) return;
    const reqId = ++logReqIdRef.current;
    setLoadingLog(true);
    api
      .getSanitizedRuntimeLogPreview()
      .then((data) => {
        if (logReqIdRef.current === reqId) {
          setLogPreview(data);
          setLoadingLog(false);
        }
      })
      .catch((err) => {
        if (logReqIdRef.current === reqId) {
          setLogPreviewError(`无法读取运行日志预览: ${String(err)}`);
          setLoadingLog(false);
        }
      });
  }, [open, showLogPreview, logPreview, logPreviewError]);

  const resetAndClose = useCallback(() => {
    if (submittingRef.current) return;
    sessionGenRef.current += 1;
    diagReqIdRef.current += 1;
    logReqIdRef.current += 1;
    setLoadingDiag(false);
    setLoadingLog(false);
    setReceipt(null);
    setError(null);
    setAttachmentError(null);
    setDiagPreview(null);
    setShowDiagPreview(false);
    setLogPreview(null);
    setLogPreviewError(null);
    setShowLogPreview(false);
    onClose();
  }, [onClose]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !submittingRef.current) {
        resetAndClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, resetAndClose]);

  if (!open) return null;

  const handleRemoveScreenshot = (id: string) => {
    setScreenshots((prev) => {
      const next = prev.filter((item) => item.id !== id);
      screenshotsRef.current = next;
      return next;
    });
    setAttachmentError(null);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submittingRef.current) return;
    if (!description.trim()) {
      setError("请填写具体问题描述后再提交");
      return;
    }
    submittingRef.current = true;
    setSubmitting(true);
    setError(null);
    try {
      const res = await api.submitUserFeedback({
        category,
        title: title.trim(),
        description: description.trim(),
        contact: contact.trim(),
        includeDiagnostics,
        includeRuntimeLogs,
        screenshots: screenshotsRef.current.map((item) => ({
          filename: item.filename,
          mimeType: item.mimeType,
          contentBase64: item.contentBase64,
        })),
      });
      sessionGenRef.current += 1;
      setReceipt(res);
      setTitle("");
      setDescription("");
      setScreenshots([]);
      screenshotsRef.current = [];
      setAttachmentError(null);
      setLogPreview(null);
      setLogPreviewError(null);
      setShowLogPreview(false);
    } catch (err) {
      setError(typeof err === "string" ? err : err instanceof Error ? err.message : String(err));
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-3 sm:p-4"
      onClick={resetAndClose}
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => e.preventDefault()}
    >
      <div
        data-testid="feedback-modal"
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[560px] max-h-[88vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
      >
        {/* Header */}
        <div className="px-5 py-3.5 border-b border-[var(--border)] flex items-center justify-between gap-3 shrink-0">
          <div className="flex items-center gap-2.5 min-w-0">
            <div className="w-8 h-8 rounded-[9px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] flex items-center justify-center shrink-0">
              <MessageSquare className="h-4 w-4" />
            </div>
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <h3 className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
                  问题反馈与建议
                </h3>
                <span className="shrink-0 px-1.5 py-0.5 rounded-[6px] text-[10px] font-semibold bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)]">
                  站内工单 · 推荐
                </span>
              </div>
              <p className="text-[11px] text-[var(--text-muted)] truncate">
                直达 Tako 客服与研发团队，自动创建可追踪工单
              </p>
            </div>
          </div>
          <button
            type="button"
            aria-label="关闭反馈弹窗"
            disabled={submitting}
            onClick={resetAndClose}
            className="p-1.5 rounded-[8px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer disabled:opacity-40"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        {receipt ? (
          <FeedbackReceiptView
            receipt={receipt}
            loggedIn={loggedIn}
            accountLabel={accountLabel}
            onSubmitAnother={() => {
              setReceipt(null);
              setError(null);
              setAttachmentError(null);
            }}
            onClose={resetAndClose}
          />
        ) : (
          <form onSubmit={handleSubmit} className="flex flex-col min-h-0 flex-1">
            <div className="px-5 py-3.5 overflow-y-auto subtle-scroll flex flex-col gap-3 min-h-0 flex-1">
              {/* Account Association Strip */}
              <div
                data-testid="feedback-account-banner"
                className="rounded-[10px] border px-3 py-2 flex items-center gap-2 text-[11.5px]"
                style={
                  loggedIn
                    ? {
                        backgroundColor: "var(--success-soft)",
                        borderColor: "var(--success-border)",
                        color: "var(--success)",
                      }
                    : {
                        backgroundColor: "var(--bg-canvas)",
                        borderColor: "var(--border)",
                        color: "var(--text-secondary)",
                      }
                }
              >
                {loggedIn ? (
                  <>
                    <UserCheck className="h-3.5 w-3.5 shrink-0" />
                    <span className="min-w-0 leading-snug">
                      已登录 Tako 账号
                      {accountLabel ? (
                        <strong className="mx-1 font-semibold">{accountLabel}</strong>
                      ) : null}
                      ，提交后将自动关联站内工单便于追踪处理进度
                    </span>
                  </>
                ) : (
                  <>
                    <User className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)]" />
                    <span className="min-w-0 leading-snug">
                      当前未登录 Tako 账号，可凭下方联系方式或提交后的工单号跟进处理
                    </span>
                  </>
                )}
              </div>

              {/* Category Pills */}
              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  反馈类型
                </label>
                <div className="flex flex-wrap gap-1.5">
                  {CATEGORIES.map((item) => {
                    const active = category === item.id;
                    return (
                      <button
                        key={item.id}
                        type="button"
                        disabled={submitting}
                        onClick={() => setCategory(item.id)}
                        className={`h-7.5 px-2.5 rounded-[8px] text-[12px] font-medium border transition cursor-pointer disabled:opacity-50 ${
                          active
                            ? "bg-[var(--accent-soft)] border-[var(--accent-border)] text-[var(--accent)]"
                            : "bg-[var(--bg-canvas)] border-[var(--border)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)]"
                        }`}
                      >
                        {item.label}
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* Optional Title */}
              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  简短标题{" "}
                  <span className="text-[11px] font-normal text-[var(--text-muted)]">（选填）</span>
                </label>
                <input
                  data-testid="feedback-title-input"
                  type="text"
                  maxLength={120}
                  disabled={submitting}
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder="例如：Claude 汉化后启动异常 / 某页面漏翻"
                  className="h-8.5 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] disabled:opacity-60"
                />
              </div>

              {/* Required Description */}
              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  问题描述 <span className="text-[var(--danger)]">*</span>
                </label>
                <textarea
                  data-testid="feedback-description-input"
                  rows={3}
                  maxLength={4000}
                  required
                  disabled={submitting}
                  value={description}
                  onChange={(e) => setDescription(e.target.value)}
                  placeholder="请描述你遇到的问题、复现步骤或期望的改进（可直接 Cmd/Ctrl + V 粘贴截图）..."
                  className="px-3 py-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] leading-relaxed text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] resize-y min-h-[80px] disabled:opacity-60"
                />
              </div>

              {/* Screenshot Attachments (Select / Drag-Drop / Clipboard Paste) */}
              <FeedbackAttachmentsSection
                screenshots={screenshots}
                disabled={submitting}
                error={attachmentError}
                onAddFiles={(files, source) => void addImageFiles(files, source)}
                onRemove={handleRemoveScreenshot}
                onClearError={() => setAttachmentError(null)}
              />

              {/* Optional Contact */}
              <div className="flex flex-col gap-1.5">
                <label className="text-[12px] font-medium text-[var(--text-primary)]">
                  {loggedIn ? "补充联系方式" : "联系方式"}{" "}
                  <span className="text-[11px] font-normal text-[var(--text-muted)]">
                    {loggedIn
                      ? "（选填，已自动关联当前账号）"
                      : "（选填，微信 / QQ / 邮箱，方便客服跟进）"}
                  </span>
                </label>
                <input
                  data-testid="feedback-contact-input"
                  type="text"
                  maxLength={100}
                  disabled={submitting}
                  value={contact}
                  onChange={(e) => setContact(e.target.value)}
                  placeholder={
                    loggedIn
                      ? "如需站外通知可补充微信 / QQ / 邮箱"
                      : "留空将作为匿名工单提交，建议保存提交后的工单号"
                  }
                  className="h-8.5 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] disabled:opacity-60"
                />
              </div>

              <FeedbackDiagnosticCards
                disabled={submitting}
                includeDiagnostics={includeDiagnostics}
                onToggleDiagnostics={setIncludeDiagnostics}
                showDiagPreview={showDiagPreview}
                onToggleDiagPreview={() => setShowDiagPreview((prev) => !prev)}
                loadingDiag={loadingDiag}
                diagPreview={diagPreview}
                includeRuntimeLogs={includeRuntimeLogs}
                onToggleRuntimeLogs={setIncludeRuntimeLogs}
                showLogPreview={showLogPreview}
                onToggleLogPreview={() => setShowLogPreview((prev) => !prev)}
                loadingLog={loadingLog}
                logPreview={logPreview}
                logPreviewError={logPreviewError}
                onRefreshLogPreview={() => {
                  setLogPreview(null);
                  setLogPreviewError(null);
                }}
              />

              {error && (
                <div
                  data-testid="feedback-submit-error"
                  role="alert"
                  className="rounded-[9px] border px-3 py-2 text-[12px]"
                  style={{
                    backgroundColor: "var(--danger-soft)",
                    borderColor: "var(--danger-border)",
                    color: "var(--danger)",
                  }}
                >
                  {error}
                </div>
              )}
            </div>

            {/* Footer */}
            <div className="px-5 py-3 border-t border-[var(--border)] flex flex-wrap items-center justify-between gap-2 shrink-0 bg-[var(--bg-card)]">
              <button
                type="button"
                data-testid="feedback-github-link"
                title="在 GitHub 公开仓库提交 Issue（公开可见）；涉及账号或日志问题建议使用右侧站内工单"
                onClick={() => void api.openUrl(TAKO_FEEDBACK_URL)}
                className="inline-flex items-center gap-1 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer shrink-0"
              >
                <ExternalLink className="h-3.5 w-3.5 shrink-0" />
                <span>GitHub Issues（公开外链）</span>
              </button>
              <div className="flex items-center gap-2 ml-auto">
                <button
                  type="button"
                  disabled={submitting}
                  onClick={resetAndClose}
                  className="h-8.5 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer disabled:opacity-45"
                >
                  取消
                </button>
                <button
                  type="submit"
                  data-testid="feedback-submit-btn"
                  disabled={submitting || !description.trim()}
                  className="h-8.5 px-4 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  {submitting ? (
                    <>
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      <span>提交中...</span>
                    </>
                  ) : (
                    <>
                      <Send className="h-3.5 w-3.5" />
                      <span>提交站内工单</span>
                    </>
                  )}
                </button>
              </div>
            </div>
          </form>
        )}
      </div>
    </div>
  );
}
