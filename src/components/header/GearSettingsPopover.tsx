import { useEffect, useRef, useState } from "react";
import { Moon, RefreshCw, Settings, SlidersHorizontal, Sun } from "lucide-react";
import type { UiMode } from "../../lib/api";
import { ToggleSwitch, type NavRoute } from "../UiPrimitives";

export interface GearSettingsPopoverProps {
  activeRoute: NavRoute;
  uiMode: UiMode;
  isDark: boolean;
  refreshing: boolean;
  checkingUpdates: boolean;
  onChangeUiMode: (mode: UiMode) => void;
  onToggleTheme: () => void;
  onRefresh: () => void;
  onGoHome: () => void;
  onOpenGeneralSettings: () => void;
}

export function GearSettingsPopover({
  activeRoute,
  uiMode,
  isDark,
  refreshing,
  checkingUpdates,
  onChangeUiMode,
  onToggleTheme,
  onRefresh,
  onGoHome,
  onOpenGeneralSettings,
}: GearSettingsPopoverProps) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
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

  const isSimple = uiMode === "simple";

  return (
    <div className="relative shrink-0" ref={menuRef}>
      <button
        type="button"
        data-testid="topbar-gear-menu"
        onClick={() => setOpen((prev) => !prev)}
        title="视图与设置菜单"
        aria-label="视图与设置菜单"
        aria-expanded={open}
        className={`group tako-btn-press relative h-7 w-7 shrink-0 rounded-[8px] border inline-flex items-center justify-center cursor-pointer ${
          open || activeRoute === "general"
            ? "border-[var(--border-strong)] bg-[var(--bg-subtle)] text-[var(--text-primary)]"
            : "border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
        }`}
      >
        <Settings className="h-3.5 w-3.5 transition-transform duration-300 group-hover:rotate-45" />
      </button>

      {open && (
        <div
          data-testid="topbar-gear-popover"
          className="tako-popover-enter absolute right-0 mt-1.5 w-[236px] rounded-[13px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-1.5 z-40 flex flex-col gap-0.5"
        >
          {/* Option A: Low-frequency Simple / Full View Preference */}
          <div
            data-testid="topbar-mode-switcher"
            data-mode={uiMode}
            className="rounded-[9px] bg-[var(--bg-subtle)]/80 px-2.5 py-2 flex items-center justify-between gap-2.5"
          >
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] leading-tight">
                简洁启动视图
              </div>
              <div className="text-[10.5px] text-[var(--text-muted)] mt-0.5 leading-snug">
                隐藏顶栏多页签与模型细节
              </div>
            </div>
            <ToggleSwitch
              checked={isSimple}
              ariaLabel="简洁启动视图"
              testId="gear-simple-view-switch"
              onChange={(nextSimple) => {
                onChangeUiMode(nextSimple ? "simple" : "developer");
              }}
            />
          </div>

          <div className="h-px bg-[var(--border)] my-1 mx-1" />

          <button
            type="button"
            data-testid="gear-theme-item"
            onClick={onToggleTheme}
            className="w-full rounded-[8px] px-2.5 py-1.5 text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] flex items-center justify-between gap-2 cursor-pointer transition"
          >
            <span className="inline-flex items-center gap-2">
              {isDark ? (
                <Sun className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
              ) : (
                <Moon className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
              )}
              <span>外观主题</span>
            </span>
            <span className="text-[11.5px] text-[var(--text-muted)]">
              {isDark ? "深色" : "浅色"}
            </span>
          </button>

          <button
            type="button"
            data-testid="topbar-refresh"
            disabled={refreshing || checkingUpdates}
            onClick={() => {
              onRefresh();
              setOpen(false);
            }}
            className="w-full rounded-[8px] px-2.5 py-1.5 text-[12px] text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] flex items-center justify-between gap-2 cursor-pointer transition disabled:opacity-50"
          >
            <span className="inline-flex items-center gap-2">
              <RefreshCw
                className={`h-3.5 w-3.5 text-[var(--text-secondary)] ${
                  refreshing || checkingUpdates ? "animate-spin" : ""
                }`}
              />
              <span>刷新连接与状态</span>
            </span>
          </button>

          <div className="h-px bg-[var(--border)] my-1 mx-1" />

          <button
            type="button"
            data-testid="topbar-general-settings"
            onClick={() => {
              setOpen(false);
              if (activeRoute === "general") onGoHome();
              else onOpenGeneralSettings();
            }}
            className="w-full rounded-[8px] px-2.5 py-1.5 text-[12px] font-medium text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] flex items-center justify-between gap-2 cursor-pointer transition"
          >
            <span className="inline-flex items-center gap-2">
              <SlidersHorizontal className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
              <span>{activeRoute === "general" ? "返回首页" : "偏好设置..."}</span>
            </span>
            <span className="text-[11px] text-[var(--text-muted)]">⌘,</span>
          </button>
        </div>
      )}
    </div>
  );
}
