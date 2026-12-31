import { useCallback } from "react";
import {
  api,
  type AppId,
  type AppUpdateStatus,
  type CloudSeatsSnapshot,
  type CodexLoginProbe,
} from "../../lib/api";
import type { NavRoute } from "../../components/UiPrimitives";
import {
  browserPreviewAuth,
  browserPreviewCloudSeats,
  browserPreviewDashboard,
  isBrowserPreview,
} from "../browserPreviewData";
import { NON_CLIENT_ROUTES, type SetDashboard } from "./types";

export interface PreviewHydrationHandlers {
  setCloudSeats: (snap: CloudSeatsSnapshot | null) => void;
  setCodexAuth: (probe: CodexLoginProbe | null) => void;
  setCodexAuthLoading: (loading: boolean) => void;
  setCodexSwitchError: (err: string | null) => void;
}

interface UseDashboardLoaderParams {
  setDashboard: SetDashboard;
  setUpdatesMap: React.Dispatch<React.SetStateAction<Partial<Record<AppId, AppUpdateStatus>>>>;
  setNeedsRestart: React.Dispatch<React.SetStateAction<Partial<Record<AppId, boolean>>>>;
  setActiveRoute: (route: NavRoute) => void;
  setLoading: (loading: boolean) => void;
  setErrorMsg: (msg: string | null) => void;
  previewHandlersRef: React.MutableRefObject<PreviewHydrationHandlers | null>;
}

export function useDashboardLoader({
  setDashboard,
  setUpdatesMap,
  setNeedsRestart,
  setActiveRoute,
  setLoading,
  setErrorMsg,
  previewHandlersRef,
}: UseDashboardLoaderParams) {
  return useCallback(
    async (refreshAccount: boolean) => {
      try {
        const data = await api.getDashboard(refreshAccount);
        setDashboard((prev) => {
          const sameKey =
            prev?.account.activeKeyId && data.account.activeKeyId
              ? prev.account.activeKeyId === data.account.activeKeyId
              : prev?.account.maskedKey === data.account.maskedKey;
          if (
            !refreshAccount &&
            prev?.account.loggedIn &&
            data.account.loggedIn &&
            sameKey &&
            !data.account.userName
          ) {
            return {
              ...data,
              account: {
                ...data.account,
                userName: prev.account.userName,
                keyName: data.account.keyName ?? prev.account.keyName,
                displayLabel: data.account.displayLabel ?? prev.account.displayLabel,
                planName: prev.account.planName,
                walletRemain: prev.account.walletRemain,
                walletUsed: prev.account.walletUsed,
                walletRemainUsd: prev.account.walletRemainUsd,
                walletUsedUsd: prev.account.walletUsedUsd,
                quota: prev.account.quota,
                accountMode: data.account.accountMode ?? prev.account.accountMode,
                usageScope: data.account.usageScope ?? prev.account.usageScope,
                referralEnabled: data.account.referralEnabled ?? prev.account.referralEnabled,
                tokenQuota: data.account.tokenQuota ?? prev.account.tokenQuota,
              },
            };
          }
          return data;
        });
        if (data.cachedUpdates && data.cachedUpdates.length > 0) {
          setUpdatesMap((prev) => {
            let changed = false;
            const next = { ...prev };
            for (const item of data.cachedUpdates!) {
              if (!next[item.appId]) {
                next[item.appId] = item;
                changed = true;
              }
            }
            return changed ? next : prev;
          });
        }
        setErrorMsg(null);
        return data;
      } catch (err) {
        if (isBrowserPreview()) {
          const params = new URLSearchParams(window.location.search);
          const preview = browserPreviewDashboard();
          const state = params.get("state") ?? "fusion";
          preview.apps = preview.apps.map((item) => {
            if (item.id !== "codex") return item;
            if (state === "tako" || state === "recover" || state === "recover-none") {
              return { ...item, mode: "tako", running: state === "recover" };
            }
            if (state === "official") return { ...item, mode: "official" };
            return { ...item, mode: "fusion" };
          });
          if (params.get("models") === "0" && preview.state.modelFilters?.codex) {
            preview.state.modelFilters.codex.enabledIds = [];
          }
          const previewMode = params.get("mode");
          if (previewMode === "simple" || previewMode === "developer") {
            preview.state.uiMode = previewMode;
            preview.state.uiModeSelected = true;
          }
          const previewSeats = browserPreviewCloudSeats(params);
          setDashboard(preview);
          previewHandlersRef.current?.setCloudSeats(previewSeats);
          previewHandlersRef.current?.setCodexAuth(browserPreviewAuth(params));
          previewHandlersRef.current?.setCodexAuthLoading(params.get("loading") === "1");
          setNeedsRestart((prev) => ({ ...prev, codex: params.get("restart") === "1" }));
          if (params.get("error") === "1") {
            previewHandlersRef.current?.setCodexSwitchError(
              "写入 ~/.codex/config.toml 失败（EACCES）。已全部回滚，没有写一半；官方登录和历史都没动。",
            );
          }
          const previewRoute = params.get("route");
          if (previewRoute === "cloud-seats") {
            setActiveRoute(previewSeats.allowed ? "cloud-seats" : "overview");
          } else if (
            previewRoute &&
            (NON_CLIENT_ROUTES.has(previewRoute) ||
              ["claude", "codex", "antigravity", "workbuddy", "dsh-tako"].includes(previewRoute) ||
              previewRoute.startsWith("cli:"))
          ) {
            setActiveRoute(previewRoute as NavRoute);
          } else {
            setActiveRoute("codex");
          }
          setErrorMsg(null);
          return preview;
        }
        setErrorMsg(String(err));
        return null;
      } finally {
        setLoading(false);
      }
    },
    [
      previewHandlersRef,
      setActiveRoute,
      setDashboard,
      setErrorMsg,
      setLoading,
      setNeedsRestart,
      setUpdatesMap,
    ],
  );
}
