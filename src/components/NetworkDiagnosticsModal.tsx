import { useEffect } from "react";
import { Wifi, X } from "lucide-react";
import type {
  ContextSync,
  NetworkDiagnosticsReport,
  NetworkRuntimeStatus,
  ProxyMode,
  SettingsPatch,
} from "../lib/api";
import { NetworkDiagnosticsCard } from "./NetworkDiagnosticsCard";

export interface NetworkDiagnosticsModalProps {
  open: boolean;
  onClose: () => void;
  proxyMode?: ProxyMode;
  bypassSystemProxy?: boolean;
  savingSettings: boolean;
  onSavePatch: (
    patch: SettingsPatch,
    note?: string,
  ) => Promise<ContextSync | undefined>;
  onRunDiagnostics?: () => Promise<NetworkDiagnosticsReport>;
  onLoadRuntimeStatus?: () => Promise<NetworkRuntimeStatus>;
}

export function NetworkDiagnosticsModal({
  open,
  onClose,
  proxyMode,
  bypassSystemProxy,
  savingSettings,
  onSavePatch,
  onRunDiagnostics,
  onLoadRuntimeStatus,
}: NetworkDiagnosticsModalProps) {
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="一键网络诊断与代理择优"
      data-testid="network-diag-modal"
      className="fixed inset-0 z-50 flex items-center justify-center p-4 bg-[var(--backdrop)] backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="w-full max-w-[700px] max-h-[calc(100vh-40px)] flex flex-col rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden">
        <div className="px-4 py-3 border-b border-[var(--border)] flex items-center justify-between gap-2 shrink-0">
          <div className="flex items-center gap-2 min-w-0">
            <Wifi className="h-4 w-4 text-[var(--accent)] shrink-0" />
            <h2 className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
              一键网络诊断与代理择优
            </h2>
          </div>
          <button
            type="button"
            aria-label="关闭网络诊断"
            data-testid="network-diag-modal-close"
            onClick={onClose}
            className="h-7 w-7 rounded-[7px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer shrink-0"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>

        <div className="p-4 overflow-y-auto">
          <NetworkDiagnosticsCard
            proxyMode={proxyMode}
            bypassSystemProxy={bypassSystemProxy}
            savingSettings={savingSettings}
            onSavePatch={onSavePatch}
            autoRun
            compactHeader
            onRunDiagnostics={onRunDiagnostics}
            onLoadRuntimeStatus={onLoadRuntimeStatus}
          />
        </div>
      </div>
    </div>
  );
}
