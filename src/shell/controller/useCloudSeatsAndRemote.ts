import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type CloudSeatActionKind,
  type CloudSeatLaunchTarget,
  type CloudSeatsSnapshot,
  type DashboardPayload,
  type EdgeOneSiteRecord,
  type EdgeOneStatus,
  type McpToolsConfig,
} from "../../lib/api";
import type { McpToolKey } from "../../components/McpInlineTheater";
import { maskAccountCode, scrubCloudSeatText } from "../../components/cloud-seat-format";
import {
  clearCachedRemoteState,
  getCachedRemoteState,
  isRemoteStateStaleError,
  refreshRemoteState,
  subscribeRemoteState,
} from "../../lib/remoteApi";
import type { NavRoute } from "../../components/UiPrimitives";
import { browserPreviewCloudSeats, isBrowserPreview } from "../browserPreviewData";
import type { SetDashboard } from "./types";

interface UseCloudSeatsAndRemoteParams {
  activeRoute: NavRoute;
  setActiveRoute: (route: NavRoute) => void;
  navigate: (route: NavRoute) => void;
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
}

export function useCloudSeatsAndRemote({
  activeRoute,
  setActiveRoute,
  navigate,
  dashboard,
  setDashboard,
  showTransientNote,
  setErrorMsg,
}: UseCloudSeatsAndRemoteParams) {
  const [savingMcp, setSavingMcp] = useState(false);
  const [mcpInitialTab, setMcpInitialTab] = useState<McpToolKey | null>(null);
  const [edgeOneStatus, setEdgeOneStatus] = useState<EdgeOneStatus | null>(null);
  const [edgeOneSites, setEdgeOneSites] = useState<EdgeOneSiteRecord[]>([]);
  const [webPageAutoDeploy, setWebPageAutoDeploy] = useState(false);

  const [remoteHubAllowed, setRemoteHubAllowed] = useState(
    () => getCachedRemoteState()?.hubAllowed === true,
  );
  const prevRemoteAccountIdentityRef = useRef<string | null>(null);
  const remoteHubSeqRef = useRef(0);

  const [cloudSeats, setCloudSeats] = useState<CloudSeatsSnapshot | null>(null);
  const [cloudSeatsLoading, setCloudSeatsLoading] = useState(false);
  const [busyCloudSeatKey, setBusyCloudSeatKey] = useState<string | null>(null);
  const cloudSeatsSeqRef = useRef(0);

  const growthAccountIdentity = dashboard?.account.loggedIn
    ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.account.growthSupported === false ? "0" : "1"}|${dashboard.account.accountMode ?? ""}`
    : "logged_out";

  const remoteAccountIdentity = dashboard?.account.loggedIn
    ? `${dashboard.account.activeKeyId ?? ""}|${dashboard.account.maskedKey ?? ""}|${dashboard.state.baseUrl ?? ""}`
    : "logged_out";

  const refreshEdgeOneSites = useCallback(async () => {
    try {
      const raw = await api.listEdgeOneSites();
      const list = Array.isArray(raw) ? raw : [];
      setEdgeOneSites(list);
      return list;
    } catch {
      return [];
    }
  }, []);

  const refreshEdgeOneStatus = useCallback(async (force = false) => {
    try {
      if (!force) {
        const cached = await api.getEdgeOneStatus(false, true);
        if (!cached || typeof cached !== "object") return null;
        setEdgeOneStatus(cached);
        if (cached.ready && cached.hasLocalCredentials && !cached.authenticated && !cached.cached) {
          void api
            .getEdgeOneStatus(false, false)
            .then((fresh) => {
              if (fresh && typeof fresh === "object") setEdgeOneStatus(fresh);
            })
            .catch(() => {});
        }
        return cached;
      }
      const fresh = await api.getEdgeOneStatus(true, false);
      if (!fresh || typeof fresh !== "object") return null;
      setEdgeOneStatus(fresh);
      return fresh;
    } catch {
      return null;
    }
  }, []);

  useEffect(() => {
    void refreshEdgeOneSites();
    void refreshEdgeOneStatus(false);
    let active = true;
    const unsubs: Array<() => void> = [];
    void listen("edgeone-status-updated", () => {
      if (active) void refreshEdgeOneStatus(false);
    }).then((u) => unsubs.push(u));
    void listen("edgeone-sites-changed", () => {
      if (active) void refreshEdgeOneSites();
    }).then((u) => unsubs.push(u));
    return () => {
      active = false;
      unsubs.forEach((fn) => fn());
    };
  }, [refreshEdgeOneSites, refreshEdgeOneStatus]);

  const refreshCloudSeats = useCallback(async () => {
    const seq = ++cloudSeatsSeqRef.current;
    if (isBrowserPreview()) {
      setCloudSeats(browserPreviewCloudSeats(new URLSearchParams(window.location.search)));
      return;
    }
    if (!dashboard?.account.loggedIn) {
      setCloudSeats(null);
      return;
    }
    setCloudSeatsLoading(true);
    try {
      const snap = await api.getCloudSeatsSnapshot();
      if (cloudSeatsSeqRef.current !== seq) return;
      setCloudSeats(snap.allowed ? snap : { ...snap, allowed: false });
    } catch {
      if (cloudSeatsSeqRef.current !== seq) return;
      setCloudSeats(null);
    } finally {
      if (cloudSeatsSeqRef.current === seq) setCloudSeatsLoading(false);
    }
  }, [dashboard?.account.loggedIn]);

  useEffect(() => {
    if (isBrowserPreview()) return;
    setCloudSeats(null);
    void refreshCloudSeats();
  }, [growthAccountIdentity, refreshCloudSeats]);

  useEffect(() => {
    if (activeRoute === "cloud-seats" && cloudSeats?.allowed !== true) {
      setActiveRoute("overview");
    }
  }, [activeRoute, cloudSeats?.allowed, setActiveRoute]);

  useEffect(() => {
    return subscribeRemoteState((next) => {
      setRemoteHubAllowed(Boolean(next && next.hubAllowed === true));
    });
  }, []);

  const refreshRemoteHubAccess = useCallback(
    async (forceRefresh = false, loggedInOverride?: boolean) => {
      const seq = ++remoteHubSeqRef.current;
      const isLoggedIn = loggedInOverride ?? Boolean(dashboard?.account.loggedIn);
      if (!isLoggedIn) {
        clearCachedRemoteState();
        setRemoteHubAllowed(false);
        return;
      }
      try {
        const state = await refreshRemoteState({
          force: forceRefresh,
          silent: !forceRefresh,
        });
        if (remoteHubSeqRef.current !== seq) return;
        setRemoteHubAllowed(state.hubAllowed === true);
      } catch (err) {
        if (isRemoteStateStaleError(err) || remoteHubSeqRef.current !== seq) return;
        setRemoteHubAllowed((prev) => prev || getCachedRemoteState()?.hubAllowed === true);
      }
    },
    [dashboard?.account.loggedIn],
  );

  const handleRemoteHubAccessRevoked = useCallback(() => {
    remoteHubSeqRef.current += 1;
    setRemoteHubAllowed(false);
  }, []);

  const clearCloudSeatsAndRemote = useCallback(() => {
    cloudSeatsSeqRef.current += 1;
    setCloudSeats(null);
    remoteHubSeqRef.current += 1;
    clearCachedRemoteState();
    setRemoteHubAllowed(false);
  }, []);

  useEffect(() => {
    const prevIdentity = prevRemoteAccountIdentityRef.current;
    prevRemoteAccountIdentityRef.current = remoteAccountIdentity;
    if (prevIdentity !== null && prevIdentity !== remoteAccountIdentity) {
      remoteHubSeqRef.current += 1;
      clearCachedRemoteState();
      setRemoteHubAllowed(false);
    }
    if (!dashboard?.account.loggedIn) return;
    void refreshRemoteHubAccess(false, true);
  }, [remoteAccountIdentity, dashboard?.account.loggedIn, refreshRemoteHubAccess]);

  useEffect(() => {
    if (activeRoute === "remote" && !remoteHubAllowed) navigate("overview");
  }, [activeRoute, remoteHubAllowed, navigate]);

  const handleLaunchCloudSeat = useCallback(
    async (target: CloudSeatLaunchTarget, accountCode?: string | null) => {
      const key = `${target}:${accountCode ?? "auto"}`;
      if (busyCloudSeatKey !== null) return;
      if (isBrowserPreview()) {
        const label =
          target === "ide"
            ? "Antigravity IDE 云端坐席"
            : target === "hub"
              ? "Antigravity Hub 桌面云端坐席"
              : target === "tui"
                ? "终端坐席 TUI"
                : "Antigravity CLI 云端坐席";
        showTransientNote(
          `预览模式：已触发启动 ${label}${accountCode ? ` (${maskAccountCode(accountCode)})` : ""}`,
        );
        return;
      }
      setBusyCloudSeatKey(key);
      setErrorMsg(null);
      try {
        const msg = await api.launchCloudSeatSession(target, accountCode ?? null);
        showTransientNote(scrubCloudSeatText(msg));
        window.setTimeout(() => void refreshCloudSeats(), 1200);
      } catch (err) {
        setErrorMsg(scrubCloudSeatText(err instanceof Error ? err.message : String(err)));
      } finally {
        setBusyCloudSeatKey(null);
      }
    },
    [busyCloudSeatKey, refreshCloudSeats, showTransientNote, setErrorMsg],
  );

  const handleCloudSeatAction = useCallback(
    async (action: CloudSeatActionKind, accountCode?: string | null) => {
      const key = `${action}:${accountCode ?? "auto"}`;
      if (busyCloudSeatKey !== null) return;
      if (isBrowserPreview()) {
        showTransientNote(
          action === "release"
            ? "预览模式：已归还坐席并还原个人号"
            : `预览模式：已热切至${accountCode ? maskAccountCode(accountCode) : "高额度节点"}`,
        );
        return;
      }
      setBusyCloudSeatKey(key);
      setErrorMsg(null);
      try {
        const msg = await api.runCloudSeatAction(action, accountCode ?? null);
        showTransientNote(scrubCloudSeatText(msg));
        await refreshCloudSeats();
      } catch (err) {
        setErrorMsg(scrubCloudSeatText(err instanceof Error ? err.message : String(err)));
      } finally {
        setBusyCloudSeatKey(null);
      }
    },
    [busyCloudSeatKey, refreshCloudSeats, showTransientNote, setErrorMsg],
  );

  const handleToggleMcpTool = async (key: McpToolKey) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextMcp: McpToolsConfig = { ...currentMcp, [key]: !currentMcp[key] };
    setSavingMcp(true);
    setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev));
    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
    } catch (err) {
      setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev));
      setErrorMsg(`更新 MCP 开关失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleToggleWebPage = async (next: boolean) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    const nextMcp: McpToolsConfig = { ...currentMcp, webPage: next };
    setSavingMcp(true);
    setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev));
    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote(
        next ? "已开启网站上线（Tako Web Page）" : "已关闭网站上线（Tako Web Page）",
      );
    } catch (err) {
      setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev));
      setErrorMsg(`更新网站上线开关失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleSaveEdgeOneConfig = async (token: string, projectName: string) => {
    if (!dashboard || savingMcp) return;
    const nextMcp: McpToolsConfig = {
      ...dashboard.state.mcp,
      edgeoneApiToken: token || null,
      edgeoneProjectName: projectName || null,
    };
    setSavingMcp(true);
    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote("EdgeOne 高级配置已保存");
    } catch (err) {
      setErrorMsg(`保存 EdgeOne 配置失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const handleSelectConsultModel = async (model: string) => {
    if (!dashboard || savingMcp) return;
    const currentMcp = dashboard.state.mcp;
    if (currentMcp.consultModel === model) return;
    const nextMcp: McpToolsConfig = { ...currentMcp, consultModel: model };
    setSavingMcp(true);
    setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: nextMcp } } : prev));
    try {
      const savedState = await api.saveSettings({ mcp: nextMcp });
      setDashboard((prev) => (prev ? { ...prev, state: savedState } : prev));
      showTransientNote(`默认外脑参谋模型已切换为 ${model}`);
    } catch (err) {
      setDashboard((prev) => (prev ? { ...prev, state: { ...prev.state, mcp: currentMcp } } : prev));
      setErrorMsg(`更新外脑模型失败：${String(err)}`);
    } finally {
      setSavingMcp(false);
    }
  };

  const mcpEnabledCount = useMemo(() => {
    if (!dashboard) return 0;
    const mcp = dashboard.state.mcp;
    return [mcp.image, mcp.video, mcp.audio, mcp.search, mcp.consult].filter(Boolean).length;
  }, [dashboard]);

  return {
    savingMcp,
    mcpInitialTab,
    setMcpInitialTab,
    edgeOneStatus,
    setEdgeOneStatus,
    edgeOneSites,
    setEdgeOneSites,
    webPageAutoDeploy,
    setWebPageAutoDeploy,
    refreshEdgeOneSites,
    refreshEdgeOneStatus,
    mcpEnabledCount,
    handleToggleMcpTool,
    handleToggleWebPage,
    handleSaveEdgeOneConfig,
    handleSelectConsultModel,
    remoteHubAllowed,
    setRemoteHubAllowed,
    remoteAccountIdentity,
    remoteHubSeqRef,
    refreshRemoteHubAccess,
    handleRemoteHubAccessRevoked,
    clearCloudSeatsAndRemote,
    cloudSeats,
    setCloudSeats,
    cloudSeatsLoading,
    busyCloudSeatKey,
    refreshCloudSeats,
    handleLaunchCloudSeat,
    handleCloudSeatAction,
  };
}
