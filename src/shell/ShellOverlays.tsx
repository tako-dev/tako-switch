import { Suspense } from "react";
import { ExternalLink, FileText, Globe, Trash2, X } from "lucide-react";
import { api, TAKO_RELEASES_URL } from "../lib/api";
import { CHANGELOG_RELEASES } from "../lib/changelog";
import {
  AnnouncementDetailModal,
  AnnouncementDrawer,
  AnnouncementPopupModal,
  announcementReadKey,
} from "../components/AnnouncementCenter";
import { ClientRestartConfirm } from "../components/ClientSettingsPanel";
import { ModeOnboardingModal } from "../components/ModeOnboardingModal";
import { RegisterModal } from "../components/RegisterModal";
import { UiPatchPermissionModal } from "../components/UiPatchPermissionModal";
import { APP_DISPLAY_NAMES } from "../components/UiPrimitives";
import { HostSdkProvider } from "../sdk/hostSdk";
import {
  DoctorHarnessDrawer,
  FeedbackModal,
  ModelPickerModal,
  NetworkDiagnosticsModal,
} from "./lazyPanels";
import type { SwitchController } from "./useSwitchController";

export { ShellStatusBar } from "./ShellStatusBar";

export function ShellOverlays({ ctrl }: { ctrl: SwitchController }) {
  const { dashboard, pendingRemoveKey } = ctrl;
  return (
    <>
      {ctrl.shouldShowModeGuide && (
        <ModeOnboardingModal
          initialMode={ctrl.uiMode}
          detectedDevHints={ctrl.detectedDevHints}
          onSelectMode={(mode) =>
            ctrl.handleChangeUiMode(mode, mode === "simple" ? "已进入简洁模式" : "已进入开发者模式")
          }
          onDismiss={ctrl.handleDismissModeGuide}
        />
      )}

      {ctrl.statusNote && (
        <div className="fixed inset-x-0 bottom-5 z-40 flex justify-center px-4 pointer-events-none">
          <div
            role="status"
            className="toast-enter max-w-full px-3.5 py-2 rounded-full bg-[var(--btn-dark-bg)] text-[var(--btn-dark-fg)] text-[12px] font-medium shadow-lg text-center"
          >
            {ctrl.statusNote}
          </div>
        </div>
      )}

      {ctrl.showNetworkDiagModal && (
        <Suspense fallback={null}>
          <NetworkDiagnosticsModal
            open={ctrl.showNetworkDiagModal}
            onClose={() => ctrl.setShowNetworkDiagModal(false)}
            proxyMode={dashboard?.state.proxyMode}
            bypassSystemProxy={dashboard?.state.bypassSystemProxy}
            savingSettings={ctrl.savingSettings || !dashboard}
            onSavePatch={ctrl.handleSaveSettingsPatch}
          />
        </Suspense>
      )}

      {ctrl.showRegisterModal && (
        <RegisterModal
          baseUrl={dashboard?.state.baseUrl}
          onClose={() => ctrl.setShowRegisterModal(false)}
          onRegistered={async () => {
            await ctrl.loadDashboard(true);
            ctrl.showTransientNote("注册成功，已自动登录");
          }}
          onToast={ctrl.showTransientNote}
        />
      )}

      {ctrl.showKeyModal && (
        <div className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4" onClick={() => ctrl.setShowKeyModal(false)}>
          <form
            onSubmit={ctrl.handleKeyLogin}
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-[404px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5"
          >
            <div className="flex items-center justify-between">
              <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
                {dashboard?.account.loggedIn ? "添加 Tako API Key" : "手动填入 Tako API Key"}
              </h3>
              <button type="button" aria-label="关闭弹窗" onClick={() => ctrl.setShowKeyModal(false)} className="p-1 rounded-md text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer">
                <X className="h-4 w-4" />
              </button>
            </div>
            <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">
              粘贴 Tako API Key（如 <code className="font-mono">cr_...</code> 或 <code className="font-mono">sk-...</code>），验证后自动识别「账号名 - 密钥名」并保存到本地列表。
            </p>
            <div className="flex flex-col gap-2.5">
              <label className="flex flex-col gap-1">
                <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">API Key</span>
                <input type="password" autoFocus value={ctrl.apiKeyInput} onChange={(e) => ctrl.setApiKeyInput(e.target.value)} placeholder="cr_... 或 sk-..." className="h-9 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]" />
              </label>
              <label className="flex flex-col gap-1">
                <span className="text-[11.5px] font-medium text-[var(--text-secondary)]">本地备注标签 <span className="font-normal text-[var(--text-muted)]">（可选）</span></span>
                <input type="text" maxLength={40} value={ctrl.apiKeyAliasInput} onChange={(e) => ctrl.setApiKeyAliasInput(e.target.value)} placeholder="例如：主力 / 备用 / 测试" className="h-9 px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[12.5px] text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]" />
              </label>
              {dashboard?.account.loggedIn && (
                <label className="inline-flex items-center gap-2 text-[12px] text-[var(--text-secondary)] cursor-pointer select-none pt-0.5">
                  <input type="checkbox" checked={ctrl.activateNewKey} onChange={(e) => ctrl.setActivateNewKey(e.target.checked)} className="h-3.5 w-3.5 rounded accent-[var(--accent)] cursor-pointer" />
                  <span>添加后立即切换到此密钥</span>
                </label>
              )}
            </div>
            <div className="flex items-center justify-between gap-2 pt-1">
              {dashboard?.account.accountMode !== "enterprise" && dashboard?.account.referralEnabled !== false && (
                <button
                  type="button"
                  onClick={() => {
                    const raw = (dashboard?.account.baseUrl || dashboard?.state.baseUrl || "https://tako.shiroha.tech").trim().replace(/\/+$/, "");
                    void api.openUrl(`${raw.endsWith("/v1") ? raw.slice(0, -3) : raw}/keys`);
                  }}
                  className="inline-flex items-center gap-1 text-[11.5px] text-[var(--text-muted)] hover:text-[var(--accent)] cursor-pointer"
                >
                  <ExternalLink className="h-3 w-3" /><span>去平台管理密钥</span>
                </button>
              )}
              <div className="flex items-center gap-2 ml-auto">
                <button type="button" onClick={() => ctrl.setShowKeyModal(false)} className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer">取消</button>
                <button type="submit" disabled={ctrl.loggingIn || !ctrl.apiKeyInput.trim()} className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50">
                  {ctrl.loggingIn ? "验证中..." : dashboard?.account.loggedIn ? (ctrl.activateNewKey ? "验证并切换" : "验证并添加") : "验证并登录"}
                </button>
              </div>
            </div>
          </form>
        </div>
      )}

      {ctrl.agyRecoveryStart !== null && (
        <ClientRestartConfirm
          title="重启 Antigravity 以重新加载模型？"
          body="没有检测到本次启动成功加载 Tako 模型目录。重启会中断当前会话，请先保存工作。"
          steps={["先检查本地网关和模型目录，检查失败时不退出。", "检查通过后重新启动 Antigravity。"]}
          confirmLabel="检查并重启"
          busy={Boolean(ctrl.busyApps.antigravity)}
          onCancel={() => ctrl.setAgyRecoveryStart(null)}
          onConfirm={() => {
            const since = ctrl.agyRecoveryStart;
            ctrl.setAgyRecoveryStart(null);
            if (since !== null) void ctrl.handleLaunchApp("antigravity", since);
          }}
        />
      )}

      {pendingRemoveKey && (
        <div className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4" onClick={() => { if (ctrl.switchingKeyId !== pendingRemoveKey.id) ctrl.setPendingRemoveKey(null); }}>
          <div role="dialog" aria-modal="true" aria-labelledby="remove-key-modal-title" onClick={(e) => e.stopPropagation()} className="w-full max-w-[392px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <span className="h-7 w-7 rounded-[8px] bg-[var(--danger-soft)] text-[var(--danger)] inline-flex items-center justify-center shrink-0"><Trash2 className="h-3.5 w-3.5" /></span>
                <h3 id="remove-key-modal-title" className="text-[14px] font-semibold text-[var(--text-primary)]">确认移除本地密钥？</h3>
              </div>
              <button type="button" aria-label="关闭弹窗" disabled={ctrl.switchingKeyId === pendingRemoveKey.id} onClick={() => ctrl.setPendingRemoveKey(null)} className="p-1 rounded-md text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer disabled:opacity-40"><X className="h-4 w-4" /></button>
            </div>
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] px-3 py-2.5 flex flex-col gap-1">
              <div className="text-[12.5px] font-semibold text-[var(--text-primary)] break-all">{pendingRemoveKey.displayLabel}</div>
              <div className="text-[11px] font-mono text-[var(--text-muted)]">{pendingRemoveKey.maskedKey}</div>
            </div>
            <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">仅从本机列表中移除记录，不会删除或停用 Tako 平台上的密钥，之后仍可随时重新添加。</p>
            <div className="flex items-center justify-end gap-2 pt-1">
              <button type="button" disabled={ctrl.switchingKeyId === pendingRemoveKey.id} onClick={() => ctrl.setPendingRemoveKey(null)} className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-secondary)] cursor-pointer">取消</button>
              <button type="button" data-testid="confirm-remove-key-btn" disabled={ctrl.switchingKeyId === pendingRemoveKey.id} onClick={() => void ctrl.handleConfirmRemoveSavedKey()} className="h-8 px-3.5 rounded-[8px] bg-[var(--danger)] text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50">
                {ctrl.switchingKeyId === pendingRemoveKey.id ? "移除中..." : "确认移除"}
              </button>
            </div>
          </div>
        </div>
      )}

      {ctrl.showChangelogModal && (
        <div className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4" onClick={() => ctrl.setShowChangelogModal(false)}>
          <div className="w-full max-w-[520px] max-h-[82vh] flex flex-col rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] overflow-hidden" onClick={(e) => e.stopPropagation()}>
            <div className="px-5 py-3.5 border-b border-[var(--border)] flex items-center justify-between gap-2 shrink-0">
              <div className="flex items-center gap-2">
                <FileText className="h-4 w-4 text-[var(--accent)]" />
                <h2 className="text-[14px] font-semibold text-[var(--text-primary)]">更新日志</h2>
                {dashboard?.appVersion && <span className="tabular-nums text-[11px] px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[var(--text-secondary)]">当前 v{dashboard.appVersion}</span>}
              </div>
              <button type="button" aria-label="关闭更新日志" onClick={() => ctrl.setShowChangelogModal(false)} className="p-1 rounded-md text-[var(--text-muted)] hover:bg-[var(--bg-subtle)] cursor-pointer"><X className="h-4 w-4" /></button>
            </div>
            <div className="flex-1 overflow-y-auto subtle-scroll px-5 py-4 flex flex-col gap-3.5">
              {ctrl.selfUpdate && !CHANGELOG_RELEASES.some((rel) => rel.version === ctrl.selfUpdate?.version) && (
                <div className="rounded-[12px] border border-[var(--accent-border)] bg-[var(--accent-soft)]/70 p-3.5 flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[13px] font-semibold text-[var(--accent)] tabular-nums">v{ctrl.selfUpdate.version}</span>
                    {ctrl.selfUpdateStatus !== "downloading" && ctrl.selfUpdateStatus !== "installing" && (
                      <button type="button" onClick={() => { ctrl.setShowChangelogModal(false); void ctrl.handleInstallSelfUpdate(); }} className="h-6 px-2.5 rounded-md bg-[var(--accent)] text-white text-[11px] font-medium cursor-pointer">立即更新</button>
                    )}
                  </div>
                  <ul className="space-y-1 text-[12px] text-[var(--text-primary)]">
                    {(ctrl.selfUpdateNoteLines.length > 0 ? ctrl.selfUpdateNoteLines : ["包含稳定性与体验优化。"]).map((l, i) => <li key={i}>• {l}</li>)}
                  </ul>
                </div>
              )}
              {CHANGELOG_RELEASES.map((release) => (
                <div key={release.version} className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-subtle)]/45 p-3.5 flex flex-col gap-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[13px] font-semibold text-[var(--text-primary)] tabular-nums">v{release.version}</span>
                    {release.date && <span className="text-[11px] text-[var(--text-muted)] tabular-nums">{release.date}</span>}
                  </div>
                  <ul className="space-y-1 text-[12px] text-[var(--text-secondary)]">
                    {release.items.map((item, idx) => <li key={idx}>• {item}</li>)}
                  </ul>
                </div>
              ))}
            </div>
            <div className="px-5 py-3 border-t border-[var(--border)] flex items-center justify-between">
              <button type="button" onClick={() => void api.openUrl(TAKO_RELEASES_URL)} className="inline-flex items-center gap-1.5 text-[12px] text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"><ExternalLink className="h-3.5 w-3.5" /><span>GitHub Releases</span></button>
              <button type="button" onClick={() => ctrl.setShowChangelogModal(false)} className="h-8 px-3.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer">关闭</button>
            </div>
          </div>
        </div>
      )}

      {ctrl.unpatchedPromptApps.length > 0 && !ctrl.uiPatchProgress && (
        <div className="fixed inset-0 z-50 bg-black/40 backdrop-blur-[2px] flex items-center justify-center p-4" onClick={() => ctrl.setUnpatchedPromptApps([])}>
          <div data-testid="startup-chinese-prompt-modal" className="w-full max-w-[420px] rounded-[16px] border border-[var(--border)] bg-[var(--bg-card)] p-5 flex flex-col gap-3.5" onClick={(e) => e.stopPropagation()}>
            <div className="flex items-center gap-2.5">
              <div className="w-9 h-9 rounded-[10px] bg-[var(--accent-soft)] border border-[var(--accent-border)] text-[var(--accent)] flex items-center justify-center shrink-0"><Globe className="h-4.5 w-4.5" /></div>
              <div>
                <div className="text-[14.5px] font-semibold text-[var(--text-primary)]">检测到应用尚未汉化</div>
                <div className="text-[11.5px] text-[var(--text-muted)]">可一键开启简体中文，支持随时无损还原</div>
              </div>
            </div>
            <div className="text-[12.5px] text-[var(--text-secondary)] leading-relaxed">
              检测到当前已安装的 <span className="font-semibold text-[var(--text-primary)]">{ctrl.unpatchedPromptApps.map((id) => APP_DISPLAY_NAMES[id] ?? id).join("、")}</span> 还没有汉化，是否要直接一键汉化？
            </div>
            <div className="flex items-center justify-end gap-2 pt-1">
              <button type="button" onClick={() => ctrl.setUnpatchedPromptApps([])} className="h-8.5 px-3.5 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] text-[12.5px] font-medium text-[var(--text-secondary)] cursor-pointer">暂不汉化</button>
              <button type="button" data-testid="startup-chinese-prompt-confirm" disabled={ctrl.togglingChineseUi || ctrl.anyAppBusy} onClick={() => { ctrl.setUnpatchedPromptApps([]); void ctrl.runSetPreferChineseUi(true); }} className="h-8.5 px-4 rounded-[9px] bg-[var(--accent)] text-white text-[12.5px] font-medium cursor-pointer disabled:opacity-60">立即汉化</button>
            </div>
          </div>
        </div>
      )}

      <UiPatchPermissionModal
        prompts={ctrl.permissionPrompts}
        retrying={ctrl.retryingPermission || ctrl.togglingChineseUi || ctrl.anyAppBusy}
        onOpenMacosSettings={() => void ctrl.handleOpenMacosAppManagementSettings()}
        onRetry={() => void ctrl.handleRetryPermissionAction()}
        onDismiss={() => ctrl.setPermissionPrompts([])}
      />

      {ctrl.modelModalApp !== null && (
        <Suspense fallback={null}>
          <ModelPickerModal
            appId={ctrl.modelModalApp}
            uiMode={ctrl.uiMode}
            onSwitchToDeveloperMode={() => ctrl.handleChangeUiMode("developer", "已切换到开发者模式，已恢复完整模型目录与原自定义配置")}
            appName={APP_DISPLAY_NAMES[ctrl.modelModalApp]}
            appRunning={Boolean(dashboard?.apps.find((a) => a.id === ctrl.modelModalApp)?.running)}
            loggedIn={Boolean(dashboard?.account.loggedIn)}
            apps={dashboard?.apps}
            onClose={() => ctrl.setModelModalApp(null)}
            onSaved={(id, st, restarted) => ctrl.handleModelSaved(id, st, restarted, true)}
          />
        </Suspense>
      )}

      {ctrl.showAnnouncementDrawer && (
        <AnnouncementDrawer
          announcements={ctrl.publishedAnnouncements}
          readIds={ctrl.readAnnouncementIds}
          loading={ctrl.announcementsLoading}
          onClose={() => ctrl.setShowAnnouncementDrawer(false)}
          onRefresh={() => void ctrl.loadAnnouncements(true)}
          onMarkRead={(ids) => void ctrl.markAnnouncementsRead(ids)}
          onOpen={(a) => ctrl.setAnnouncementDetail(a)}
        />
      )}
      {ctrl.announcementDetail && (
        <AnnouncementDetailModal
          announcement={ctrl.announcementDetail}
          onClose={() => ctrl.setAnnouncementDetail(null)}
          onMarkRead={(ids) => void ctrl.markAnnouncementsRead(ids)}
          onQuickAction={ctrl.handleAnnouncementQuickAction}
        />
      )}
      {ctrl.announcementPopup && (
        <AnnouncementPopupModal
          announcement={ctrl.announcementPopup}
          onAcknowledge={() => {
            void ctrl.markAnnouncementsRead([announcementReadKey(ctrl.announcementPopup!)]);
            ctrl.setAnnouncementPopup(null);
          }}
          onQuickAction={ctrl.handleAnnouncementQuickAction}
        />
      )}

      {ctrl.showFeedbackModal && (
        <Suspense fallback={null}>
          <FeedbackModal open={ctrl.showFeedbackModal} onClose={() => ctrl.setShowFeedbackModal(false)} />
        </Suspense>
      )}

      {ctrl.doctorDrawerOpen && (
        <HostSdkProvider value={ctrl.hostSdkValue}>
          <Suspense fallback={null}>
            <DoctorHarnessDrawer
              open={ctrl.doctorDrawerOpen}
              initialTab={ctrl.doctorDrawerTab}
              onClose={ctrl.closeDoctorDrawer}
              onApplyPlanDraft={ctrl.handleApplyDoctorDraft}
              onNotify={ctrl.showTransientNote}
            />
          </Suspense>
        </HostSdkProvider>
      )}
    </>
  );
}
