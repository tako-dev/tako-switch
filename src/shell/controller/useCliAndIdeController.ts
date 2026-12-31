import { useCallback, useMemo, useState } from "react";
import {
  api,
  type AppMode,
  type CliToolId,
  type CliToolsSnapshot,
  type CliToolUpdateEntry,
  type CliUpdateInfo,
  type DashboardPayload,
  type IdeEditorId,
  type IdePluginId,
  type IdePluginsSnapshot,
  type SettingsPatch,
} from "../../lib/api";
import type { NavRoute } from "../../components/UiPrimitives";
import type { LoadDashboardFn } from "./types";

interface UseCliAndIdeControllerParams {
  dashboard: DashboardPayload | null;
  loadDashboard: LoadDashboardFn;
  handleSaveLayoutPatch: (patch: SettingsPatch, note?: string) => void;
  navigate: (route: NavRoute) => void;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
}

export function useCliAndIdeController({
  dashboard,
  loadDashboard,
  handleSaveLayoutPatch,
  navigate,
  showTransientNote,
  setErrorMsg,
}: UseCliAndIdeControllerParams) {
  const [ideSnapshot, setIdeSnapshot] = useState<IdePluginsSnapshot | null>(null);
  const [ideLoading, setIdeLoading] = useState(false);
  const [busyIdeKey, setBusyIdeKey] = useState<string | null>(null);
  const [needsIdeRestart, setNeedsIdeRestart] = useState<Partial<Record<IdeEditorId, boolean>>>({});
  const [ideFocusPluginId, setIdeFocusPluginId] = useState<IdePluginId | null>(null);

  const [cliSnapshot, setCliSnapshot] = useState<CliToolsSnapshot | null>(null);
  const [cliUpdates, setCliUpdates] = useState<Record<string, CliUpdateInfo> | null>(null);
  const [cliUpdatesCheckedAt, setCliUpdatesCheckedAt] = useState<number | null>(null);
  const [updateAllEntries, setUpdateAllEntries] = useState<CliToolUpdateEntry[] | null>(null);
  const [cliLoading, setCliLoading] = useState(false);
  const [busyCliKey, setBusyCliKey] = useState<string | null>(null);

  const loadIdePlugins = useCallback(async () => {
    setIdeLoading(true);
    try {
      const snap = await api.getIdePluginsSnapshot();
      setIdeSnapshot(snap);
      return snap;
    } catch {
      return null;
    } finally {
      setIdeLoading(false);
    }
  }, []);

  const loadCliTools = useCallback(async () => {
    setCliLoading(true);
    try {
      const snap = await api.getCliToolsSnapshot();
      setCliSnapshot(snap);
      return snap;
    } catch {
      return null;
    } finally {
      setCliLoading(false);
    }
  }, []);

  const handleSetIdePluginMode = async (
    editorId: IdeEditorId,
    pluginId: IdePluginId,
    mode: AppMode,
  ) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:${pluginId}:mode`);
    setErrorMsg(null);
    try {
      const outcome = await api.setIdePluginMode(editorId, pluginId, mode);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      if (pluginId === "codex" || pluginId === "antigravity" || outcome.snapshot.localGatewayHealthy) {
        void loadDashboard(false);
      }
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`切换 IDE 插件模式失败：${String(err)}`);
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleBatchClaudeCodeMode = async (mode: AppMode) => {
    if (busyIdeKey) return;
    setBusyIdeKey("batch:claude-code");
    setErrorMsg(null);
    try {
      const res = await api.applyIdeClaudeCodeAllEditors(mode);
      setIdeSnapshot(res.snapshot);
      const runningApplied = res.snapshot.editors
        .filter((ed) => res.appliedEditors.includes(ed.id) && ed.running)
        .map((ed) => ed.id);
      if (runningApplied.length > 0) {
        setNeedsIdeRestart((prev) => {
          const next = { ...prev };
          for (const id of runningApplied) next[id] = true;
          return next;
        });
      }
      void loadDashboard(false);
      showTransientNote(res.message);
    } catch (err) {
      setErrorMsg(`批量配置失败：${String(err)}`);
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleInstallIdePlugin = async (editorId: IdeEditorId, pluginId: IdePluginId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:${pluginId}:install`);
    setErrorMsg(null);
    try {
      const outcome = await api.installIdePlugin(editorId, pluginId);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleUninstallIdePlugin = async (editorId: IdeEditorId, pluginId: IdePluginId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:${pluginId}:uninstall`);
    setErrorMsg(null);
    try {
      const outcome = await api.uninstallIdePlugin(editorId, pluginId);
      setIdeSnapshot(outcome.snapshot);
      if (outcome.needsEditorRestart) setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleLaunchIdeEditor = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:launch`);
    setErrorMsg(null);
    try {
      const outcome = await api.launchIdeEditor(editorId);
      setIdeSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleRestartIdeEditor = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:restart`);
    setErrorMsg(null);
    try {
      const outcome = await api.restartIdeEditor(editorId);
      setIdeSnapshot(outcome.snapshot);
      setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: false }));
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleRestoreIdeEditorBackup = async (editorId: IdeEditorId) => {
    if (busyIdeKey) return;
    setBusyIdeKey(`${editorId}:restore`);
    setErrorMsg(null);
    try {
      const outcome = await api.restoreIdeEditorBackup(editorId);
      setIdeSnapshot(outcome.snapshot);
      setNeedsIdeRestart((prev) => ({ ...prev, [editorId]: true }));
      void loadDashboard(false);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setBusyIdeKey(null);
    }
  };

  const handleOpenIdePlugins = (editorId?: IdeEditorId, pluginId?: IdePluginId) => {
    if (editorId) handleSaveLayoutPatch({ selectedIdeEditor: editorId });
    setIdeFocusPluginId(pluginId ?? null);
    void loadIdePlugins();
    navigate("ide-plugins");
  };

  const handleSetCliToolMode = async (toolId: CliToolId, mode: AppMode) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:mode`);
    setErrorMsg(null);
    try {
      const outcome = await api.setCliToolMode(toolId, mode);
      setCliSnapshot(outcome.snapshot);
      void loadDashboard(false);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`切换 CLI 模式失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleUpdateCliToolConfig = async (
    toolId: CliToolId,
    patch: { model?: string; effort?: string; skipPermissions?: boolean },
  ) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:config`);
    setErrorMsg(null);
    try {
      const outcome = await api.updateCliToolConfig(
        toolId,
        patch.model,
        patch.effort,
        patch.skipPermissions,
      );
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`更新 CLI 配置失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleInstallTakoCli = async () => {
    if (busyCliKey) return;
    setBusyCliKey("tako-cli:install");
    setErrorMsg(null);
    try {
      const outcome = await api.installOrUpdateTakoCli();
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`安装/更新 Tako CLI 失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleInstallCliTool = async (toolId: CliToolId) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:install`);
    setErrorMsg(null);
    try {
      const outcome = await api.installOrUpdateCliTool(toolId);
      setCliSnapshot(outcome.snapshot);
      setUpdateAllEntries(null);
      const cmp =
        outcome.beforeVersion && outcome.afterVersion && outcome.beforeVersion !== outcome.afterVersion
          ? `（${outcome.beforeVersion} → ${outcome.afterVersion}）`
          : "";
      showTransientNote(
        `${outcome.message}${cmp}${outcome.sourceSwitchHint ? `；${outcome.sourceSwitchHint}` : ""}`,
      );
    } catch (err) {
      setErrorMsg(`安装 CLI 工具失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleSyncTakoCliAuth = async () => {
    if (busyCliKey) return;
    setBusyCliKey("tako-cli:sync-auth");
    setErrorMsg(null);
    try {
      const outcome = await api.syncTakoCliAuth();
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`同步 Tako CLI 密钥失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleCheckCliUpdates = async () => {
    if (busyCliKey) return;
    setBusyCliKey("cli-updates:check");
    setErrorMsg(null);
    try {
      const result = await api.checkCliUpdates();
      const map: Record<string, CliUpdateInfo> = {};
      for (const item of result.items) map[item.target] = item;
      setCliUpdates(map);
      setCliUpdatesCheckedAt(Date.now());
      const updatable = result.items.filter((i) => i.hasUpdate);
      if (updatable.length > 0) {
        showTransientNote(
          `检测完成：${updatable.length} 个 CLI 有新版本（${updatable.map((i) => i.displayName).join("、")}）`,
        );
      } else {
        const failed = result.items.filter((i) => i.error).length;
        showTransientNote(
          failed > 0
            ? `检测完成：已装 CLI 均为最新（${failed} 项远端检测失败可重试）`
            : "检测完成：已安装 CLI 均已是最新版本",
        );
      }
    } catch (err) {
      setErrorMsg(`检测 CLI 更新失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleUpdateAllCliTools = async () => {
    if (busyCliKey) return;
    setBusyCliKey("cli-updates:update-all");
    setErrorMsg(null);
    try {
      const result = await api.updateAllCliTools();
      setCliSnapshot(result.snapshot);
      setUpdateAllEntries(result.entries);
      void loadDashboard(false);
      showTransientNote(result.message);
      void api
        .checkCliUpdates()
        .then((check) => {
          const map: Record<string, CliUpdateInfo> = {};
          for (const item of check.items) map[item.target] = item;
          setCliUpdates(map);
          setCliUpdatesCheckedAt(Date.now());
        })
        .catch(() => undefined);
    } catch (err) {
      setErrorMsg(`一键更新 CLI 失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const handleLaunchCliInTerminal = async (
    toolId: CliToolId,
    terminalId?: string | null,
    workDir?: string | null,
    overrideModel?: string | null,
    useSecondary?: boolean | null,
  ) => {
    if (busyCliKey) return;
    setBusyCliKey(`${toolId}:launch`);
    setErrorMsg(null);
    try {
      const outcome = await api.launchCliInTerminal(
        toolId,
        terminalId,
        workDir,
        overrideModel,
        useSecondary,
      );
      setCliSnapshot(outcome.snapshot);
      showTransientNote(outcome.message);
    } catch (err) {
      setErrorMsg(`拉起终端失败：${String(err)}`);
    } finally {
      setBusyCliKey(null);
    }
  };

  const anyTakoMode = useMemo(
    () =>
      Boolean(dashboard?.apps.some((a) => a.id !== "dsh-tako" && a.mode !== "official")) ||
      Boolean(ideSnapshot?.editors.some((ed) => ed.plugins.some((p) => p.mode !== "official"))) ||
      Boolean(cliSnapshot?.tools.some((t) => t.mode !== "official")),
    [dashboard?.apps, ideSnapshot, cliSnapshot],
  );

  const detectedDevHints = useMemo(() => {
    const hints: string[] = [];
    const traex = cliSnapshot?.tools.find((t) => t.id === "traex" && t.installed);
    if (traex) hints.push(traex.version ? `TraeX CLI (v${traex.version})` : "TraeX CLI");
    const traeCn = ideSnapshot?.editors.find((e) => e.id === "trae-cn" && e.installed);
    if (traeCn) hints.push("Trae CN IDE");
    else {
      const anyIde = ideSnapshot?.editors.find((e) => e.installed);
      if (anyIde) hints.push(anyIde.name);
    }
    return hints;
  }, [cliSnapshot, ideSnapshot]);

  return {
    ideSnapshot,
    ideLoading,
    busyIdeKey,
    needsIdeRestart,
    ideFocusPluginId,
    setIdeFocusPluginId,
    cliSnapshot,
    cliUpdates,
    cliUpdatesCheckedAt,
    updateAllEntries,
    cliLoading,
    busyCliKey,
    anyTakoMode,
    detectedDevHints,
    loadIdePlugins,
    loadCliTools,
    handleSetIdePluginMode,
    handleBatchClaudeCodeMode,
    handleInstallIdePlugin,
    handleUninstallIdePlugin,
    handleLaunchIdeEditor,
    handleRestartIdeEditor,
    handleRestoreIdeEditorBackup,
    handleOpenIdePlugins,
    handleSetCliToolMode,
    handleUpdateCliToolConfig,
    handleInstallTakoCli,
    handleInstallCliTool,
    handleSyncTakoCliAuth,
    handleCheckCliUpdates,
    handleUpdateAllCliTools,
    handleLaunchCliInTerminal,
  };
}
