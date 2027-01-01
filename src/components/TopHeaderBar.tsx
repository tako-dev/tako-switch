import { isTauri } from "@tauri-apps/api/core";
import { ArrowLeft, Moon, Sparkles, Sun } from "lucide-react";
import type {
  AccountStatus,
  GrowthSnapshot,
  UiMode,
} from "../lib/api";
import { isEnterpriseAccount } from "../lib/growth";
import type { DoctorDrawerTab } from "../sdk/hostSdk";
import { AnnouncementBell } from "./AnnouncementCenter";
import { TakoBrandMark } from "./BrandIcons";
import { AccountKeyPopover } from "./header/AccountKeyPopover";
import { GearSettingsPopover } from "./header/GearSettingsPopover";
import {
  APP_DISPLAY_NAMES,
  CLI_TOOL_DISPLAY_NAMES,
  extractCliToolId,
  isCliDetailRoute,
  isPrimaryTabRoute,
  type NavRoute,
  type PrimaryTabRoute,
} from "./UiPrimitives";
import { WindowsCaptionControls } from "./WindowChrome";

interface TopHeaderBarProps {
  isMac: boolean;
  isWindows: boolean;
  scrolled: boolean;
  windowFocused?: boolean;
  isMaximized?: boolean;
  appVersion: string;
  activeRoute: NavRoute;
  uiMode: UiMode;
  onChangeUiMode: (mode: UiMode) => void;
  onSelectPrimaryTab?: (tab: PrimaryTabRoute) => void;
  onOpenDoctorDrawer?: (tab?: DoctorDrawerTab) => void;
  onReopenModeGuide?: () => void;
  account?: AccountStatus;
  growthSummary?: GrowthSnapshot | null;
  isDark: boolean;
  hasPendingUpdates: boolean;
  refreshing: boolean;
  checkingUpdates: boolean;
  loggingIn: boolean;
  switchingKeyId: string | null;
  unreadAnnouncements?: number;
  onOpenAnnouncements?: () => void;
  onGoHome: () => void;
  onOpenGrowth: () => void;
  onToggleTheme: () => void;
  onRefresh: () => void;
  onOAuthLogin: () => void;
  onOpenRegister?: () => void;
  onOpenKeyModal: () => void;
  onSwitchKey: (keyId: string) => void;
  onRemoveKey: (keyId: string) => void;
  onLogout: () => void;
  onOpenGeneralSettings: () => void;
  onMinimizeWindow?: () => void;
  onToggleMaximizeWindow?: () => void;
  onCloseWindow?: () => void;
  onTitleBarContextMenu?: () => void;
}

const PRIMARY_NAV_ITEMS: ReadonlyArray<{
  route: PrimaryTabRoute;
  testId: string;
  label: string;
}> = [
  { route: "overview", testId: "primary-tab-clients", label: "启动台" },
  { route: "plans", testId: "primary-tab-plans", label: "算力与密钥" },
  { route: "usage", testId: "primary-tab-usage", label: "用量" },
  { route: "modules", testId: "primary-tab-modules", label: "扩展" },
];

function subpageTitle(route: NavRoute, isEnterprise = false): string {
  if (route === "general") return "偏好设置";
  if (route === "remote") return "手机远程协同";
  if (route === "mcp") return "MCP 能力中心";
  if (route === "webpage") return "网站托管";
  if (route === "extensions") return "通用扩展中心";
  if (route === "growth") return isEnterprise ? "当前密钥用量" : "用量与邀请";
  if (route === "ide-plugins") return "IDE 插件管理";
  if (route === "model-square") return "模型广场";
  if (route === "cloud-seats") return "云端坐席";
  if (route === "plans") return "算力与密钥";
  if (route === "usage") return "用量";
  if (route === "modules") return "扩展";
  if (route === "overview") return "启动台";
  if (isCliDetailRoute(route)) {
    const cliId = extractCliToolId(route);
    return cliId ? `${CLI_TOOL_DISPLAY_NAMES[cliId]} 配置` : "终端 CLI 配置";
  }
  return `${APP_DISPLAY_NAMES[route]} 设置`;
}

function isInteractiveTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return Boolean(
    target.closest(
      'button, a, input, select, textarea, [role="button"], [data-tauri-drag-region="false"]',
    ),
  );
}

