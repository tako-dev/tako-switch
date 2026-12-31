import { useCallback, useEffect, useRef, useState } from "react";
import {
  api,
  displayErrorText,
  manualUrlFromError,
  type DashboardPayload,
  type GrowthSnapshot,
  type SavedKeySummary,
} from "../../lib/api";
import type { LoadDashboardFn, SetDashboard } from "./types";

interface UseAccountAndAuthParams {
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  loadDashboard: LoadDashboardFn;
  remoteAccountIdentity: string;
  refreshRemoteHubAccess: (forceRefresh?: boolean, loggedInOverride?: boolean) => Promise<void>;
  clearCloudSeatsAndRemote: () => void;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
  setLoginFallbackUrl: (url: string | null) => void;
  setLoginLinkCopied: (copied: boolean) => void;
}

export function useAccountAndAuth({
  dashboard,
  setDashboard,
  loadDashboard,
  remoteAccountIdentity,
  refreshRemoteHubAccess,
  clearCloudSeatsAndRemote,
  showTransientNote,
  setErrorMsg,
  setLoginFallbackUrl,
  setLoginLinkCopied,
}: UseAccountAndAuthParams) {
  const [loggingIn, setLoggingIn] = useState(false);
  const [showKeyModal, setShowKeyModal] = useState(false);
  const [showRegisterModal, setShowRegisterModal] = useState(false);
  const [apiKeyInput, setApiKeyInput] = useState("");
  const [apiKeyAliasInput, setApiKeyAliasInput] = useState("");
  const [activateNewKey, setActivateNewKey] = useState(true);
  const [switchingKeyId, setSwitchingKeyId] = useState<string | null>(null);
  const [pendingRemoveKey, setPendingRemoveKey] = useState<SavedKeySummary | null>(null);

  const [growthSummary, setGrowthSummary] = useState<GrowthSnapshot | null>(null);
  const [growthRefreshNonce, setGrowthRefreshNonce] = useState(0);
  const [growthAutoOpenPoster, setGrowthAutoOpenPoster] = useState(false);
  const growthSummarySeqRef = useRef(0);

  const growthAccountIdentity = dashboard?.account.loggedIn
    ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.account.growthSupported === false ? "0" : "1"}|${dashboard.account.accountMode ?? ""}`
    : "logged_out";

  const refreshGrowthSummary = useCallback(async () => {
    const seq = ++growthSummarySeqRef.current;
    if (!dashboard?.account.loggedIn) {
      setGrowthSummary(null);
      return;
    }
    if (dashboard.account.growthSupported === false) {
      setGrowthSummary({
        supported: false,
        accountKey: null,
        fetchedAtUnix: 0,
        stale: false,
        usage: null,
        referral: null,
        error: null,
      });
      return;
    }
    try {
      const snap = await api.getGrowthSummary();
      if (growthSummarySeqRef.current !== seq) return;
      setGrowthSummary(snap);
    } catch {
      // ignore
    }
  }, [dashboard?.account.loggedIn, dashboard?.account.growthSupported]);

  useEffect(() => {
    setGrowthSummary(null);
    void refreshGrowthSummary();
  }, [growthAccountIdentity, refreshGrowthSummary]);

  useEffect(() => {
    if (!pendingRemoveKey) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !switchingKeyId) setPendingRemoveKey(null);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [pendingRemoveKey, switchingKeyId]);

  const handleOAuthLogin = async () => {
    setLoggingIn(true);
    setErrorMsg(null);
    setLoginFallbackUrl(null);
    const prevRemoteIdentity = remoteAccountIdentity;
    try {
      await api.loginOAuth();
      const data = await loadDashboard(true);
      const nextRemoteIdentity = data?.account.loggedIn
        ? `${data.account.activeKeyId ?? ""}|${data.account.maskedKey ?? ""}|${data.state.baseUrl ?? ""}`
        : "logged_out";
      if (data?.account.loggedIn && nextRemoteIdentity === prevRemoteIdentity) {
        void refreshRemoteHubAccess(true, true);
      }
      showTransientNote("Tako 账号已登录");
    } catch (err) {
      const raw = String(err);
      const manualUrl = manualUrlFromError(raw);
      setLoginFallbackUrl(manualUrl);
      setLoginLinkCopied(false);
      setErrorMsg(
        manualUrl
          ? "未能自动唤起浏览器。请复制链接，粘贴到 Chrome 或 Edge 打开；本机登录回调会继续等待约 3 分钟"
          : `登录失败：${displayErrorText(raw)}`,
      );
    } finally {
      setLoggingIn(false);
    }
  };

  const handleOpenKeyModal = () => {
    setApiKeyInput("");
    setApiKeyAliasInput("");
    setActivateNewKey(true);
    setShowKeyModal(true);
  };

  const handleKeyLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = apiKeyInput.trim();
    if (!trimmed) return;
    const trimmedAlias = apiKeyAliasInput.trim() || null;
    const wasLoggedIn = Boolean(dashboard?.account.loggedIn);
    const shouldActivate = wasLoggedIn ? activateNewKey : true;
    setLoggingIn(true);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.addSavedKey(trimmed, trimmedAlias, shouldActivate);
      setApiKeyInput("");
      setApiKeyAliasInput("");
      setActivateNewKey(true);
      setShowKeyModal(false);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const label = updatedAccount.displayLabel ?? updatedAccount.maskedKey ?? "新密钥";
      showTransientNote(
        shouldActivate
          ? wasLoggedIn
            ? `已添加并切换到 ${label}（本地网关即时生效）`
            : `已登录：${label}`
          : "已添加到本地密钥列表",
      );
    } catch (err) {
      setErrorMsg(`Key 验证失败：${String(err)}`);
    } finally {
      setLoggingIn(false);
    }
  };

  const handleSwitchSavedKey = async (keyId: string) => {
    if (switchingKeyId) return;
    setSwitchingKeyId(keyId);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.switchSavedKey(keyId);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const label = updatedAccount.displayLabel ?? updatedAccount.maskedKey ?? "已选密钥";
      showTransientNote(`已切换密钥：${label}（本地网关即时生效）`);
    } catch (err) {
      setErrorMsg(`切换密钥失败：${String(err)}`);
    } finally {
      setSwitchingKeyId(null);
    }
  };

  const handleRequestRemoveSavedKey = (keyId: string) => {
    if (switchingKeyId) return;
    const target = dashboard?.account.savedKeys?.find((item) => item.id === keyId);
    if (target) setPendingRemoveKey(target);
  };

  const handleConfirmRemoveSavedKey = async () => {
    if (!pendingRemoveKey || switchingKeyId) return;
    const keyId = pendingRemoveKey.id;
    setSwitchingKeyId(keyId);
    setErrorMsg(null);
    try {
      const updatedAccount = await api.removeSavedKey(keyId);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      setPendingRemoveKey(null);
      await loadDashboard(false);
      showTransientNote(
        updatedAccount.loggedIn && updatedAccount.displayLabel
          ? `已移除密钥，当前使用 ${updatedAccount.displayLabel}`
          : "已从本地列表移除密钥",
      );
    } catch (err) {
      setErrorMsg(`移除密钥失败：${String(err)}`);
    } finally {
      setSwitchingKeyId(null);
    }
  };

  const handleRenameSavedKeyAlias = async (keyId: string, alias: string | null) => {
    setErrorMsg(null);
    try {
      const updatedAccount = await api.renameSavedKeyAlias(keyId, alias);
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      showTransientNote(alias ? `备注已更新为「${alias}」` : "已清除本地备注");
    } catch (err) {
      setErrorMsg(`更新备注失败：${String(err)}`);
    }
  };

  const handleLogout = async () => {
    try {
      growthSummarySeqRef.current += 1;
      setGrowthSummary(null);
      clearCloudSeatsAndRemote();
      const updatedAccount = await api.logoutAccount();
      setDashboard((prev) => (prev ? { ...prev, account: updatedAccount } : prev));
      await loadDashboard(false);
      const keptCount = updatedAccount.savedKeys?.length ?? 0;
      showTransientNote(
        keptCount > 0
          ? `已退出当前密钥（本地保留 ${keptCount} 把密钥，可随时重新启用）`
          : "已退出当前账号",
      );
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  return {
    loggingIn,
    showKeyModal,
    setShowKeyModal,
    showRegisterModal,
    setShowRegisterModal,
    apiKeyInput,
    setApiKeyInput,
    apiKeyAliasInput,
    setApiKeyAliasInput,
    activateNewKey,
    setActivateNewKey,
    switchingKeyId,
    pendingRemoveKey,
    setPendingRemoveKey,
    growthSummary,
    setGrowthSummary,
    growthRefreshNonce,
    setGrowthRefreshNonce,
    growthAutoOpenPoster,
    setGrowthAutoOpenPoster,
    refreshGrowthSummary,
    handleOAuthLogin,
    handleOpenKeyModal,
    handleKeyLogin,
    handleSwitchSavedKey,
    handleRequestRemoveSavedKey,
    handleConfirmRemoveSavedKey,
    handleRenameSavedKeyAlias,
    handleLogout,
  };
}
