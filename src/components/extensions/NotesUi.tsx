import { useEffect, useMemo, useState } from "react";
import {
  Check,
  Copy,
  FolderOpen,
  Info,
  Loader2,
  Lock,
  Pencil,
  Plus,
  Sparkles,
  Undo2,
  X,
} from "lucide-react";
import {
  api,
  parseOrganizeFailure,
  type ExtPlatform,
  type NoteRecord,
  type NoteSource,
  type NotesSnapshot,
  type OrganizeAction,
  type OrganizeFailure,
  type OrganizePreview,
  type OrganizeProposal,
} from "../../lib/api";
import { EXT_BUTTON, EXT_PRIMARY_BUTTON } from "./ExtensionPrimitives";

export const NOTE_LIMIT = 40;
const SYSTEM_OPEN_KEY = "tako-switch-system-skills-open";

export const CATEGORY_TONES = [
  "text-[var(--note-tone-1)] border-[var(--note-tone-1-border)] bg-[var(--note-tone-1-soft)]",
  "text-[var(--note-tone-2)] border-[var(--note-tone-2-border)] bg-[var(--note-tone-2-soft)]",
  "text-[var(--note-tone-3)] border-[var(--note-tone-3-border)] bg-[var(--note-tone-3-soft)]",
  "text-[var(--note-tone-4)] border-[var(--note-tone-4-border)] bg-[var(--note-tone-4-soft)]",
  "text-[var(--note-tone-5)] border-[var(--note-tone-5-border)] bg-[var(--note-tone-5-soft)]",
];

export interface NoteSubject {
  key: string;
  kind: "skill" | "mcp";
  name: string;
  description: string;
  origin: "user" | "system" | "shared";
  client?: ExtPlatform | null;
  path?: string;
}

export function noteKey(kind: "skill" | "mcp", id: string): string {
  return `${kind}:${id}`;
}

export function categoryTone(category: string): string {
  const index = Math.abs(hashText(category)) % CATEGORY_TONES.length;
  return CATEGORY_TONES[index];
}

function hashText(value: string): number {
  return [...value].reduce((sum, char) => sum + char.charCodeAt(0), 0);
}

export function useSystemBlockOpen(): [boolean, (open: boolean) => void] {
  const [open, setOpen] = useState(() => {
    const stored = localStorage.getItem(SYSTEM_OPEN_KEY);
    return stored === null ? true : stored === "1";
  });
  const update = (next: boolean) => {
    localStorage.setItem(SYSTEM_OPEN_KEY, next ? "1" : "0");
    setOpen(next);
  };
  return [open, update];
}

export function highlight(text: string, query: string): string {
  if (!query) return text;
  const index = text.toLocaleLowerCase().indexOf(query.toLocaleLowerCase());
  if (index < 0) return text;
  return `${text.slice(0, index)}\0${text.slice(index, index + query.length)}\0${text.slice(index + query.length)}`;
}

export function Highlighted({ text, query }: { text: string; query: string }) {
  const marked = highlight(text, query);
  if (!marked.includes("\0")) return <>{text}</>;
  const [before, hit, after] = marked.split("\0");
  return (
    <>
      {before}
      <mark className="rounded-sm bg-[var(--warning-soft)] px-px text-[var(--warning)]">{hit}</mark>
      {after}
    </>
  );
}