export function TopHeaderBar({
  isMac,
  isWindows,
  scrolled,
  windowFocused = true,
  isMaximized = false,
  appVersion: _appVersion,
  activeRoute,
  uiMode,
  onChangeUiMode,
  onSelectPrimaryTab,
  onOpenDoctorDrawer,
  account,
  growthSummary,
  isDark,
  refreshing,
  checkingUpdates,
  loggingIn,
  switchingKeyId,
  unreadAnnouncements = 0,
  onOpenAnnouncements,
  onGoHome,
  onOpenGrowth,
  onToggleTheme,
  onRefresh,
  onOAuthLogin,
  onOpenRegister,
  onOpenKeyModal,
  onSwitchKey,
  onRemoveKey,
  onLogout,
  onOpenGeneralSettings,
  onMinimizeWindow,
  onToggleMaximizeWindow,
  onCloseWindow,
  onTitleBarContextMenu,
}: TopHeaderBarProps) {
  const isEnterprise = isEnterpriseAccount(account, growthSummary);
  const isSubpage = !isPrimaryTabRoute(activeRoute);
  const showCenterTabs = !isSubpage && uiMode === "developer" && Boolean(onSelectPrimaryTab);

  const useMacTrafficLightsSpace = isMac && isTauri();
  const paddingClass = useMacTrafficLightsSpace
    ? "tako-titlebar-mac pl-[82px] pr-[var(--density-page-px)]"
    : isWindows
      ? "pl-[var(--density-page-px)] pr-0"
      : "px-[var(--density-page-px)]";

  const handleContextMenu = (e: React.MouseEvent<HTMLElement>) => {
    if (!isWindows || !onTitleBarContextMenu) return;
    if (isInteractiveTarget(e.target)) return;
    e.preventDefault();
    onTitleBarContextMenu();
  };

  return (
    <header
      data-tauri-drag-region
      onContextMenu={handleContextMenu}
      className={`tako-titlebar ${paddingClass} ${
        scrolled ? "tako-titlebar-scrolled" : "tako-titlebar-merged"
      } shrink-0 ${
        showCenterTabs
          ? "flex items-center justify-between min-[820px]:grid min-[820px]:grid-cols-[minmax(max-content,1fr)_auto_minmax(max-content,1fr)] min-[820px]:items-center"
          : "flex items-center justify-between"
      } gap-1.5 min-[860px]:gap-3 select-none z-20`}
    >
      {/* 1. Left: Pure Brand Lockup (Option A: zero mode pill clutter!) or Subpage Back */}
      <div
        data-tauri-drag-region="deep"
        className={`flex items-center gap-2 ${
          isSubpage ? "flex-1 min-w-0 max-w-[56%]" : "shrink-0 justify-self-start"
        } transition-opacity ${!windowFocused ? "opacity-80" : ""}`}
      >
        {isSubpage ? (
          <>
            <button
              type="button"
              data-testid="topbar-back-home"
              data-tauri-drag-region="false"
              onClick={onGoHome}
              title="返回首页 (Esc)"
              aria-label="返回首页"
              className="h-7 px-2 min-[780px]:px-2.5 -ml-1 rounded-[8px] border border-[var(--border-strong)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-primary)] text-[12px] font-semibold inline-flex items-center gap-1 transition cursor-pointer shrink-0 shadow-[var(--shadow-card)] whitespace-nowrap"
            >
              <ArrowLeft className="h-3.5 w-3.5 text-[var(--text-primary)] shrink-0" />
              <span>
                <span className="hidden min-[780px]:inline">返回</span>首页
              </span>
            </button>
            <span className="text-[var(--border-strong)] shrink-0">/</span>
            <span
              data-testid="topbar-subpage-title"
              className="text-[13px] font-semibold tracking-[-0.015em] text-[var(--text-primary)] truncate min-w-0"
            >
              {subpageTitle(activeRoute, isEnterprise)}
            </span>
          </>
        ) : (
          <>
            <div className="pointer-events-none shrink-0 flex items-center">
              <TakoBrandMark className="h-[24px] w-[24px]" />
            </div>
            <span
              data-testid="topbar-brand-title"
              className="hidden min-[800px]:inline text-[14px] font-bold tracking-[-0.015em] text-[var(--text-primary)] whitespace-nowrap shrink-0"
            >
              Tako Switch
            </span>
          </>
        )}
      </div>

      {/* 2. Center: True Window-Centered 4-Tab Segmented Nav (Full View only; hidden in Simple View) */}
      <div
        data-tauri-drag-region
        className={`${
          showCenterTabs ? "flex-1 min-[820px]:flex-none justify-self-center" : "flex-1"
        } h-full min-w-[4px] flex items-center justify-center`}
      >
        {showCenterTabs && (
          <nav
            aria-label="主导航"
            data-tauri-drag-region="false"
            data-testid="primary-nav-tabs"
            role="tablist"
            className="tako-tab-seg"
          >
            {PRIMARY_NAV_ITEMS.map(({ route, testId, label }) => {
              const active = activeRoute === route;
              return (
                <button
                  key={route}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  data-testid={testId}
                  data-active={active ? "true" : "false"}
                  onClick={() => onSelectPrimaryTab?.(route)}
                  className="tako-tab-seg-btn px-2.5 min-[880px]:px-3.5"
                >
                  {label}
                </button>
              );
            })}
          </nav>
        )}
      </div>

      {/* 3. Right: Smart Assistant + Account Capsule + Theme + Gear Popover (Option A) */}
      <div
        className={`flex items-center justify-end h-full shrink-0 ${
          showCenterTabs
            ? "ml-auto min-w-0 min-[820px]:ml-0 min-[820px]:min-w-max justify-self-end"
            : "ml-auto min-w-0"
        }`}
      >
        <div
          data-tauri-drag-region="false"
          className={`flex items-center gap-1 min-[840px]:gap-1.5 min-w-0 min-[820px]:min-w-max ${
            isWindows ? "pr-1 min-[840px]:pr-1.5" : ""
          }`}
        >
          {onOpenDoctorDrawer && (
            <button
              type="button"
              data-testid="open-doctor-drawer-btn"
              onClick={() => onOpenDoctorDrawer("client-doctor")}
              title="智能助手：直接对话排障或一句话配好第三方密钥"
              className="tako-btn-press h-7 w-7 min-[1040px]:w-auto min-[1040px]:px-2 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center gap-1.5 cursor-pointer shrink-0 whitespace-nowrap shadow-[var(--shadow-card)]"
            >
              <Sparkles className="h-3.5 w-3.5 text-[var(--accent)] shrink-0" />
              <span className="hidden min-[1040px]:inline">助手</span>
            </button>
          )}

          <AccountKeyPopover
            isWindows={isWindows}
            account={account}
            growthSummary={growthSummary}
            loggingIn={loggingIn}
            switchingKeyId={switchingKeyId}
            onOpenGrowth={onOpenGrowth}
            onOAuthLogin={onOAuthLogin}
            onOpenRegister={onOpenRegister}
            onOpenKeyModal={onOpenKeyModal}
            onSwitchKey={onSwitchKey}
            onRemoveKey={onRemoveKey}
            onLogout={onLogout}
            onOpenGeneralSettings={onOpenGeneralSettings}
          />

          {onOpenAnnouncements && (
            <AnnouncementBell
              unreadCount={unreadAnnouncements}
              onClick={onOpenAnnouncements}
            />
          )}

          <button
            type="button"
            data-testid="topbar-theme-toggle"
            onClick={onToggleTheme}
            title={isDark ? "切换浅色模式" : "切换深色模式"}
            aria-label={isDark ? "切换浅色模式" : "切换深色模式"}
            className="group tako-btn-press h-7 w-7 shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center justify-center cursor-pointer"
          >
            {isDark ? (
              <Sun className="h-3.5 w-3.5 transition-transform duration-300 group-hover:rotate-45" />
            ) : (
              <Moon className="h-3.5 w-3.5 transition-transform duration-300 group-hover:-rotate-12" />
            )}
          </button>

          <GearSettingsPopover
            activeRoute={activeRoute}
            uiMode={uiMode}
            isDark={isDark}
            refreshing={refreshing}
            checkingUpdates={checkingUpdates}
            onChangeUiMode={onChangeUiMode}
            onToggleTheme={onToggleTheme}
            onRefresh={onRefresh}
            onGoHome={onGoHome}
            onOpenGeneralSettings={onOpenGeneralSettings}
          />
        </div>

        {isWindows && onMinimizeWindow && onToggleMaximizeWindow && onCloseWindow && (
          <>
            <span aria-hidden="true" className="h-4 w-px bg-[var(--border)] shrink-0 ml-0.5" />
            <WindowsCaptionControls
              isMaximized={isMaximized}
              isFocused={windowFocused}
              onMinimize={onMinimizeWindow}
              onToggleMaximize={onToggleMaximizeWindow}
              onClose={onCloseWindow}
            />
          </>
        )}
      </div>
    </header>
  );
}
