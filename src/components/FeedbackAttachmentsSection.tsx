import { useEffect, useRef, useState } from "react";
import { AlertCircle, ImagePlus, Upload, X, ZoomIn } from "lucide-react";
import {
  formatBytes,
  MAX_FEEDBACK_SCREENSHOTS,
  type FeedbackScreenshotDraft,
} from "../lib/feedback-attachments";

interface FeedbackAttachmentsSectionProps {
  screenshots: FeedbackScreenshotDraft[];
  disabled: boolean;
  error: string | null;
  onAddFiles: (files: File[], source: "select" | "drop") => void;
  onRemove: (id: string) => void;
  onClearError: () => void;
}

export function FeedbackAttachmentsSection({
  screenshots,
  disabled,
  error,
  onAddFiles,
  onRemove,
  onClearError,
}: FeedbackAttachmentsSectionProps) {
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const dragDepthRef = useRef(0);
  const [dragging, setDragging] = useState(false);
  const [previewItem, setPreviewItem] = useState<FeedbackScreenshotDraft | null>(null);

  // Intercept Escape in capture phase while lightbox is open so first Escape closes
  // only the lightbox instead of dismissing the entire FeedbackModal.
  useEffect(() => {
    if (!previewItem) return;
    const onKeyCapture = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        setPreviewItem(null);
      }
    };
    window.addEventListener("keydown", onKeyCapture, true);
    return () => window.removeEventListener("keydown", onKeyCapture, true);
  }, [previewItem]);

  const isFull = screenshots.length >= MAX_FEEDBACK_SCREENSHOTS;

  const handleOpenPicker = () => {
    if (disabled || isFull) return;
    fileInputRef.current?.click();
  };

  const handleFileChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    const picked = e.target.files ? Array.from(e.target.files) : [];
    // Reset value immediately so picking the exact same file after removal works.
    e.target.value = "";
    if (picked.length > 0) {
      onAddFiles(picked, "select");
    }
  };

  const handleDragEnter = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (disabled || isFull) return;
    dragDepthRef.current += 1;
    setDragging(true);
  };

  const handleDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    if (!disabled && !isFull && e.dataTransfer) {
      e.dataTransfer.dropEffect = "copy";
    }
  };

  const handleDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) {
      setDragging(false);
    }
  };

  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current = 0;
    setDragging(false);
    if (disabled) return;
    const dropped = e.dataTransfer?.files ? Array.from(e.dataTransfer.files) : [];
    if (dropped.length > 0) {
      onAddFiles(dropped, "drop");
    }
  };

  return (
    <div data-testid="feedback-screenshots-section" className="flex flex-col gap-1.5">
      <div className="flex items-center justify-between gap-2">
        <label className="text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5">
          <span>问题截图</span>
          <span className="text-[11px] font-normal text-[var(--text-muted)]">（选填）</span>
        </label>
        <span
          data-testid="feedback-screenshot-count"
          className="text-[11px] font-mono text-[var(--text-muted)]"
        >
          {screenshots.length} / {MAX_FEEDBACK_SCREENSHOTS}
        </span>
      </div>

      <input
        ref={fileInputRef}
        data-testid="feedback-screenshot-input"
        type="file"
        accept="image/png,image/jpeg,image/webp"
        multiple
        disabled={disabled || isFull}
        onChange={handleFileChange}
        className="hidden"
      />

      {/* Dropzone */}
      <div
        data-testid="feedback-dropzone"
        role="button"
        tabIndex={disabled || isFull ? -1 : 0}
        aria-disabled={disabled || isFull}
        onClick={handleOpenPicker}
        onKeyDown={(e) => {
          if ((e.key === "Enter" || e.key === " ") && !disabled && !isFull) {
            e.preventDefault();
            handleOpenPicker();
          }
        }}
        onDragEnter={handleDragEnter}
        onDragOver={handleDragOver}
        onDragLeave={handleDragLeave}
        onDrop={handleDrop}
        className={`rounded-[10px] border border-dashed px-3 py-2.5 transition flex items-center justify-between gap-3 ${
          disabled || isFull
            ? "border-[var(--border)] bg-[var(--bg-subtle)]/60 opacity-70 cursor-not-allowed"
            : dragging
              ? "border-[var(--accent)] bg-[var(--accent-soft)] cursor-copy"
              : "border-[var(--border-strong)] bg-[var(--bg-canvas)] hover:border-[var(--accent)] hover:bg-[var(--bg-subtle)] cursor-pointer"
        }`}
      >
        <div className="flex items-center gap-2.5 min-w-0">
          <div
            className={`w-7.5 h-7.5 rounded-[8px] flex items-center justify-center shrink-0 ${
              dragging
                ? "bg-[var(--accent)] text-white"
                : "bg-[var(--bg-card)] border border-[var(--border)] text-[var(--text-secondary)]"
            }`}
          >
            {dragging ? <Upload className="h-3.5 w-3.5" /> : <ImagePlus className="h-3.5 w-3.5" />}
          </div>
          <div className="min-w-0">
            <div className="text-[12px] font-medium text-[var(--text-primary)] truncate">
              {isFull
                ? "已添加 4 张截图（达到上限）"
                : dragging
                  ? "松开即可添加截图"
                  : "点击选图、拖拽图片到此，或 Cmd/Ctrl + V 粘贴"}
            </div>
            <div className="text-[10.5px] text-[var(--text-muted)] leading-snug mt-0.5">
              支持 PNG / JPEG / WebP · 单张 ≤ 5 MB · 分辨率 ≤ 4096×4096
            </div>
          </div>
        </div>
        {!isFull && (
          <span className="shrink-0 h-7 px-2.5 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] text-[11.5px] font-medium text-[var(--text-secondary)] inline-flex items-center">
            选择图片
          </span>
        )}
      </div>

      {/* Inline attachment validation warning */}
      {error && (
        <div
          data-testid="feedback-attachment-error"
          role="alert"
          className="rounded-[8px] border px-2.5 py-1.5 text-[11.5px] flex items-start justify-between gap-2"
          style={{
            backgroundColor: "var(--warning-soft)",
            borderColor: "var(--warning-border)",
            color: "var(--warning)",
          }}
        >
          <span className="inline-flex items-start gap-1.5 min-w-0 leading-snug">
            <AlertCircle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
            <span className="break-words">{error}</span>
          </span>
          <button
            type="button"
            aria-label="关闭附件提示"
            onClick={onClearError}
            className="shrink-0 p-0.5 rounded hover:bg-black/5 cursor-pointer"
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      )}

      {/* Thumbnail Grid */}
      {screenshots.length > 0 && (
        <div
          data-testid="feedback-screenshot-grid"
          className="grid grid-cols-2 sm:grid-cols-4 gap-2 pt-0.5"
        >
          {screenshots.map((item) => (
            <div
              key={item.id}
              data-testid="feedback-screenshot-item"
              className="group relative rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] overflow-hidden flex flex-col"
            >
              <button
                type="button"
                title={`点击放大预览 ${item.filename}`}
                onClick={() => setPreviewItem(item)}
                className="relative h-[68px] w-full bg-[var(--bg-subtle)] overflow-hidden cursor-zoom-in block"
              >
                <img
                  src={item.dataUrl}
                  alt={item.filename}
                  className="w-full h-full object-cover"
                />
                <span className="absolute inset-0 bg-black/0 group-hover:bg-black/25 transition flex items-center justify-center opacity-0 group-hover:opacity-100">
                  <ZoomIn className="h-4 w-4 text-white drop-shadow" />
                </span>
              </button>
              <button
                type="button"
                data-testid="feedback-screenshot-remove"
                aria-label={`删除截图 ${item.filename}`}
                disabled={disabled}
                onClick={() => {
                  if (previewItem?.id === item.id) setPreviewItem(null);
                  onRemove(item.id);
                }}
                className="absolute top-1 right-1 w-5 h-5 rounded-full bg-black/65 hover:bg-[var(--danger)] text-white flex items-center justify-center cursor-pointer disabled:opacity-40 transition"
              >
                <X className="h-3 w-3" />
              </button>
              <div className="px-1.5 py-1 border-t border-[var(--border)]/70 bg-[var(--bg-card)]">
                <div
                  title={item.filename}
                  className="text-[10.5px] font-medium text-[var(--text-primary)] truncate"
                >
                  {item.filename}
                </div>
                <div className="text-[9.5px] font-mono text-[var(--text-muted)] truncate">
                  {item.width}×{item.height} · {formatBytes(item.sizeBytes)}
                </div>
              </div>
            </div>
          ))}
        </div>
      )}

      {/* Lightweight inline lightbox for full-size screenshot check */}
      {previewItem && (
        <div
          data-testid="feedback-screenshot-lightbox"
          onClick={() => setPreviewItem(null)}
          className="fixed inset-0 z-[60] bg-black/70 flex items-center justify-center p-5"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="max-w-[90vw] max-h-[82vh] flex flex-col rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden"
          >
            <div className="px-3.5 py-2 border-b border-[var(--border)] flex items-center justify-between gap-3">
              <div className="min-w-0 text-[12px] font-medium text-[var(--text-primary)] truncate">
                {previewItem.filename}
                <span className="ml-2 text-[11px] font-mono text-[var(--text-muted)]">
                  {previewItem.width}×{previewItem.height} · {formatBytes(previewItem.sizeBytes)}
                </span>
              </div>
              <button
                type="button"
                aria-label="关闭截图预览"
                onClick={() => setPreviewItem(null)}
                className="p-1 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            <div className="p-3 bg-[var(--bg-canvas)] flex items-center justify-center overflow-auto">
              <img
                src={previewItem.dataUrl}
                alt={previewItem.filename}
                className="max-w-full max-h-[68vh] object-contain rounded-[6px]"
              />
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
