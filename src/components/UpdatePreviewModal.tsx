import { useEffect } from "react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  Download,
  ExternalLink,
  FileText,
  Info,
  ShieldCheck,
  X,
} from "lucide-react";
import { api, type AppId, type AppUpdateStatus } from "../lib/api";
import { parseReleaseNotesLines } from "../lib/changelog";
import { AppBrandIcon, TakoBrandMark } from "./BrandIcons";
import { APP_DISPLAY_NAMES, formatVersion } from "./UiPrimitives";

export type UpdatePreviewTarget =
  | {
      kind: "app";
      appId: AppId;
      currentVersion: string | null;
      running: boolean;
      preferChineseUi: boolean;
      update: AppUpdateStatus;
    }
  | {
      kind: "self";
      currentVersion: string;
      targetVersion: string;
      source: string;
      notes: string | null;
    }
  | {
      kind: "batch";
      apps: Array<{
        appId: AppId;
        currentVersion: string | null;
        running: boolean;
        update: AppUpdateStatus;
      }>;
      preferChineseUi: boolean;
    };

interface UpdatePreviewModalProps {
  target: UpdatePreviewTarget | null;
  confirming?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  onOpenFullChangelog?: () => void;
}

function formatPackageSize(bytes?: number | null): string | null {
  if (!bytes || bytes <= 0) return null;
  if (bytes >= 1024 * 1024 * 1024) {
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function formatShortDate(raw?: string | null): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const isoMatch = trimmed.match(/^(\d{4}-\d{2}-\d{2})/);
  if (isoMatch) return isoMatch[1];
  const parsed = new Date(trimmed);
  if (!Number.isNaN(parsed.getTime())) {
    const y = parsed.getFullYear();
    const m = String(parsed.getMonth() + 1).padStart(2, "0");
    const d = String(parsed.getDate()).padStart(2, "0");
    return `${y}-${m}-${d}`;
  }
  return trimmed;
}

function BatchUpdatePreview({
  target,
  confirming,
  onConfirm,
  onCancel,
}: {
  target: Extract<UpdatePreviewTarget, { kind: "batch" }>;
  confirming: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !confirming) {
        e.preventDefault();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [confirming, onCancel]);

  const runningNames = target.apps
    .filter((item) => item.running)
    .map((item) => APP_DISPLAY_NAMES[item.appId] ?? item.appId);
  const chineseNames = target.preferChineseUi
    ? target.apps
        .filter((item) => item.appId === "antigravity" || item.appId === "claude")
        .map((item) => APP_DISPLAY_NAMES[item.appId] ?? item.appId)
    : [];
  const totalBytes = target.apps.reduce(
    (sum, item) => sum + (item.update.artifact?.size ?? 0),
    0,
  );
  const sizeText = formatPackageSize(totalBytes);
  const title = `更新 ${target.apps.length} 个客户端`;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={title}
      data-testid="update-preview-modal"
      data-preview-kind="batch"
      className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop backdrop-blur-[3px] flex items-center justify-center p-4"
      onClick={() => {
        if (!confirming) onCancel();
      }}
    >
      <div
        className="tako-modal-enter w-full max-w-[464px] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden flex flex-col"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="px-5 py-4 border-b border-[var(--border)] flex items-start justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0">
            <span className="h-9 w-9 rounded-[9px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <ArrowUpCircle className="h-4.5 w-4.5" />
            </span>
            <div className="min-w-0">
              <h2 className="text-[14.5px] font-semibold text-[var(--text-primary)] truncate">
                {title}
              </h2>
              <div className="mt-1 flex flex-wrap items-center gap-1.5 text-[11px] tabular-nums">
                <span className="inline-flex items-center px-1.5 py-0.5 rounded-[5px] bg-[var(--accent-soft)] text-[var(--accent)] font-medium">
                  逐个下载并安装
                </span>
                {sizeText && (
                  <span className="px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                    约 {sizeText}
                  </span>
                )}
              </div>
            </div>
          </div>
          <button
            type="button"
            disabled={confirming}
            onClick={onCancel}
            aria-label="关闭"
            className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50 shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="px-5 py-4 flex flex-col gap-3 max-h-[56vh] overflow-y-auto subtle-scroll">
          <ul
            data-testid="update-preview-batch-list"
            className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 divide-y divide-[var(--border)]"
          >
            {target.apps.map((item) => {
              const name = APP_DISPLAY_NAMES[item.appId] ?? item.appId;
              const from = item.currentVersion
                ? formatVersion(item.currentVersion)
                : "当前版本";
              const to = item.update.remoteVersion
                ? formatVersion(item.update.remoteVersion)
                : "最新版";
              return (
                <li
                  key={item.appId}
                  data-testid={`update-preview-batch-${item.appId}`}
                  className="px-3 py-2.5 flex items-center gap-2.5 min-w-0"
                >
                  <AppBrandIcon appId={item.appId} className="h-7 w-7 rounded-[7px] shrink-0" />
                  <div className="min-w-0 flex-1">
                    <div className="text-[12.5px] font-medium text-[var(--text-primary)] truncate">
                      {name}
                    </div>
                    <div className="mt-0.5 text-[11px] tabular-nums text-[var(--text-secondary)] inline-flex items-center gap-1">
                      <span>{from}</span>
                      <ArrowRight className="h-3 w-3 shrink-0" />
                      <span className="font-semibold text-[var(--accent)]">{to}</span>
                    </div>
                  </div>
                </li>
              );
            })}
          </ul>

          {(runningNames.length > 0 || chineseNames.length > 0) && (
            <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] px-3 py-2 text-[11.5px] leading-[1.55] text-[var(--text-secondary)] flex flex-col gap-1">
              {runningNames.length > 0 && (
                <div className="flex items-start gap-2">
                  <Info className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0 mt-0.5" />
                  <span>
                    {runningNames.join("、")} 正在运行，开始安装时会自动关闭，更新完成后可重新打开。
                  </span>
                </div>
              )}
              {chineseNames.length > 0 && (
                <div className="flex items-start gap-2">
                  <Info className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0 mt-0.5" />
                  <span>
                    你已开启中文界面，{chineseNames.join("、")} 升级完成后会自动重新应用简体中文汉化。
                  </span>
                </div>
              )}
            </div>
          )}
        </div>

        <div className="px-5 py-3 border-t border-[var(--border)] bg-[var(--bg-canvas)]/55 flex items-center justify-end gap-2">
          <button
            type="button"
            data-testid="update-preview-cancel"
            disabled={confirming}
            onClick={onCancel}
            className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition cursor-pointer disabled:opacity-50"
          >
            暂不更新
          </button>
          <button
            type="button"
            data-testid="update-preview-confirm"
            disabled={confirming}
            onClick={onConfirm}
            className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 shadow-[0_1px_2px_rgba(81,71,229,0.22)]"
          >
            <Download className="h-3.5 w-3.5 shrink-0" />
            <span>{confirming ? "准备中..." : "开始全部更新"}</span>
          </button>
        </div>
      </div>
    </div>
  );
}

