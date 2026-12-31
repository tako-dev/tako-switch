import { AlertCircle, X } from "lucide-react";
import packageJson from "../package.json";
import { api, displayErrorText } from "./lib/api";
import {
  AnnouncementBanner,
  announcementReadKey,
} from "./components/AnnouncementCenter";
import { InviteWelcomeStrip } from "./components/InviteWelcomeStrip";
import { TopHeaderBar } from "./components/TopHeaderBar";
import { isPrimaryTabRoute } from "./components/UiPrimitives";
import { WindowResizeHandles } from "./components/WindowChrome";
import { PrimaryNavBar } from "./shell/PrimaryNavBar";
import { RouteViewport } from "./shell/RouteViewport";
import { ShellOverlays, ShellStatusBar } from "./shell/ShellOverlays";
import { useSwitchController } from "./shell/useSwitchController";

export default function App() {
  const ctrl = useSwitchController();
  const { activeRoute, dashboard, uiMode } = ctrl;

  return (
    <div className="h-screen w-full flex flex-col app-surface overflow-hidden">
      <WindowResizeHandles
        enabled={ctrl.isWindows && !ctrl.nativeWindow.isMaximized}
        onStartResize={ctrl.nativeWindow.startResize}
      />

      <TopHeaderBar
        isMac={ctrl.isMac}
        isWindows={ctrl.isWindows}
        scrolled={ctrl.headerScrolled}
        windowFocused={ctrl.nativeWindow.isFocused}
        isMaximized={ctrl.nativeWindow.isMaximized}
        appVersion={dashboard?.appVersion ?? packageJson.version}
        activeRoute={activeRoute}
        uiMode={uiMode}
        onChangeUiMode={(mode) => ctrl.handleChangeUiMode(mode)}
        onReopenModeGuide={() => ctrl.setShowModeGuide(true)}
        account={dashboard?.account}
        growthSummary={ctrl.growthSummary}
        isDark={ctrl.isDark}
        hasPendingUpdates={ctrl.hasPendingUpdates}
        refreshing={ctrl.refreshing}
        checkingUpdates={ctrl.checkingUpdates}
        loggingIn={ctrl.loggingIn}
        switchingKeyId={ctrl.switchingKeyId}
        unreadAnnouncements={ctrl.unreadAnnouncements.length}
        onOpenAnnouncements={() => ctrl.setShowAnnouncementDrawer(true)}
        onGoHome={() => ctrl.navigate("overview")}
        onOpenGrowth={() => {
          ctrl.setGrowthAutoOpenPoster(false);
          ctrl.navigate("growth");
        }}
        onToggleTheme={ctrl.toggleThemeQuick}
        onRefresh={() => void ctrl.handleRefresh()}
        onOAuthLogin={() => void ctrl.handleOAuthLogin()}
        onOpenRegister={() => ctrl.setShowRegisterModal(true)}
        onOpenKeyModal={ctrl.handleOpenKeyModal}
        onSwitchKey={(keyId) => void ctrl.handleSwitchSavedKey(keyId)}
        onRemoveKey={ctrl.handleRequestRemoveSavedKey}
        onLogout={() => void ctrl.handleLogout()}
        onOpenGeneralSettings={() => ctrl.navigate("general")}
        onMinimizeWindow={ctrl.nativeWindow.minimize}
        onToggleMaximizeWindow={ctrl.nativeWindow.toggleMaximize}
        onCloseWindow={ctrl.nativeWindow.close}
        onTitleBarContextMenu={() => {
          void api.showWindowSystemMenu().catch(() => {});
        }}
      />

      {isPrimaryTabRoute(activeRoute) && (
        <PrimaryNavBar
          activeRoute={activeRoute}
          onSelectTab={(tab) => ctrl.navigate(tab)}
          onOpenDoctorDrawer={ctrl.openDoctorDrawer}
        />
      )}

      <main
        ref={ctrl.mainScrollRef}
        onScroll={(e) => {
          const nextScrolled = e.currentTarget.scrollTop > 4;
          if (nextScrolled !== ctrl.headerScrolled) ctrl.setHeaderScrolled(nextScrolled);
        }}
        className={
          activeRoute === "model-square"
            ? "flex-1 min-h-0 overflow-hidden relative flex flex-col"
            : "flex-1 min-h-0 overflow-y-auto subtle-scroll relative"
        }
      >
        {ctrl.errorMsg && (
          <div className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-3">
            <div
              className="rounded-[10px] border px-3.5 py-2 text-[12px] flex items-center justify-between gap-2"
              style={{
                backgroundColor: "var(--danger-soft)",
                borderColor: "rgba(201, 76, 76, 0.25)",
                color: "var(--danger)",
              }}
            >
              <div className="flex items-center gap-2 min-w-0">
                <AlertCircle className="h-4 w-4 shrink-0" />
                <span className="break-words">{displayErrorText(ctrl.errorMsg)}</span>
              </div>
              <div className="flex items-center gap-1.5 shrink-0">
                {ctrl.loginFallbackUrl && (
                  <button
                    type="button"
                    data-testid="copy-login-link"
                    onClick={() => {
                      void navigator.clipboard.writeText(ctrl.loginFallbackUrl!).then(() => {
                        ctrl.setLoginLinkCopied(true);
                      });
                    }}
                    className="rounded-md border px-2 py-1 text-[11px] font-medium cursor-pointer"
                    style={{ borderColor: "rgba(201, 76, 76, 0.35)" }}
                  >
                    {ctrl.loginLinkCopied ? "已复制" : "复制登录链接"}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => {
                    ctrl.setErrorMsg(null);
                    ctrl.setLoginFallbackUrl(null);
                  }}
                  className="p-0.5 rounded hover:bg-black/5 cursor-pointer shrink-0"
                  aria-label="关闭错误提示"
                >
                  <X className="h-3.5 w-3.5" />
                </button>
              </div>
            </div>
          </div>
        )}

        {activeRoute === "overview" && dashboard && (
          <InviteWelcomeStrip
            loggedIn={Boolean(dashboard.account.loggedIn)}
            loggingIn={ctrl.loggingIn}
            referral={ctrl.growthSummary?.referral ?? null}
            onOAuthLogin={() => void ctrl.handleOAuthLogin()}
            onOpenRegister={() => ctrl.setShowRegisterModal(true)}
            onBound={(updated) => {
              ctrl.setGrowthSummary(updated);
              void ctrl.handleRefresh();
            }}
            onToast={ctrl.showTransientNote}
          />
        )}

        <div
          key={activeRoute}
          className={
            activeRoute === "model-square"
              ? "tako-view-enter w-full flex-1 min-h-0 flex flex-col overflow-hidden"
              : "tako-view-enter w-full"
          }
        >
          {activeRoute === "overview" && ctrl.bannerAnnouncement && (
            <div className="w-full max-w-[var(--density-page-max-w)] mx-auto px-[var(--density-page-px)] pt-[var(--density-page-py)]">
              <AnnouncementBanner
                announcement={ctrl.bannerAnnouncement}
                onOpen={() => {
                  ctrl.setAnnouncementDetail(ctrl.bannerAnnouncement);
                  void ctrl.markAnnouncementsRead([announcementReadKey(ctrl.bannerAnnouncement!)]);
                }}
                onDismiss={() => {
                  const key = announcementReadKey(ctrl.bannerAnnouncement!);
                  ctrl.setDismissedBannerIds((prev) => new Set(prev).add(key));
                  void ctrl.markAnnouncementsRead([key]);
                }}
              />
            </div>
          )}

          <RouteViewport ctrl={ctrl} />
        </div>
      </main>

      <ShellStatusBar ctrl={ctrl} />
      <ShellOverlays ctrl={ctrl} />
    </div>
  );
}