export function NoteTitle({
  subject,
  record,
  query,
  onEdit,
}: {
  subject: NoteSubject;
  record?: NoteRecord;
  query: string;
  onEdit: () => void;
}) {
  const note = record?.note ?? "";
  return (
    <div className="min-w-0">
      <div className="flex min-w-0 items-center gap-1.5">
        {note ? (
          <span className="min-w-0 truncate text-[12.5px] font-semibold" title={note}>
            <Highlighted text={note} query={query} />
          </span>
        ) : (
          <span className="min-w-0 truncate font-mono text-[12.5px] font-semibold" title={subject.name}>
            <Highlighted text={subject.name} query={query} />
          </span>
        )}
        {note && record && <NoteSourceBadge source={record.source} locked={record.locked} />}
        {record?.category && (
          <span className={`inline-flex h-[17px] shrink-0 items-center rounded-full border px-1.5 text-[10px] ${categoryTone(record.category)}`}>
            {record.category}
          </span>
        )}
        {subject.origin === "system" && (
          <span className="inline-flex h-[17px] shrink-0 items-center gap-0.5 rounded border border-[var(--system-border)] bg-[var(--system-soft)] px-1 text-[10px] font-semibold text-[var(--system)]">
            <Lock className="h-2.5 w-2.5" />
            系统内置 · 只读
          </span>
        )}
      </div>
      <div className="mt-0.5 flex min-w-0 items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
        {note ? (
          <code className="max-w-[220px] shrink-0 truncate rounded bg-[var(--bg-subtle)] px-1 font-mono text-[10.5px] text-[var(--text-secondary)]" title={subject.name}>
            <Highlighted text={subject.name} query={query} />
          </code>
        ) : (
          <button
            type="button"
            onClick={onEdit}
            className="inline-flex h-[17px] shrink-0 cursor-pointer items-center gap-0.5 rounded border border-dashed border-[var(--accent-border)] px-1 text-[11px] text-[var(--accent-hover)] hover:bg-[var(--accent-soft)]"
          >
            <Plus className="h-2.5 w-2.5" />
            添加中文备注
          </button>
        )}
        {subject.description && (
          <span className="min-w-0 truncate" title={subject.description}>
            <Highlighted text={subject.description} query={query} />
          </span>
        )}
      </div>
    </div>
  );
}

function NoteSourceBadge({ source, locked }: { source: NoteSource; locked: boolean }) {
  if (locked) {
    return (
      <span title="已锁定：AI 整理不会覆盖" className="inline-flex h-[17px] shrink-0 items-center gap-0.5 rounded bg-[var(--accent-soft)] px-1 text-[10px] font-semibold text-[var(--note-manual-fg)]">
        <Lock className="h-2.5 w-2.5" />
        手动
      </span>
    );
  }
  if (source === "manual") {
    return (
      <span title="手动备注，未锁定：AI 整理可以改写" className="inline-flex h-[17px] shrink-0 items-center gap-0.5 rounded bg-[var(--accent-soft)] px-1 text-[10px] font-semibold text-[var(--note-manual-fg)]">
        手动
      </span>
    );
  }
  return (
    <span title="AI 生成，未锁定。编辑保存时默认锁定，也可取消勾选" className="inline-flex h-[17px] shrink-0 items-center gap-0.5 rounded bg-[var(--ai-soft)] px-1 text-[10px] font-semibold text-[var(--ai-fg)]">
      <Sparkles className="h-2.5 w-2.5" />
      AI
    </span>
  );
}

