import { MessageSquare, Wifi } from "lucide-react";
import type { SwitchController } from "./useSwitchController";

export function ShellStatusBar({ ctrl }: { ctrl: SwitchController }) {
  const { dashboard, uiMode } = ctrl;
  return (
    <footer
      data-ui-mode={uiMode}
      className="tako-statusbar shrink-0 border-t border-[var(--border)] bg-[var(--bg-card)]/80 flex items-center justify-between gap-3 text-[11.5px] text-[var(--text-secondary)] select-none"
    >
      <div className="flex items-center gap-2 min-w-0">
        {!ctrl.anyTakoMode ? (
          <span className="inline-flex items-center gap-1.5 text-[var(--text-muted)] truncate">
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--text-muted)] shrink-0" />
            <span className="truncate">本地网关待机</span>
          </span>
        ) : dashboard?.localGatewayHealthy ? (
          <span
            title={dashboard?.localGatewayUrl ?? "http://127.0.0.1:18419"}
            className="inline-flex items-center gap-1.5 text-[var(--text-muted)] min-w-0"
          >
            <span className="tako-live-dot" />
            <span className="truncate">本地加速网关</span>
            <span className="text-[var(--success)] font-medium shrink-0">· 运行中</span>
          </span>
        ) : (
          <button
            type="button"
            disabled={ctrl.fixingGateway}
            onClick={() => void ctrl.handleEnsureGateway()}
            className="inline-flex items-center gap-1.5 text-[var(--warning)] hover:underline cursor-pointer disabled:opacity-60 min-w-0"
          >
            <span className="h-1.5 w-1.5 rounded-full bg-[var(--warning)] shrink-0" />
            <span className="truncate">
              {ctrl.fixingGateway ? "正在修复网关..." : "本地网关未运行 · 点击修复"}
            </span>
          </button>
        )}
      </div>

      <div className="flex items-center gap-2.5 shrink-0 whitespace-nowrap">
        <button
          type="button"
          data-testid="statusbar-network-diag"
          onClick={() => ctrl.setShowNetworkDiagModal(true)}
          className="inline-flex items-center gap-1 text-[var(--text-muted)] hover:text-[var(--accent)] transition cursor-pointer"
        >
          <Wifi className="h-3 w-3" />
          <span>网络诊断</span>
        </button>
        <span className="h-3 w-px bg-[var(--border)]" />
        <button
          type="button"
          onClick={() => ctrl.handleOpenFeedbackModal("status_bar")}
          className="inline-flex items-center gap-1 text-[var(--text-muted)] hover:text-[var(--text-primary)] transition cursor-pointer"
        >
          <MessageSquare className="h-3 w-3" />
          <span>问题反馈</span>
        </button>
      </div>
    </footer>
  );
}
