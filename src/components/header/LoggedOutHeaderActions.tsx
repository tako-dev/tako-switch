import { useEffect, useRef, useState } from "react";
import { ChevronDown, KeyRound, Plus, Trash2 } from "lucide-react";
import type { AccountStatus } from "../../lib/api";

type SavedKeyItem = NonNullable<AccountStatus["savedKeys"]>[number];

export interface LoggedOutHeaderActionsProps {
  savedKeys: SavedKeyItem[];
  loggingIn: boolean;
  switchingKeyId: string | null;
  onOAuthLogin: () => void;
  onOpenRegister?: () => void;
  onOpenKeyModal: () => void;
  onSwitchKey: (keyId: string) => void;
  onRemoveKey: (keyId: string) => void;
}

export function LoggedOutHeaderActions({
  savedKeys,
  loggingIn,
  switchingKeyId,
  onOAuthLogin,
  onOpenRegister,
  onOpenKeyModal,
  onSwitchKey,
  onRemoveKey,
}: LoggedOutHeaderActionsProps) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div className="flex items-center gap-1 min-[820px]:gap-1.5 min-w-0">
      {savedKeys.length > 0 && (
        <div className="relative min-w-0 shrink-0" ref={ref}>
          <button
            type="button"
            data-testid="topbar-saved-keys-logged-out"
            onClick={() => setOpen((prev) => !prev)}
            title={`已存密钥 (${savedKeys.length})`}
            className="h-7 px-1.5 min-[860px]:px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap shrink-0"
          >
            <KeyRound className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
            <span className="hidden min-[900px]:inline">已存密钥 ({savedKeys.length})</span>
            <span className="min-[900px]:hidden tabular-nums">密钥({savedKeys.length})</span>
            <ChevronDown className="hidden min-[820px]:inline h-3 w-3 text-[var(--text-muted)] shrink-0" />
          </button>
          {open && (
            <div className="absolute right-0 mt-1.5 w-[296px] rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-3 z-40 flex flex-col gap-2">
              <div className="flex items-center justify-between">
                <span className="text-[11.5px] font-semibold text-[var(--text-secondary)]">
                  选择本地密钥重新激活
                </span>
                <button
                  type="button"
                  onClick={() => {
                    setOpen(false);
                    onOpenKeyModal();
                  }}
                  className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--accent)] hover:underline cursor-pointer"
                >
                  <Plus className="h-3 w-3" />
                  <span>添加密钥</span>
                </button>
              </div>
              <div className="flex flex-col gap-1 max-h-[196px] overflow-y-auto subtle-scroll">
                {savedKeys.map((item) => (
                  <div
                    key={item.id}
                    className="group rounded-[8px] border border-transparent hover:border-[var(--border)] hover:bg-[var(--bg-subtle)] px-2 py-1.5 flex items-center gap-2"
                  >
                    <button
                      type="button"
                      disabled={Boolean(switchingKeyId)}
                      onClick={() => {
                        onSwitchKey(item.id);
                        setOpen(false);
                      }}
                      className="flex-1 min-w-0 text-left cursor-pointer disabled:opacity-60"
                    >
                      <div className="flex items-center gap-1.5">
                        <span className="text-[12px] font-medium text-[var(--text-primary)] truncate">
                          {item.displayLabel}
                        </span>
                        {item.alias && !item.displayLabel.includes(item.alias) && (
                          <span className="text-[10px] px-1.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                            {item.alias}
                          </span>
                        )}
                      </div>
                      <div className="text-[10.5px] font-mono text-[var(--text-muted)] truncate">
                        {item.maskedKey}
                      </div>
                    </button>
                    <button
                      type="button"
                      disabled={Boolean(switchingKeyId)}
                      onClick={(e) => {
                        e.stopPropagation();
                        setOpen(false);
                        onRemoveKey(item.id);
                      }}
                      title="从本地列表移除"
                      className="p-1 rounded text-[var(--text-muted)] hover:text-[var(--danger)] hover:bg-[var(--danger-soft)] opacity-0 group-hover:opacity-100 transition cursor-pointer shrink-0"
                    >
                      <Trash2 className="h-3 w-3" />
                    </button>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
      <button
        type="button"
        data-testid="topbar-key-login"
        onClick={onOpenKeyModal}
        title="使用 API Key 登录"
        className="h-7 px-1.5 min-[860px]:px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1 transition cursor-pointer whitespace-nowrap shrink-0"
      >
        <KeyRound className="hidden min-[860px]:inline h-3.5 w-3.5 shrink-0" />
        <span>Key 登录</span>
      </button>
      {onOpenRegister && (
        <button
          type="button"
          data-testid="header-register"
          onClick={onOpenRegister}
          className="h-7 px-1.5 min-[860px]:px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[11.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition cursor-pointer whitespace-nowrap shrink-0"
        >
          注册
        </button>
      )}
      <button
        type="button"
        data-testid="topbar-oauth-login"
        onClick={onOAuthLogin}
        disabled={loggingIn}
        className="h-7 px-2 min-[860px]:px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[11.5px] font-medium transition cursor-pointer disabled:opacity-60 whitespace-nowrap shrink-0"
      >
        {loggingIn ? "登录中..." : "登录 Tako"}
      </button>
    </div>
  );
}