export function NoteEditPanel({
  subject,
  record,
  categories,
  onCancel,
  onSaved,
}: {
  subject: NoteSubject;
  record?: NoteRecord;
  categories: string[];
  onCancel: () => void;
  onSaved: (snapshot: NotesSnapshot) => void;
}) {
  const [note, setNote] = useState(record?.note ?? "");
  const [category, setCategory] = useState(record?.category ?? "");
  const [customCategory, setCustomCategory] = useState("");
  // 新增备注、编辑 AI 备注默认锁定；编辑已有手动备注时回显其锁定状态。
  const [locked, setLocked] = useState(record?.source === "ai" ? true : (record?.locked ?? true));
  const [suggestion, setSuggestion] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const choices = useMemo(
    () => [...new Set([...categories, category].filter(Boolean))],
    [categories, category],
  );

  const suggest = async () => {
    setBusy(true);
    setError(null);
    try {
      const preview = await api.previewExtensionNotes({
        targets: [
          {
            key: subject.key,
            kind: subject.kind,
            name: subject.name,
            description: subject.description,
            origin: subject.origin,
          },
        ],
        rewriteAi: true,
      });
      const next = preview.proposals.find((item) => item.key === subject.key);
      if (next?.action === "skipLocked" || !next?.suggestedNote || next.suggestedNote === record?.note) {
        if (record?.locked) {
          setError(
            locked
              ? "这条备注已锁定，AI 不会覆盖。取消勾选「锁定此备注」并保存后可重新生成建议。"
              : "取消勾选「锁定此备注」并保存后可重新生成建议。",
          );
        } else {
          setError("没有生成可用的新备注");
        }
        return;
      }
      setSuggestion(next.suggestedNote);
      if (next.suggestedCategory) setCategory(next.suggestedCategory);
    } catch (err) {
      setError(parseOrganizeFailure(err).message);
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    const value = note.trim();
    if (!value) {
      setError("请先填写中文备注");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const chosen = (customCategory.trim() || category).trim();
      onSaved(
        await api.saveExtensionNote({
          key: subject.key,
          note: value.slice(0, NOTE_LIMIT),
          category: chosen,
          locked,
          source: "manual",
        }),
      );
    } catch (err) {
      setError(String(err));
      setBusy(false);
    }
  };

  return (
    <div
      className="mx-2 mb-2.5 rounded-[10px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/40 p-2.5"
      onKeyDown={(event) => {
        if (event.key === "Escape") onCancel();
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey || event.target instanceof HTMLInputElement)) {
          event.preventDefault();
          void save();
        }
        if (event.key === "Tab" && suggestion && !note) {
          event.preventDefault();
          setNote(suggestion);
        }
      }}
    >
      <div className="flex items-center gap-2">
        <div className="flex h-[34px] min-w-0 flex-1 items-center gap-2 rounded-lg border border-[var(--accent)] bg-[var(--bg-card)] px-2.5">
          <Pencil className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)]" />
          <input
            autoFocus
            value={note}
            maxLength={NOTE_LIMIT}
            placeholder={suggestion || "用一句中文写下它是干嘛的"}
            onChange={(event) => setNote(event.target.value.slice(0, NOTE_LIMIT))}
            className="min-w-0 flex-1 bg-transparent text-[13px] outline-none"
          />
          <span className="shrink-0 text-[11px] tabular-nums text-[var(--text-muted)]">
            {note.length}/{NOTE_LIMIT}
          </span>
        </div>
        <button type="button" disabled={busy} onClick={() => void suggest()} className={`${EXT_BUTTON} !h-8`}>
          {busy ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Sparkles className="h-3.5 w-3.5 text-[var(--ai-fg)]" />}
          AI 帮我写
        </button>
      </div>
      {suggestion && suggestion !== note && (
        <div className="mt-2 flex items-center gap-2 text-[11.5px]">
          <Sparkles className="h-3 w-3 text-[var(--ai-fg)]" />
          <span className="text-[var(--ai-fg)]">AI 建议：</span>
          <span className="min-w-0 truncate">{suggestion}</span>
          <button type="button" onClick={() => setNote(suggestion)} className={`${EXT_BUTTON} !h-[22px] !px-1.5 !text-[11px]`}>
            采用 Tab
          </button>
        </div>
      )}
      <div className="mt-2 flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
        <span>分类</span>
        {choices.map((item) => (
          <button
            key={item}
            type="button"
            onClick={() => {
              setCategory(item);
              setCustomCategory("");
            }}
            className={`inline-flex h-[21px] cursor-pointer items-center rounded-full border px-2 text-[10.5px] ${item === category && !customCategory ? categoryTone(item) : "border-[var(--border)] text-[var(--text-muted)]"}`}
          >
            {item}
          </button>
        ))}
        <input
          value={customCategory}
          placeholder="新分类"
          maxLength={24}
          onChange={(event) => setCustomCategory(event.target.value)}
          className="h-[21px] w-20 rounded-full border border-dashed border-[var(--border)] bg-transparent px-2 text-[10.5px] outline-none"
        />
      </div>
      <div className="mt-2 flex flex-wrap items-center gap-2 text-[11px] text-[var(--text-secondary)]">
        <button type="button" onClick={() => setLocked((value) => !value)} className="inline-flex cursor-pointer items-center gap-1.5">
          <span className={`grid h-3.5 w-3.5 place-items-center rounded border ${locked ? "border-[var(--accent)] bg-[var(--accent)] text-white" : "border-[var(--border-strong)]"}`}>
            {locked && <Check className="h-2.5 w-2.5" />}
          </span>
          锁定此备注，AI 整理时不覆盖
        </button>
        <span className="ml-auto inline-flex min-w-0 items-center gap-1 text-[10.5px] text-[var(--text-muted)]">
          <Info className="h-3 w-3 shrink-0" />
          {subject.origin === "system"
            ? "只写入 Tako 备注库，不修改客户端内置文件"
            : `英文原名 ${subject.name} 保留为副标题`}
        </span>
        <button type="button" onClick={onCancel} className={`${EXT_BUTTON} !h-7`}>
          取消 Esc
        </button>
        <button type="button" disabled={busy} onClick={() => void save()} className={`${EXT_PRIMARY_BUTTON} !h-7`}>
          保存 ↵
        </button>
      </div>
      {error && <p className="mt-1.5 text-[11px] text-[var(--danger)]">{error}</p>}
    </div>
  );
}

