import { useEffect, useState } from "react";
import { X } from "lucide-react";
import type { UiMode } from "../lib/api";

interface ModeOnboardingModalProps {
  initialMode?: UiMode;
  detectedDevHints?: string[];
  onSelectMode: (mode: UiMode) => void;
  onDismiss: () => void;
}

export function ModeOnboardingModal({
  initialMode = "simple",
  detectedDevHints = [],
  onSelectMode,
  onDismiss,
}: ModeOnboardingModalProps) {
  const [focused, setFocused] = useState<UiMode>(initialMode);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onDismiss();
      } else if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        e.preventDefault();
        setFocused((prev) => (prev === "simple" ? "developer" : "simple"));
      } else if (e.key === "Enter") {
        e.preventDefault();
        onSelectMode(focused);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [focused, onDismiss, onSelectMode]);

  return (
    <div
      data-testid="mode-onboarding-modal"
      className="tako-backdrop-enter fixed inset-0 z-50 modal-backdrop backdrop-blur-[4px] flex items-center justify-center p-4"
      onClick={onDismiss}
      role="dialog"
      aria-modal="true"
      aria-label="选择工作台模式"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="tako-modal-enter w-full max-w-[624px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] px-7 pt-7 pb-5.5 flex flex-col gap-5"
      >
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0">
            <h2 className="text-[18px] font-bold tracking-[-0.02em] text-[var(--text-primary)]">
              选择工作台模式
            </h2>
            <p className="mt-1 text-[12.5px] text-[var(--text-secondary)]">
              之后随时可在顶部切换栏无缝切换，账号与配置完全共享。
            </p>
            {detectedDevHints.length > 0 && (
              <div className="mt-2.5 inline-flex items-center gap-1.5 rounded-full border border-[var(--success-border)] bg-[var(--success-soft)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--success)]">
                <span className="h-1.5 w-1.5 rounded-full bg-[var(--success)]" />
                <span>本机已检测到 {detectedDevHints.join(" 与 ")}</span>
              </div>
            )}
          </div>
          <button
            type="button"
            onClick={onDismiss}
            aria-label="关闭模式选择"
            className="h-7 w-7 rounded-[7px] text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer shrink-0 transition"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
          {/* Simple Mode Card */}
          <button
            type="button"
            data-testid="onboard-pick-simple"
            onMouseEnter={() => setFocused("simple")}
            onClick={() => onSelectMode("simple")}
            className={`group w-full text-left rounded-[14px] border-[1.5px] bg-[var(--bg-card)] overflow-hidden flex flex-col transition cursor-pointer ${
              focused === "simple"
                ? "border-[var(--accent)] ring-[3px] ring-[var(--accent-soft)]"
                : "border-[var(--border)] hover:border-[var(--accent)]"
            }`}
          >
            <div
              aria-hidden="true"
              className="h-[152px] bg-[var(--bg-canvas)] px-5 py-4 flex flex-col justify-center gap-2 border-b border-[var(--border)] transition-transform duration-150 group-hover:-translate-y-0.5"
            >
              <div
                className="h-[66px] rounded-[9px] border border-[var(--accent-border)] px-3 py-2.5 flex flex-col justify-between"
                style={{ background: "var(--hero-grad)" }}
              >
                <div className="flex flex-col gap-1.5">
                  <div className="h-[5px] w-[68%] rounded-full bg-[var(--border-strong)]" />
                  <div className="h-[5px] w-[44%] rounded-full bg-[var(--border-strong)] opacity-70" />
                </div>
                <div className="h-[9px] w-9 rounded-[4px] bg-[var(--accent)]" />
              </div>
              <div className="h-[24px] rounded-[6px] border border-[var(--border)] bg-[var(--bg-card)] px-2 flex items-center justify-between">
                <div className="h-[5px] w-[44%] rounded-full bg-[var(--border-strong)]" />
                <div className="h-[5px] w-6 rounded-full bg-[var(--border-strong)] opacity-55" />
              </div>
              <div className="flex items-center gap-1.5 pl-1">
                <span className="h-1 w-1 rounded-full bg-[var(--text-muted)] opacity-50" />
                <span className="h-1 w-1 rounded-full bg-[var(--text-muted)] opacity-50" />
                <span className="h-1 w-1 rounded-full bg-[var(--text-muted)] opacity-50" />
              </div>
            </div>
            <div className="p-4">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[15px] font-bold text-[var(--text-primary)]">
                  简洁模式
                </span>
                <span className="text-[10.5px] font-medium px-2 py-0.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)]">
                  开箱即用
                </span>
              </div>
              <p className="mt-1 text-[12px] leading-[18px] text-[var(--text-secondary)]">
                推荐 · 首选 Gemini，点一下自动配好并打开最合适的客户端
              </p>
            </div>
          </button>

          {/* Developer Mode Card */}
          <button
            type="button"
            data-testid="onboard-pick-developer"
            onMouseEnter={() => setFocused("developer")}
            onClick={() => onSelectMode("developer")}
            className={`group w-full text-left rounded-[14px] border-[1.5px] bg-[var(--bg-card)] overflow-hidden flex flex-col transition cursor-pointer ${
              focused === "developer"
                ? "border-[var(--accent)] ring-[3px] ring-[var(--accent-soft)]"
                : "border-[var(--border)] hover:border-[var(--accent)]"
            }`}
          >
            <div
              aria-hidden="true"
              className="h-[152px] bg-[var(--bg-canvas)] px-5 py-4 flex flex-col justify-center gap-2 border-b border-[var(--border)] transition-transform duration-150 group-hover:-translate-y-0.5"
            >
              <div className="h-[31px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 flex items-center justify-between gap-2">
                <span className="font-mono text-[9.5px] text-[var(--text-secondary)]">
                  › traex -p tako
                </span>
                <div className="h-[5px] w-7 rounded-full bg-[var(--accent)] opacity-70" />
              </div>
              <div className="h-[31px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 flex items-center gap-2">
                <div className="h-3.5 w-5 rounded-[3px] bg-[var(--accent-soft)] shrink-0" />
                <div className="flex-1 flex flex-col gap-1">
                  <div className="h-[5px] w-[70%] rounded-full bg-[var(--border-strong)]" />
                  <div className="h-[4px] w-[46%] rounded-full bg-[var(--border-strong)] opacity-70" />
                </div>
              </div>
              <div className="h-[31px] rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] px-2.5 flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  <span className="h-3 w-3 rounded-[4px] bg-[var(--bg-subtle)] border border-[var(--border)]" />
                  <span className="h-3 w-3 rounded-[4px] bg-[var(--bg-subtle)] border border-[var(--border)]" />
                  <span className="h-3 w-3 rounded-[4px] bg-[var(--bg-subtle)] border border-[var(--border)]" />
                </div>
                <div className="h-[5px] w-9 rounded-full bg-[var(--border-strong)] opacity-60" />
              </div>
            </div>
            <div className="p-4">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[15px] font-bold text-[var(--text-primary)]">
                  开发者模式
                </span>
                {detectedDevHints.length > 0 && (
                  <span className="text-[10.5px] font-medium px-2 py-0.5 rounded-full bg-[var(--success-soft)] text-[var(--success)]">
                    本机推荐
                  </span>
                )}
              </div>
              <p className="mt-1 text-[12px] leading-[18px] text-[var(--text-secondary)]">
                桌面端、TraeX CLI、IDE 插件、网站托管与扩展中心全功能管理
              </p>
            </div>
          </button>
        </div>

        <div className="text-center text-[12px] text-[var(--text-muted)]">
          点击卡片直接进入 · 不确定就选简洁模式（支持方向键与回车）
        </div>
      </div>
    </div>
  );
}
