import { Blocks, Rocket, Sparkles, Wallet } from "lucide-react";
import { TakoBrandMark } from "../components/BrandIcons";
import type { NavRoute } from "../components/UiPrimitives";
import type { DoctorDrawerTab } from "../sdk/hostSdk";

export interface PrimaryNavBarProps {
  activeRoute: NavRoute;
  onSelectTab: (route: "overview" | "plans" | "modules") => void;
  onOpenDoctorDrawer: (tab?: DoctorDrawerTab) => void;
}

const PRIMARY_TABS: ReadonlyArray<{
  route: "overview" | "plans" | "modules";
  testId: string;
  label: string;
  Icon: typeof Rocket;
}> = [
  { route: "overview", testId: "primary-tab-clients", label: "启动台", Icon: Rocket },
  { route: "plans", testId: "primary-tab-plans", label: "账号与用量", Icon: Wallet },
  { route: "modules", testId: "primary-tab-modules", label: "扩展功能", Icon: Blocks },
];

export function PrimaryNavBar({
  activeRoute,
  onSelectTab,
  onOpenDoctorDrawer,
}: PrimaryNavBarProps) {
  return (
    <nav
      aria-label="主导航"
      className="shrink-0 w-full border-b border-[var(--border)] bg-[var(--bg-canvas)]/90 select-none overflow-x-hidden"
    >
      <div className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] h-[38px] flex items-center justify-between gap-2 min-w-0">
        <div
          data-testid="primary-nav-tabs"
          role="tablist"
          aria-label="主工作台标签"
          className="tako-tab-seg min-w-0"
        >
          {PRIMARY_TABS.map(({ route, testId, label, Icon }) => {
            const active = activeRoute === route;
            return (
              <button
                key={route}
                type="button"
                role="tab"
                aria-selected={active}
                data-testid={testId}
                data-active={active ? "true" : "false"}
                data-tone={active ? "accent" : undefined}
                onClick={() => onSelectTab(route)}
                className="tako-tab-seg-btn"
              >
                <Icon className="h-3.5 w-3.5 shrink-0" />
                <span>{label}</span>
              </button>
            );
          })}
        </div>

        <button
          type="button"
          data-testid="open-doctor-drawer-btn"
          onClick={() => onOpenDoctorDrawer("client-doctor")}
          title="直接对话排障、自动修复软件或一句话配好第三方密钥"
          className="tako-btn-press h-[28px] px-2.5 rounded-[8px] border border-[var(--accent-border)] bg-[var(--accent-soft)] hover:brightness-95 text-[11.5px] font-semibold text-[var(--accent)] inline-flex items-center gap-1.5 cursor-pointer shrink-0 whitespace-nowrap"
        >
          <TakoBrandMark className="h-4 w-4 rounded-[4px] shrink-0" />
          <Sparkles className="h-3 w-3 shrink-0" />
          <span>智能助手</span>
        </button>
      </div>
    </nav>
  );
}