export function AiOrganizeButton({ onClick, disabled }: { onClick: () => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      data-testid="ext-ai-organize"
      disabled={disabled}
      onClick={onClick}
      className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border border-transparent bg-[var(--bg-card)] px-2.5 text-[12px] font-semibold text-[var(--ai-fg)] [background:linear-gradient(var(--bg-card),var(--bg-card))_padding-box,var(--ai-grad)_border-box] disabled:cursor-not-allowed disabled:opacity-50"
    >
      <Sparkles className="h-3.5 w-3.5 text-[var(--ai-fg)]" />
      AI 自动整理
    </button>
  );
}

export function AiOrganizeDialog({
  subjects,
  notes,
  onClose,
  onApplied,
  groupingSupported = true,
}: {
  subjects: NoteSubject[];
  notes: NotesSnapshot | null;
  onClose: () => void;
  onApplied: (snapshot: NotesSnapshot, groupByCategory: boolean) => void;
  /** MCP 视图没有按分类分组的列表，关闭后隐藏该选项并改写撤销文案。 */
  groupingSupported?: boolean;
}) {
  const skills = subjects.filter((item) => item.kind === "skill" && item.origin !== "system").length;
  const system = subjects.filter((item) => item.origin === "system").length;
  const mcp = subjects.filter((item) => item.kind === "mcp").length;
  const [includeSystem, setIncludeSystem] = useState(system > 0);
  const [includeMcp, setIncludeMcp] = useState(mcp > 0);
  const [rewriteAi, setRewriteAi] = useState(false);
  const [groupByCategory, setGroupByCategory] = useState(groupingSupported);
  const [lockApplied, setLockApplied] = useState(false);
  const [preview, setPreview] = useState<OrganizePreview | null>(null);
  const [failure, setFailure] = useState<OrganizeFailure | null>(null);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);

  const selected = useMemo(
    () =>
      subjects.filter(
        (item) =>
          (item.kind === "skill" && (item.origin !== "system" || includeSystem)) ||
          (item.kind === "mcp" && includeMcp),
      ),
    [subjects, includeSystem, includeMcp],
  );

  const runPreview = async (only?: NoteSubject[]) => {
    setBusy(true);
    setFailure(null);
    try {
      const targets = (only ?? selected).map((item) => ({
        key: item.key,
        kind: item.kind,
        name: item.name,
        // 描述只作为选择器占位。后端按本地扫描重写，不采用这里的值。
        description: "",
        origin: item.origin,
      }));
      const next = await api.previewExtensionNotes({ targets, rewriteAi });
      setPreview((current) => (only && current ? mergePreview(current, next) : next));
    } catch (err) {
      const parsed = parseOrganizeFailure(err);
      setFailure(parsed);
      if (parsed.partial.length > 0) {
        const partialPreview = previewFromPartial(parsed.partial);
        setPreview((current) => (only && current ? mergePreview(current, partialPreview) : partialPreview));
      }
    } finally {
      setBusy(false);
    }
  };

  const retryRemaining = () => {
    const done = new Set((preview?.proposals ?? []).map((item) => item.key));
    const remaining = selected.filter((item) => !done.has(item.key));
    if (remaining.length === 0) return;
    void runPreview(remaining);
  };

  const keepPartial = () => setFailure(null);

  const updateProposal = (key: string, patch: Partial<OrganizeProposal>) => {
    setPreview((current) =>
      current
        ? {
            ...current,
            proposals: current.proposals.map((item) => (item.key === key ? { ...item, ...patch } : item)),
          }
        : current,
    );
  };

  const apply = async (items: OrganizeProposal[]) => {
    setBusy(true);
    try {
      const snapshot = await api.applyExtensionNotes({ proposals: items, lock: lockApplied });
      onApplied(snapshot, groupByCategory);
    } catch (err) {
      setFailure(parseOrganizeFailure(err));
      setBusy(false);
    }
  };

  const actionable = preview?.proposals.filter((item) => item.action === "add" || item.action === "rewrite") ?? [];

  return (
    <div className="fixed inset-0 z-40 flex items-start justify-center bg-[var(--backdrop)] px-4 pt-16" role="dialog" aria-label="AI 自动整理">
      <div className="flex max-h-[calc(100vh-120px)] w-[860px] max-w-full flex-col overflow-hidden rounded-[14px] border border-[var(--border-strong)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)]">
        <div className="flex items-start gap-2.5 border-b border-[var(--border)] px-4 py-3">
          <span className="grid h-8 w-8 shrink-0 place-items-center rounded-[9px] bg-[image:var(--ai-grad)] text-[var(--ai-on)]">
            <Sparkles className="h-4 w-4" />
          </span>
          <div>
            <h2 className="text-[15px] font-semibold">AI 自动整理</h2>
            <p className="text-[11.5px] text-[var(--text-secondary)]">只发送名称和英文描述，不上传技能文件。预览确认前不会写入。</p>
          </div>
          <button type="button" onClick={onClose} aria-label="关闭" className="ml-auto grid h-7 w-7 place-items-center rounded-md text-[var(--text-muted)] hover:bg-[var(--bg-hover)]">
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="flex min-h-0 flex-1 flex-col gap-2.5 overflow-auto px-4 py-3">
          {!preview && (
            <div className="flex flex-wrap items-center gap-3 text-[11.5px] text-[var(--text-secondary)]">
              <span>范围</span>
              <span>Skills {skills}</span>
              {system > 0 && (
                <label className="inline-flex items-center gap-1.5">
                  <input type="checkbox" checked={includeSystem} onChange={(event) => setIncludeSystem(event.target.checked)} />
                  含系统内置 {system}
                </label>
              )}
              {mcp > 0 && (
                <label className="inline-flex items-center gap-1.5">
                  <input type="checkbox" checked={includeMcp} onChange={(event) => setIncludeMcp(event.target.checked)} />
                  MCP {mcp}
                </label>
              )}
              <label className="inline-flex items-center gap-1.5" title="手动锁定的备注始终跳过">
                <input type="checkbox" checked={rewriteAi} onChange={(event) => setRewriteAi(event.target.checked)} />
                改写过去 AI 生成的备注
              </label>
            </div>
          )}
          {busy && (
            <div className="flex items-center gap-2 text-[12px] text-[var(--text-secondary)]">
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
              正在生成预览，确认前不会写入备注库…
            </div>
          )}
          {failure && (
            <div className="rounded-[10px] border border-[var(--danger)]/35 bg-[var(--danger-soft)] p-2.5 text-[12px]">
              <p className="font-semibold text-[var(--danger)]">{failure.message}</p>
              <p className="mt-1 text-[11px] text-[var(--text-secondary)]">
                诊断码 <code>{failure.code}</code> · {failure.diagnostic}
              </p>
              <p className="mt-1 text-[11px] text-[var(--success)]">未写入任何备注。已生成的部分留在本次预览里，重试不会重复落盘。</p>
              <button
                type="button"
                onClick={() => {
                  void navigator.clipboard?.writeText(`${failure.code}\n${failure.diagnostic}`);
                  setCopied(true);
                }}
                className={`${EXT_BUTTON} mt-2 !h-7`}
              >
                <Copy className="h-3 w-3" />
                {copied ? "已复制" : "复制诊断"}
              </button>
            </div>
          )}
          {preview && (
            <>
              <div className="flex flex-wrap gap-2 text-[11.5px]">
                <Summary n={preview.added} label="新增" />
                <Summary n={preview.rewritten} label="改写" />
                <Summary n={preview.skippedLocked} label="锁定跳过" />
                <Summary n={preview.unchanged} label="不变" />
                <Summary n={preview.categories.length} label="个分类" />
              </div>
              <div className="overflow-hidden rounded-[10px] border border-[var(--border)]">
                {preview.proposals.map((item) => (
                  <ProposalRow key={item.key} item={item} onChange={(patch) => updateProposal(item.key, patch)} />
                ))}
              </div>
            </>
          )}
          {notes?.canUndo && <p className="text-[11px] text-[var(--text-muted)]">应用后可在列表页脚撤销本次整理。</p>}
        </div>
        <div className="flex flex-wrap items-center gap-2 border-t border-[var(--border)] px-4 py-2.5">
          {preview && (
            <>
              {groupingSupported && (
                <label className="inline-flex items-center gap-1.5 text-[11.5px]">
                  <input type="checkbox" checked={groupByCategory} onChange={(event) => setGroupByCategory(event.target.checked)} />
                  应用后按分类分组展示
                </label>
              )}
              <label className="inline-flex items-center gap-1.5 text-[11.5px]">
                <input type="checkbox" checked={lockApplied} onChange={(event) => setLockApplied(event.target.checked)} />
                同时锁定这些备注
              </label>
            </>
          )}
          <span className="flex-1" />
          <button type="button" onClick={onClose} className={EXT_BUTTON}>取消</button>
          {!preview ? (
            <button type="button" disabled={busy || selected.length === 0} onClick={() => void runPreview()} className={EXT_PRIMARY_BUTTON}>
              生成预览（{selected.length}）
            </button>
          ) : (
            <>
              {failure && preview && (
                <button type="button" disabled={busy} onClick={keepPartial} className={EXT_BUTTON}>
                  仅预览已生成项
                </button>
              )}
              {failure && (
                <button type="button" disabled={busy} onClick={retryRemaining} className={EXT_BUTTON}>
                  重试剩余项
                </button>
              )}
              <button type="button" disabled={busy || actionable.length === 0} onClick={() => void apply(actionable)} className={EXT_PRIMARY_BUTTON}>
                一键全部应用（{actionable.length}）
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function previewFromPartial(partial: OrganizeProposal[]): OrganizePreview {
  return {
    proposals: partial,
    added: partial.filter((item) => item.action === "add").length,
    rewritten: partial.filter((item) => item.action === "rewrite").length,
    skippedLocked: partial.filter((item) => item.action === "skipLocked").length,
    unchanged: partial.filter((item) => item.action === "unchanged").length,
    categories: [...new Set(partial.map((item) => item.suggestedCategory).filter(Boolean))],
  };
}

function mergePreview(current: OrganizePreview, incoming: OrganizePreview): OrganizePreview {
  const proposals = [...current.proposals];
  for (const item of incoming.proposals) {
    const index = proposals.findIndex((existing) => existing.key === item.key);
    if (index >= 0) proposals[index] = item;
    else proposals.push(item);
  }
  return {
    proposals,
    added: proposals.filter((item) => item.action === "add").length,
    rewritten: proposals.filter((item) => item.action === "rewrite").length,
    skippedLocked: proposals.filter((item) => item.action === "skipLocked").length,
    unchanged: proposals.filter((item) => item.action === "unchanged").length,
    categories: [...new Set(proposals.map((item) => item.suggestedCategory).filter(Boolean))],
  };
}

function Summary({ n, label }: { n: number; label: string }) {
  return (
    <span className="inline-flex items-center gap-1.5 rounded-[9px] border border-[var(--border)] px-2.5 py-1">
      <b className="text-[15px] tabular-nums">{n}</b>
      {label}
    </span>
  );
}

function ProposalRow({
  item,
  onChange,
}: {
  item: OrganizeProposal;
  onChange: (patch: Partial<OrganizeProposal>) => void;
}) {
  const editable = item.action === "add" || item.action === "rewrite";
  return (
    <div className={`grid grid-cols-[180px_minmax(0,1fr)_110px] items-center gap-2 border-b border-[var(--border)] px-2.5 py-1.5 text-[12px] last:border-b-0 ${item.action === "skipLocked" ? "opacity-60" : ""}`}>
      <div className="min-w-0">
        <code className="block truncate text-[11px]" title={item.name}>{item.name}</code>
        <span className="text-[10px] text-[var(--text-muted)]">
          {item.kind === "mcp" ? "MCP" : "Skill"}
          {item.origin === "system" ? " · 内置" : ""}
        </span>
      </div>
      <div className="min-w-0">
        {item.action === "rewrite" && (
          <span className="block truncate text-[11px] text-[var(--text-muted)] line-through decoration-[var(--danger)]/60">{item.currentNote}</span>
        )}
        {editable ? (
          <input
            value={item.suggestedNote}
            maxLength={NOTE_LIMIT}
            onChange={(event) => onChange({ suggestedNote: event.target.value.slice(0, NOTE_LIMIT) })}
            className="h-7 w-full rounded-md border border-[var(--success)]/25 bg-[var(--success-soft)] px-2 text-[12px] outline-none"
          />
        ) : (
          <span className="text-[11px] text-[var(--system)]">{item.reason}</span>
        )}
      </div>
      {editable ? (
        <input
          value={item.suggestedCategory}
          maxLength={24}
          onChange={(event) => onChange({ suggestedCategory: event.target.value })}
          className="h-7 rounded-md border border-[var(--border)] bg-transparent px-2 text-[11px] outline-none"
        />
      ) : (
        <span className="truncate text-[11px] text-[var(--text-muted)]">{item.currentCategory}</span>
      )}
    </div>
  );
}

export function UndoOrganizeBar({ onUndo, grouped = true }: { onUndo: () => Promise<void>; grouped?: boolean }) {
  const [busy, setBusy] = useState(false);
  return (
    <div className="flex items-center gap-2 text-[11px] text-[var(--text-secondary)]">
      <span>{grouped ? "已应用本次 AI 整理，列表按分类分组。" : "已应用本次 AI 整理。"}</span>
      <button
        type="button"
        disabled={busy}
        onClick={() => {
          setBusy(true);
          void onUndo().finally(() => setBusy(false));
        }}
        className={`${EXT_BUTTON} !h-7`}
      >
        <Undo2 className="h-3 w-3" />
        撤销本次整理
      </button>
    </div>
  );
}

export function revealPath(path: string) {
  void api.openLocalPath(path);
}

export async function copyPath(path: string) {
  await navigator.clipboard.writeText(path);
}

export function ReadonlyPathMenu({ path, label }: { path: string; label: string }) {
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  return (
    <div className="relative">
      <button type="button" aria-label={`${label} 的操作`} onClick={() => setOpen((value) => !value)} className="grid h-6 w-6 place-items-center rounded-md text-[var(--text-muted)] hover:bg-[var(--bg-hover)]">
        ···
      </button>
      {open && (
        <div className="absolute right-0 z-10 mt-1 w-40 rounded-lg border border-[var(--border)] bg-[var(--bg-card)] p-1 shadow-[var(--shadow-card)]">
          <button type="button" onClick={() => { revealPath(path); setOpen(false); }} className="flex w-full cursor-pointer items-center gap-1.5 rounded px-2 py-1.5 text-left text-[11.5px] hover:bg-[var(--bg-subtle)]">
            <FolderOpen className="h-3.5 w-3.5" />
            在文件管理器中显示
          </button>
          <button
            type="button"
            onClick={() => {
              void copyPath(path).then(() => setCopied(true));
            }}
            className="flex w-full cursor-pointer items-center gap-1.5 rounded px-2 py-1.5 text-left text-[11.5px] hover:bg-[var(--bg-subtle)]"
          >
            <Copy className="h-3.5 w-3.5" />
            {copied ? "已复制路径" : "复制路径"}
          </button>
        </div>
      )}
    </div>
  );
}

export function matchesNote(subject: NoteSubject, record: NoteRecord | undefined, query: string): boolean {
  if (!query) return true;
  return [record?.note, record?.category, subject.name, subject.description]
    .filter(Boolean)
    .some((value) => value!.toLocaleLowerCase().includes(query));
}

export function useNotes() {
  const [notes, setNotes] = useState<NotesSnapshot | null>(null);
  useEffect(() => {
    void api.getExtensionNotes().then(setNotes).catch(() => setNotes({ entries: {}, canUndo: false }));
  }, []);
  return { notes, setNotes };
}

export const ACTION_LABEL: Record<OrganizeAction, string> = {
  add: "新增",
  rewrite: "改写",
  skipLocked: "锁定跳过",
  unchanged: "不变",
};
