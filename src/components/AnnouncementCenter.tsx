import { useEffect, useMemo } from "react";
import { isTauri } from "@tauri-apps/api/core";
import {
  Bell,
  CalendarDays,
  ChevronRight,
  Info,
  Megaphone,
  RefreshCw,
  X,
} from "lucide-react";
import { api, type TakoAnnouncement, type TakoAnnouncementAction } from "../lib/api";

export const DEFAULT_ANNOUNCEMENT_POPUP_TTL_MS = 72 * 60 * 60 * 1000;
const PUBLISH_FUTURE_SKEW_MS = 60 * 1000;

export function announcementReadKey(
  item: Pick<TakoAnnouncement, "id" | "popupVersion">,
): string {
  const base = item.id.trim().toLowerCase();
  if (!base) return "";
  return item.popupVersion > 1 ? `${base}@v${item.popupVersion}` : base;
}

export function isAnnouncementRead(
  item: Pick<TakoAnnouncement, "id" | "popupVersion">,
  readIdsLower: Set<string>,
): boolean {
  const key = announcementReadKey(item);
  return key !== "" && readIdsLower.has(key);
}

function parseTimestampMs(raw?: string): number | null {
  if (!raw || !raw.trim()) return null;
  const ts = Date.parse(raw.trim());
  return Number.isNaN(ts) ? null : ts;
}

export function isAnnouncementPublished(
  item: Pick<TakoAnnouncement, "publishDate">,
  nowMs = Date.now(),
): boolean {
  const publishMs = parseTimestampMs(item.publishDate);
  if (publishMs === null) return true;
  return publishMs <= nowMs + PUBLISH_FUTURE_SKEW_MS;
}

/**
 * Mirrors Barrierml/tako's ResolveEffectivePopupAnnouncement window:
 * requires popup=true, non-empty content, unread at current popupVersion,
 * a valid non-future publishDate, and now <= effective expiry (popupExpiresAt
 * or effectiveAnchor + 72h, where republishedAt overrides publishDate when
 * popupVersion > 1).
 */
export function isAnnouncementPopupEligible(
  item: TakoAnnouncement,
  readIdsLower: Set<string>,
  nowMs = Date.now(),
): boolean {
  if (!item.popup || !item.content.trim()) return false;
  if (isAnnouncementRead(item, readIdsLower)) return false;
  const publishMs = parseTimestampMs(item.publishDate);
  if (publishMs === null || publishMs > nowMs + PUBLISH_FUTURE_SKEW_MS) {
    return false;
  }
  const republishedMs = parseTimestampMs(item.republishedAt);
  const anchorMs =
    item.popupVersion > 1 && republishedMs !== null && republishedMs > publishMs
      ? republishedMs
      : publishMs;
  const customExpiresMs = parseTimestampMs(item.popupExpiresAt);
  const expiresMs =
    customExpiresMs ?? anchorMs + DEFAULT_ANNOUNCEMENT_POPUP_TTL_MS;
  return nowMs <= expiresMs;
}

function openExternal(url: string) {
  if (!/^https?:\/\//i.test(url)) return;
  try {
    if (isTauri()) {
      void api.openUrl(url);
      return;
    }
  } catch {
    // Fall through to window.open in browser preview.
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

function renderInline(text: string, keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const regex =
    /(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\([^)\s]+\)|\*[^*]+\*)/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let index = 0;
  while ((match = regex.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }
    const token = match[0];
    const key = `${keyPrefix}-i${index++}`;
    if (token.startsWith("**")) {
      nodes.push(<strong key={key}>{token.slice(2, -2)}</strong>);
    } else if (token.startsWith("`")) {
      nodes.push(
        <code
          key={key}
          className="px-1 py-0.5 rounded-[4px] bg-[var(--bg-subtle)] border border-[var(--border)] text-[0.92em] font-mono"
        >
          {token.slice(1, -1)}
        </code>,
      );
    } else if (token.startsWith("[")) {
      const link = /^\[([^\]]+)\]\(([^)\s]+)\)$/.exec(token);
      if (link) {
        nodes.push(
          <button
            key={key}
            type="button"
            onClick={() => openExternal(link[2])}
            className="text-[var(--accent)] underline decoration-[var(--accent-border)] underline-offset-2 hover:opacity-80 cursor-pointer"
          >
            {link[1]}
          </button>,
        );
      } else {
        nodes.push(token);
      }
    } else {
      nodes.push(<em key={key}>{token.slice(1, -1)}</em>);
    }
    lastIndex = regex.lastIndex;
  }
  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }
  return nodes;
}