export function UpdatePreviewModal({
  target,
  confirming = false,
  onConfirm,
  onCancel,
  onOpenFullChangelog,
}: UpdatePreviewModalProps) {
  useEffect(() => {
    if (!target) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !confirming) {
        e.preventDefault();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [confirming, onCancel, target]);

  if (!target) return null;

  if (target.kind === "batch") {
    return (
      <BatchUpdatePreview
        target={target}
        confirming={confirming}
        onConfirm={onConfirm}
        onCancel={onCancel}
      />
    );
  }

  const isSelf = target.kind === "self";
  const title = isSelf
    ? "更新 Tako Switch"
    : `更新 ${APP_DISPLAY_NAMES[target.appId] ?? target.appId}`;

  const currentVersionText = isSelf
    ? formatVersion(target.currentVersion)
    : target.currentVersion
      ? formatVersion(target.currentVersion)
      : "当前版本";
  const targetVersionText = isSelf
    ? formatVersion(target.targetVersion)
    : target.update.remoteVersion
      ? formatVersion(target.update.remoteVersion)
      : "最新版";

  const sizeText = isSelf
    ? null
    : formatPackageSize(target.update.artifact?.size);
  const dateText = isSelf
    ? null
    : formatShortDate(target.update.publishedAt);
  const sourceLabel = isSelf
    ? target.source === "gateway" || target.source === "oss"
      ? "国内高速镜像"
      : "GitHub Releases"
    : null;

  const highlights: string[] = isSelf
    ? parseReleaseNotesLines(target.notes)
    : (target.update.highlights ?? []).filter((s) => s.trim().length > 0);
  const noteLines: string[] = isSelf
    ? []
    : parseReleaseNotesLines(target.update.releaseNotes);

  // Avoid repeating identical single-line summary if it already matches first highlight
  const summaryParagraph =
    !isSelf &&
    target.update.releaseNotes &&
    noteLines.length === 1 &&
    !highlights.includes(noteLines[0])
      ? noteLines[0]
      : null;

  const bulletItems =
    highlights.length > 0
      ? highlights
      : !summaryParagraph && noteLines.length > 0
        ? noteLines
        : [];

  const changelogUrl = !isSelf ? target.update.changelogUrl ?? null : null;
  const compatibilityNote = !isSelf
    ? target.update.compatibilityNote ?? null
    : null;
  const isCautionCompat = Boolean(
    compatibilityNote &&
      /(暂缓|闪退|崩溃|风险|注意|异常|不兼容)/.test(compatibilityNote),
  );

  const preflightNotices: string[] = [];
  if (isSelf) {
    preflightNotices.push(
      "下载并校验签名后将自动安装并重启 Tako Switch，当前登录态与客户端配置保持不变。",
    );
  } else {
    if (target.running) {
      preflightNotices.push(
        "检测到该客户端正在运行，开始安装时会自动关闭并在更新完成后可重新打开。",
      );
    }
    if (
      target.preferChineseUi &&
      (target.appId === "antigravity" || target.appId === "claude")
    ) {
      preflightNotices.push("你已开启中文界面，升级完成后会自动重新应用简体中文汉化。");
    }
  }

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label={title}
      data-testid="update-preview-modal"
      className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop backdrop-blur-[3px] flex items-center justify-center p-4"
      onClick={() => {
        if (!confirming) onCancel();
      }}
    >
      <div
        className="tako-modal-enter w-full max-w-[464px] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden flex flex-col"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="px-5 py-4 border-b border-[var(--border)] flex items-start justify-between gap-3">
          <div className="flex items-center gap-3 min-w-0">
            {isSelf ? (
              <span className="h-9 w-9 rounded-[9px] overflow-hidden shrink-0 inline-flex items-center justify-center">
                <TakoBrandMark className="h-full w-full" />
              </span>
            ) : (
              <AppBrandIcon
                appId={target.appId}
                className="h-9 w-9 rounded-[9px]"
              />
            )}
            <div className="min-w-0">
              <h2 className="text-[14.5px] font-semibold text-[var(--text-primary)] truncate">
                {title}
              </h2>
              <div className="mt-1 flex flex-wrap items-center gap-1.5 text-[11px] tabular-nums">
                <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-[5px] bg-[var(--accent-soft)] text-[var(--accent)] font-medium">
                  <span>{currentVersionText}</span>
                  <ArrowRight className="h-3 w-3 shrink-0" />
                  <span className="font-semibold">{targetVersionText}</span>
                </span>
                {sizeText && (
                  <span className="px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                    {sizeText}
                  </span>
                )}
                {dateText && (
                  <span className="text-[var(--text-muted)]">{dateText}</span>
                )}
                {sourceLabel && (
                  <span className="px-1.5 py-0.5 rounded-[5px] bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                    {sourceLabel}
                  </span>
                )}
              </div>
            </div>
          </div>

          <button
            type="button"
            disabled={confirming}
            onClick={onCancel}
            aria-label="关闭"
            className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50 shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Body */}
        <div className="px-5 py-4 flex flex-col gap-3 max-h-[56vh] overflow-y-auto subtle-scroll">
          {/* Release Notes Box */}
          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/55 p-3.5 flex flex-col gap-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11.5px] font-semibold text-[var(--text-primary)]">
                本次更新内容
              </span>
              {changelogUrl && (
                <button
                  type="button"
                  onClick={() => void api.openUrl(changelogUrl)}
                  className="text-[11px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer shrink-0"
                >
                  <span>官方完整日志</span>
                  <ExternalLink className="h-3 w-3" />
                </button>
              )}
            </div>

            {summaryParagraph && (
              <p className="text-[12px] leading-[1.6] text-[var(--text-primary)]">
                {summaryParagraph}
              </p>
            )}

            {bulletItems.length > 0 ? (
              <ul className="space-y-1.5 text-[12px] leading-[1.58] text-[var(--text-primary)]">
                {bulletItems.map((line, idx) => (
                  <li key={idx} className="flex items-start gap-2">
                    <span className="text-[var(--accent)] select-none shrink-0 mt-[1px]">
                      •
                    </span>
                    <span>{line}</span>
                  </li>
                ))}
              </ul>
            ) : !summaryParagraph ? (
              <p className="text-[12px] leading-[1.58] text-[var(--text-secondary)]">
                上游未提供本版本的详细更新说明；你可以结合版本号与安装包大小决定是否立即升级。
              </p>
            ) : null}
          </div>

          {/* Compatibility / Risk Note */}
          {compatibilityNote && (
            <div
              className="rounded-[9px] border px-3 py-2 text-[11.5px] leading-[1.55] flex items-start gap-2"
              style={
                isCautionCompat
                  ? {
                      backgroundColor: "var(--warning-soft)",
                      borderColor: "var(--warning-border)",
                      color: "var(--warning)",
                    }
                  : {
                      backgroundColor: "var(--success-soft)",
                      borderColor: "var(--success-border)",
                      color: "var(--success)",
                    }
              }
            >
              {isCautionCompat ? (
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 mt-0.5" />
              ) : (
                <ShieldCheck className="h-3.5 w-3.5 shrink-0 mt-0.5" />
              )}
              <span>{compatibilityNote}</span>
            </div>
          )}

          {/* Preflight Notices */}
          {preflightNotices.length > 0 && (
            <div className="rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] px-3 py-2 text-[11.5px] leading-[1.55] text-[var(--text-secondary)] flex flex-col gap-1">
              {preflightNotices.map((notice, idx) => (
                <div key={idx} className="flex items-start gap-2">
                  <Info className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0 mt-0.5" />
                  <span>{notice}</span>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="px-5 py-3 border-t border-[var(--border)] bg-[var(--bg-canvas)]/55 flex items-center justify-between gap-2">
          <div>
            {isSelf && onOpenFullChangelog && (
              <button
                type="button"
                disabled={confirming}
                onClick={() => {
                  onCancel();
                  onOpenFullChangelog();
                }}
                className="text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 cursor-pointer disabled:opacity-50"
              >
                <FileText className="h-3.5 w-3.5" />
                <span>历史版本日志</span>
              </button>
            )}
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              data-testid="update-preview-cancel"
              disabled={confirming}
              onClick={onCancel}
              className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition cursor-pointer disabled:opacity-50"
            >
              暂不更新
            </button>
            <button
              type="button"
              data-testid="update-preview-confirm"
              disabled={confirming}
              onClick={onConfirm}
              className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50 shadow-[0_1px_2px_rgba(81,71,229,0.22)]"
            >
              {isSelf ? (
                <ArrowUpCircle className="h-3.5 w-3.5 shrink-0" />
              ) : (
                <Download className="h-3.5 w-3.5 shrink-0" />
              )}
              <span>{confirming ? "准备中..." : "开始下载并更新"}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