export function AnnouncementMarkdown({
  content,
  className = "",
}: {
  content: string;
  className?: string;
}) {
  const blocks = useMemo(() => {
    const lines = content.replace(/\r\n/g, "\n").split("\n");
    const out: React.ReactNode[] = [];
    let listItems: string[] = [];
    let orderedItems: string[] = [];
    let codeLines: string[] | null = null;
    let blockIndex = 0;

    const flushLists = () => {
      if (listItems.length > 0) {
        out.push(
          <ul
            key={`ul-${blockIndex++}`}
            className="list-disc pl-5 space-y-1 my-1.5"
          >
            {listItems.map((item, i) => (
              <li key={i}>{renderInline(item, `li-${blockIndex}-${i}`)}</li>
            ))}
          </ul>,
        );
        listItems = [];
      }
      if (orderedItems.length > 0) {
        out.push(
          <ol
            key={`ol-${blockIndex++}`}
            className="list-decimal pl-5 space-y-1 my-1.5"
          >
            {orderedItems.map((item, i) => (
              <li key={i}>{renderInline(item, `oli-${blockIndex}-${i}`)}</li>
            ))}
          </ol>,
        );
        orderedItems = [];
      }
    };

    for (const rawLine of lines) {
      const line = rawLine.replace(/\s+$/, "");
      if (line.trim().startsWith("```")) {
        if (codeLines !== null) {
          out.push(
            <pre
              key={`pre-${blockIndex++}`}
              className="my-2 rounded-[8px] bg-[var(--bg-subtle)] border border-[var(--border)] px-3 py-2 overflow-x-auto text-[12px] font-mono"
            >
              {codeLines.join("\n")}
            </pre>,
          );
          codeLines = null;
        } else {
          flushLists();
          codeLines = [];
        }
        continue;
      }
      if (codeLines !== null) {
        codeLines.push(rawLine);
        continue;
      }
      if (!line.trim()) {
        flushLists();
        continue;
      }
      const heading = /^(#{1,4})\s+(.*)$/.exec(line.trim());
      if (heading) {
        flushLists();
        const level = heading[1].length;
        const size =
          level <= 1
            ? "text-[15px]"
            : level === 2
              ? "text-[13.5px]"
              : "text-[12.5px]";
        out.push(
          <div
            key={`h-${blockIndex++}`}
            className={`${size} font-semibold text-[var(--text-primary)] mt-2.5 mb-1 first:mt-0`}
          >
            {renderInline(heading[2], `h-${blockIndex}`)}
          </div>,
        );
        continue;
      }
      const bullet = /^\s*[-*]\s+(.*)$/.exec(line);
      if (bullet) {
        if (orderedItems.length > 0) flushLists();
        listItems.push(bullet[1]);
        continue;
      }
      const ordered = /^\s*\d+\.\s+(.*)$/.exec(line);
      if (ordered) {
        if (listItems.length > 0) flushLists();
        orderedItems.push(ordered[1]);
        continue;
      }
      const quote = /^\s*>\s?(.*)$/.exec(line);
      if (quote) {
        flushLists();
        out.push(
          <blockquote
            key={`q-${blockIndex++}`}
            className="my-1.5 border-l-2 border-[var(--accent-border)] pl-3 text-[var(--text-secondary)]"
          >
            {renderInline(quote[1], `q-${blockIndex}`)}
          </blockquote>,
        );
        continue;
      }
      flushLists();
      out.push(
        <p key={`p-${blockIndex++}`} className="my-1 leading-relaxed">
          {renderInline(line, `p-${blockIndex}`)}
        </p>,
      );
    }
    flushLists();
    if (codeLines !== null) {
      out.push(
        <pre
          key={`pre-${blockIndex++}`}
          className="my-2 rounded-[8px] bg-[var(--bg-subtle)] border border-[var(--border)] px-3 py-2 overflow-x-auto text-[12px] font-mono"
        >
          {codeLines.join("\n")}
        </pre>,
      );
    }
    return out;
  }, [content]);

  return (
    <div
      className={`text-[12.5px] text-[var(--text-secondary)] break-words ${className}`}
    >
      {blocks}
    </div>
  );
}

export function announcementTitle(content: string): string {
  const first =
    content
      .split("\n")
      .map((line) => line.trim())
      .find(Boolean) ?? "站内公告";
  return first
    .replace(/^#{1,6}\s*/, "")
    .replace(/\*\*/g, "")
    .replace(/`/g, "")
    .slice(0, 90);
}

export function formatAnnouncementDate(raw: string): string {
  if (!raw) return "";
  const date = new Date(raw);
  if (Number.isNaN(date.getTime())) return raw;
  try {
    return new Intl.DateTimeFormat("zh-CN", {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    }).format(date);
  } catch {
    return raw;
  }
}

const TYPE_META: Record<
  string,
  { label: string; color: string; background: string; border: string }
> = {
  default: {
    label: "公告",
    color: "var(--text-secondary)",
    background: "var(--bg-subtle)",
    border: "var(--border)",
  },
  ongoing: {
    label: "进行中",
    color: "var(--accent)",
    background: "var(--accent-soft)",
    border: "var(--accent-border)",
  },
  success: {
    label: "已完成",
    color: "var(--success)",
    background: "var(--success-soft)",
    border: "var(--success-border)",
  },
  warning: {
    label: "注意",
    color: "var(--warning)",
    background: "var(--warning-soft)",
    border: "var(--warning-border)",
  },
  error: {
    label: "重要",
    color: "var(--danger)",
    background: "var(--danger-soft)",
    border: "var(--danger)",
  },
};

export function announcementTypeMeta(type?: string) {
  return TYPE_META[(type ?? "default").toLowerCase()] ?? TYPE_META.default;
}

export function AnnouncementTypeBadge({ type }: { type?: string }) {
  const meta = announcementTypeMeta(type);
  return (
    <span
      className="inline-flex items-center px-1.5 py-0.5 rounded-[5px] text-[10.5px] font-semibold border"
      style={{
        color: meta.color,
        background: meta.background,
        borderColor: meta.border,
      }}
    >
      {meta.label}
    </span>
  );
}

export function AnnouncementBell({
  unreadCount,
  onClick,
}: {
  unreadCount: number;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      data-testid="topbar-announcements"
      onClick={onClick}
      title={
        unreadCount > 0 ? `${unreadCount} 条未读站内公告` : "站内公告"
      }
      aria-label={unreadCount > 0 ? `${unreadCount} 条未读站内公告` : "站内公告"}
      className="tako-btn-press relative h-8 w-8 shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center transition cursor-pointer"
    >
      <Bell className="h-3.5 w-3.5" />
      {unreadCount > 0 && (
        <span
          data-testid="topbar-announcements-dot"
          className="absolute -top-1 -right-1 min-w-[14px] h-[14px] px-0.5 rounded-full bg-[var(--danger)] text-white text-[9px] font-bold leading-[14px] text-center ring-2 ring-[var(--bg-canvas)]"
        >
          {unreadCount > 9 ? "9+" : unreadCount}
        </span>
      )}
    </button>
  );
}

export function AnnouncementBanner({
  announcement,
  onOpen,
  onDismiss,
}: {
  announcement: TakoAnnouncement;
  onOpen: () => void;
  onDismiss: () => void;
}) {
  const meta = announcementTypeMeta(announcement.type);
  return (
    <div
      data-testid="announcement-banner"
      className="rounded-[11px] border px-3 py-2 flex items-center gap-2.5 shadow-[var(--shadow-card)]"
      style={{ borderColor: meta.border, background: meta.background }}
    >
      <Megaphone
        className="h-4 w-4 shrink-0"
        style={{ color: meta.color }}
      />
      <button
        type="button"
        onClick={onOpen}
        className="flex-1 min-w-0 text-left cursor-pointer group"
        title="查看公告全文"
      >
        <div className="flex items-center gap-1.5 min-w-0">
          <AnnouncementTypeBadge type={announcement.type} />
          <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate group-hover:text-[var(--accent)] transition">
            {announcementTitle(announcement.content)}
          </span>
        </div>
        {announcement.publishDate && (
          <div className="mt-0.5 text-[10.5px] text-[var(--text-muted)] tabular-nums flex items-center gap-1">
            <CalendarDays className="h-3 w-3" />
            {formatAnnouncementDate(announcement.publishDate)}
          </div>
        )}
      </button>
      <ChevronRight className="h-4 w-4 text-[var(--text-muted)] shrink-0" />
      <button
        type="button"
        data-testid="announcement-banner-dismiss"
        onClick={onDismiss}
        title="关闭并标记已读"
        aria-label="关闭并标记已读"
        className="h-6 w-6 rounded-[6px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-card)] inline-flex items-center justify-center cursor-pointer shrink-0"
      >
        <X className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}

export function AnnouncementDrawer({
  announcements,
  readIds,
  loading,
  onClose,
  onRefresh,
  onMarkRead,
  onOpen,
}: {
  announcements: TakoAnnouncement[];
  readIds: Set<string>;
  loading: boolean;
  onClose: () => void;
  onRefresh: () => void;
  onMarkRead: (ids: string[]) => void;
  onOpen: (announcement: TakoAnnouncement) => void;
}) {
  const unreadKeys = announcements
    .filter((item) => !isAnnouncementRead(item, readIds))
    .map((item) => announcementReadKey(item))
    .filter(Boolean);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  return (
    <div
      data-testid="announcement-drawer"
      className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop flex justify-end"
      onClick={onClose}
    >
      <div
        className="tako-modal-enter h-full w-full max-w-[460px] bg-[var(--bg-card)] border-l border-[var(--border)] shadow-[var(--shadow-modal)] flex flex-col"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="px-4 py-3.5 border-b border-[var(--border)] flex items-center justify-between gap-2 shrink-0">
          <div className="flex items-center gap-2 min-w-0">
            <span className="h-8 w-8 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
              <Bell className="h-4 w-4" />
            </span>
            <div className="min-w-0">
              <div className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                站内公告
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] tabular-nums">
                共 {announcements.length} 条 · {unreadKeys.length} 条未读
              </div>
            </div>
          </div>
          <div className="flex items-center gap-1 shrink-0">
            <button
              type="button"
              onClick={onRefresh}
              disabled={loading}
              title="刷新公告"
              aria-label="刷新公告"
              className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`}
              />
            </button>
            <button
              type="button"
              data-testid="announcement-mark-all"
              onClick={() => onMarkRead(unreadKeys)}
              disabled={unreadKeys.length === 0}
              className="h-7 px-2 rounded-[7px] text-[11.5px] font-medium text-[var(--accent)] hover:bg-[var(--accent-soft)] inline-flex items-center cursor-pointer disabled:opacity-40 disabled:cursor-default"
            >
              全部已读
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label="关闭"
              className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="flex-1 min-h-0 overflow-y-auto subtle-scroll p-3 flex flex-col gap-2">
          {announcements.length === 0 && (
            <div className="py-14 text-center text-[12.5px] text-[var(--text-muted)] flex flex-col items-center gap-2">
              <Info className="h-6 w-6" />
              {loading ? "正在拉取站内公告..." : "暂无站内公告"}
            </div>
          )}
          {announcements.map((item) => {
            const unread = !isAnnouncementRead(item, readIds);
            const meta = announcementTypeMeta(item.type);
            return (
              <div
                key={item.id}
                data-testid={`announcement-item-${item.id}`}
                className={`rounded-[10px] border px-3 py-2.5 transition ${
                  unread
                    ? "border-[var(--accent-border)] bg-[var(--accent-soft)]/35"
                    : "border-[var(--border)] bg-[var(--bg-card)]"
                }`}
              >
                <button
                  type="button"
                  onClick={() => {
                    onMarkRead([announcementReadKey(item)]);
                    onOpen(item);
                  }}
                  className="w-full text-left cursor-pointer group"
                >
                  <div className="flex items-start gap-2 min-w-0">
                    <span
                      className="mt-1.5 h-2 w-2 rounded-full shrink-0"
                      style={{
                        background: unread ? meta.color : "var(--border-strong)",
                      }}
                    />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <AnnouncementTypeBadge type={item.type} />
                        <span className="text-[12.5px] font-semibold text-[var(--text-primary)] truncate group-hover:text-[var(--accent)] transition">
                          {announcementTitle(item.content)}
                        </span>
                      </div>
                      <div className="mt-1 text-[10.5px] text-[var(--text-muted)] tabular-nums flex items-center gap-1">
                        <CalendarDays className="h-3 w-3" />
                        {formatAnnouncementDate(item.publishDate)}
                        {unread && (
                          <span className="ml-1 text-[var(--danger)] font-semibold">
                            未读
                          </span>
                        )}
                      </div>
                    </div>
                    <ChevronRight className="h-3.5 w-3.5 text-[var(--text-muted)] shrink-0 mt-1" />
                  </div>
                </button>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function AnnouncementQuickActionCard({
  action,
  onTrigger,
}: {
  action: TakoAnnouncementAction;
  onTrigger: (action: TakoAnnouncementAction) => void;
}) {
  if (action.type !== "quick_use_model" || !action.modelId) return null;
  const harnesses = (action.targetHarnesses ?? []).filter((h) => h.trim() !== "");
  const label = action.label?.trim() || "一键配置该模型";
  return (
    <div
      data-testid="announcement-quick-action"
      className="mt-3 rounded-[10px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/40 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-2.5"
    >
      <div className="min-w-0 flex-1">
        <div className="text-[12px] font-semibold text-[var(--text-primary)] font-mono truncate">
          {action.modelId}
        </div>
        {harnesses.length > 0 && (
          <div className="mt-0.5 text-[10.5px] text-[var(--text-muted)] truncate">
            适用客户端：{harnesses.join(" · ")}
          </div>
        )}
      </div>
      <button
        type="button"
        onClick={() => onTrigger(action)}
        className="h-7 px-3 rounded-[7px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium transition cursor-pointer shrink-0"
      >
        {label}
      </button>
    </div>
  );
}

export function AnnouncementDetailModal({
  announcement,
  onClose,
  onMarkRead,
  onQuickAction,
}: {
  announcement: TakoAnnouncement;
  onClose: () => void;
  onMarkRead: (ids: string[]) => void;
  onQuickAction?: (action: TakoAnnouncementAction) => void;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const handleQuickAction = (action: TakoAnnouncementAction) => {
    onMarkRead([announcementReadKey(announcement)]);
    onClose();
    if (onQuickAction) {
      onQuickAction(action);
    } else if (action.url) {
      openExternal(action.url);
    }
  };

  return (
    <div
      data-testid="announcement-detail-modal"
      role="dialog"
      aria-modal="true"
      aria-label="站内公告详情"
      className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop backdrop-blur-[3px] flex items-center justify-center p-4"
      onClick={onClose}
    >
      <div
        className="tako-modal-enter w-full max-w-[560px] max-h-[82vh] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden flex flex-col"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="px-5 py-4 border-b border-[var(--border)] flex items-start justify-between gap-3 shrink-0">
          <div className="min-w-0">
            <div className="flex items-center gap-2 flex-wrap">
              <AnnouncementTypeBadge type={announcement.type} />
              <span className="text-[10.5px] text-[var(--text-muted)] tabular-nums flex items-center gap-1">
                <CalendarDays className="h-3 w-3" />
                {formatAnnouncementDate(announcement.publishDate)}
              </span>
            </div>
            <h2 className="mt-1.5 text-[14.5px] font-semibold text-[var(--text-primary)] leading-snug">
              {announcementTitle(announcement.content)}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="关闭"
            className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="px-5 py-4 overflow-y-auto subtle-scroll flex-1 min-h-0">
          <AnnouncementMarkdown content={announcement.content} />
          {announcement.extra.trim() && (
            <div className="mt-3 pt-3 border-t border-[var(--border)]">
              <AnnouncementMarkdown
                content={announcement.extra}
                className="text-[var(--text-muted)]"
              />
            </div>
          )}
          {announcement.action && (
            <AnnouncementQuickActionCard
              action={announcement.action}
              onTrigger={handleQuickAction}
            />
          )}
        </div>
        <div className="px-5 py-3 border-t border-[var(--border)] flex justify-end shrink-0">
          <button
            type="button"
            onClick={() => {
              onMarkRead([announcementReadKey(announcement)]);
              onClose();
            }}
            className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium transition cursor-pointer"
          >
            我知道了
          </button>
        </div>
      </div>
    </div>
  );
}

export function AnnouncementPopupModal({
  announcement,
  onAcknowledge,
  onQuickAction,
}: {
  announcement: TakoAnnouncement;
  onAcknowledge: () => void;
  onQuickAction?: (action: TakoAnnouncementAction) => void;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onAcknowledge();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onAcknowledge]);

  const handleQuickAction = (action: TakoAnnouncementAction) => {
    onAcknowledge();
    if (onQuickAction) {
      onQuickAction(action);
    } else if (action.url) {
      openExternal(action.url);
    }
  };

  return (
    <div
      data-testid="announcement-popup-modal"
      role="dialog"
      aria-modal="true"
      aria-label="重要站内公告"
      className="tako-backdrop-enter fixed inset-0 z-[60] modal-backdrop backdrop-blur-[4px] flex items-center justify-center p-4"
      onClick={onAcknowledge}
    >
      <div
        className="tako-modal-enter w-full max-w-[560px] max-h-[84vh] rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden flex flex-col"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="px-5 py-4 border-b border-[var(--border)] flex items-start gap-3 shrink-0">
          <span className="h-9 w-9 rounded-[10px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
            <Megaphone className="h-[18px] w-[18px]" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <span className="text-[11px] font-semibold text-[var(--accent)]">
                重要公告
              </span>
              <AnnouncementTypeBadge type={announcement.type} />
              <span className="text-[10.5px] text-[var(--text-muted)] tabular-nums flex items-center gap-1">
                <CalendarDays className="h-3 w-3" />
                {formatAnnouncementDate(announcement.publishDate)}
              </span>
            </div>
            <h2 className="mt-1 text-[14.5px] font-semibold text-[var(--text-primary)] leading-snug">
              {announcementTitle(announcement.content)}
            </h2>
          </div>
          <button
            type="button"
            data-testid="announcement-popup-close"
            onClick={onAcknowledge}
            aria-label="关闭并标记已读"
            className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] inline-flex items-center justify-center cursor-pointer shrink-0"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="px-5 py-4 overflow-y-auto subtle-scroll flex-1 min-h-0">
          <AnnouncementMarkdown content={announcement.content} />
          {announcement.extra.trim() && (
            <div className="mt-3 pt-3 border-t border-[var(--border)]">
              <AnnouncementMarkdown
                content={announcement.extra}
                className="text-[var(--text-muted)]"
              />
            </div>
          )}
          {announcement.action && (
            <AnnouncementQuickActionCard
              action={announcement.action}
              onTrigger={handleQuickAction}
            />
          )}
        </div>
        <div className="px-5 py-3 border-t border-[var(--border)] flex items-center justify-between gap-3 shrink-0">
          <span className="text-[10.5px] text-[var(--text-muted)]">
            点击确认后不再重复弹出
          </span>
          <button
            type="button"
            data-testid="announcement-popup-ack"
            onClick={onAcknowledge}
            className="h-8 px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium transition cursor-pointer"
          >
            我知道了
          </button>
        </div>
      </div>
    </div>
  );
}
