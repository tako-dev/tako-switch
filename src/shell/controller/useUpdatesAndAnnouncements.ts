import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  api,
  type AppId,
  type AppUpdateStatus,
  type DashboardPayload,
  type SelfUpdateCheckResult,
  type SelfUpdateProgressEvent,
  type TakoAnnouncement,
  type TakoAnnouncementAction,
} from "../../lib/api";
import { parseReleaseNotesLines } from "../../lib/changelog";
import {
  announcementReadKey,
  isAnnouncementPopupEligible,
  isAnnouncementPublished,
  isAnnouncementRead,
} from "../../components/AnnouncementCenter";
import type { ModelSquareTarget } from "../../components/ModelPickerModal";
import { formatTimeHHMM } from "../../components/UiPrimitives";
import { browserPreviewAnnouncements, isBrowserPreview } from "../browserPreviewData";
import type {
  SelfUpdateInfo,
  SelfUpdateProgress,
  SelfUpdateStatus,
  SetDashboard,
} from "./types";

interface UseUpdatesAndAnnouncementsParams {
  dashboard: DashboardPayload | null;
  setDashboard: SetDashboard;
  setUpdatesMap: React.Dispatch<React.SetStateAction<Partial<Record<AppId, AppUpdateStatus>>>>;
  showTransientNote: (msg: string) => void;
  setErrorMsg: (msg: string | null) => void;
  setModelSquareTarget: (target: ModelSquareTarget) => void;
  setModelModalApp: (app: AppId | null) => void;
}

export function useUpdatesAndAnnouncements({
  dashboard,
  setDashboard,
  setUpdatesMap,
  showTransientNote,
  setErrorMsg,
  setModelSquareTarget,
  setModelModalApp,
}: UseUpdatesAndAnnouncementsParams) {
  const [announcements, setAnnouncements] = useState<TakoAnnouncement[]>([]);
  const [announcementsLoading, setAnnouncementsLoading] = useState(false);
  const [showAnnouncementDrawer, setShowAnnouncementDrawer] = useState(false);
  const [announcementDetail, setAnnouncementDetail] = useState<TakoAnnouncement | null>(null);
  const [announcementPopup, setAnnouncementPopup] = useState<TakoAnnouncement | null>(null);
  const [dismissedBannerIds, setDismissedBannerIds] = useState<Set<string>>(() => new Set());
  const announcementPopupShownRef = useRef(false);
  const lastAnnouncementBaseUrlRef = useRef<string | null>(null);

  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [selfUpdate, setSelfUpdate] = useState<SelfUpdateInfo | null>(null);
  const [selfUpdateStatus, setSelfUpdateStatus] = useState<SelfUpdateStatus>("idle");
  const [selfUpdateProgress, setSelfUpdateProgress] = useState<SelfUpdateProgress | null>(null);
  const [selfUpdateError, setSelfUpdateError] = useState<string | null>(null);
  const [lastCheckedAt, setLastCheckedAt] = useState<string | null>(null);
  const lastCheckTsRef = useRef<number>(0);
  const updateCheckInFlightRef = useRef<boolean>(false);

  const selfUpdateNoteLines = useMemo(
    () => parseReleaseNotesLines(selfUpdate?.notes),
    [selfUpdate?.notes],
  );

  const loadAnnouncements = useCallback(async (forceRefresh = false) => {
    setAnnouncementsLoading(true);
    try {
      const items = await api.fetchTakoAnnouncements(forceRefresh);
      setAnnouncements(Array.isArray(items) ? items : []);
    } catch {
      if (isBrowserPreview()) {
        setAnnouncements((prev) =>
          prev.length === 0 ? browserPreviewAnnouncements() : prev,
        );
      }
    } finally {
      setAnnouncementsLoading(false);
    }
  }, []);

  const currentBaseUrl = dashboard?.state.baseUrl?.trim() ?? "";

  useEffect(() => {
    if (!currentBaseUrl) {
      if (lastAnnouncementBaseUrlRef.current === null) {
        lastAnnouncementBaseUrlRef.current = "";
        void loadAnnouncements(false);
      }
      return;
    }
    if (lastAnnouncementBaseUrlRef.current === currentBaseUrl) return;
    const switchedHost =
      lastAnnouncementBaseUrlRef.current !== null &&
      lastAnnouncementBaseUrlRef.current !== "" &&
      lastAnnouncementBaseUrlRef.current !== currentBaseUrl;
    lastAnnouncementBaseUrlRef.current = currentBaseUrl;
    if (switchedHost) {
      announcementPopupShownRef.current = false;
      setDismissedBannerIds(new Set());
      setAnnouncementPopup(null);
    }
    void loadAnnouncements(switchedHost);
  }, [currentBaseUrl, loadAnnouncements]);

  const publishedAnnouncements = useMemo(
    () => announcements.filter((item) => isAnnouncementPublished(item)),
    [announcements],
  );

  const readAnnouncementIds = useMemo(
    () =>
      new Set(
        (dashboard?.state.readAnnouncementIds ?? [])
          .map((id) => id.trim().toLowerCase())
          .filter(Boolean),
      ),
    [dashboard?.state.readAnnouncementIds],
  );

  const unreadAnnouncements = useMemo(
    () =>
      dashboard
        ? publishedAnnouncements.filter(
            (item) => !isAnnouncementRead(item, readAnnouncementIds),
          )
        : [],
    [dashboard, publishedAnnouncements, readAnnouncementIds],
  );

  const markAnnouncementsRead = useCallback(
    async (ids: string[]) => {
      const clean = Array.from(
        new Set(ids.map((id) => id.trim().toLowerCase()).filter(Boolean)),
      );
      if (clean.length === 0) return;
      setDashboard((prev) => {
        if (!prev) return prev;
        const merged = new Set(
          (prev.state.readAnnouncementIds ?? [])
            .map((id) => id.trim().toLowerCase())
            .filter(Boolean),
        );
        clean.forEach((id) => merged.add(id));
        return {
          ...prev,
          state: { ...prev.state, readAnnouncementIds: Array.from(merged) },
        };
      });
      try {
        const nextState = await api.markAnnouncementsRead(clean);
        if (nextState && typeof nextState === "object") {
          setDashboard((prev) => (prev ? { ...prev, state: nextState } : prev));
        }
      } catch {
        // ignore
      }
    },
    [setDashboard],
  );

  const handleAnnouncementQuickAction = useCallback(
    (action: TakoAnnouncementAction) => {
      setShowAnnouncementDrawer(false);
      setAnnouncementDetail(null);
      setAnnouncementPopup(null);
      const url = action.url?.trim() ?? "";
      if (url && /^https?:\/\//i.test(url)) {
        try {
          if (isTauri()) {
            void api.openUrl(url);
            return;
          }
        } catch {
          // fallback
        }
        window.open(url, "_blank", "noopener,noreferrer");
        return;
      }
      const harnesses = (action.targetHarnesses ?? []).map((h) => h.trim().toLowerCase());
      const mappedApp: AppId = harnesses.includes("claude")
        ? "claude"
        : harnesses.includes("codex")
          ? "codex"
          : harnesses.includes("antigravity")
            ? "antigravity"
            : harnesses.includes("workbuddy")
              ? "workbuddy"
              : "dsh-tako";
      setModelSquareTarget(mappedApp);
      setModelModalApp(mappedApp);
    },
    [setModelModalApp, setModelSquareTarget],
  );

  useEffect(() => {
    if (announcementPopupShownRef.current || !dashboard) return;
    if (!dashboard.account.loggedIn && !isBrowserPreview()) return;
    if (publishedAnnouncements.length === 0) return;
    const popup = publishedAnnouncements.find((item) =>
      isAnnouncementPopupEligible(item, readAnnouncementIds),
    );
    if (popup) {
      announcementPopupShownRef.current = true;
      setAnnouncementPopup(popup);
    }
  }, [dashboard, publishedAnnouncements, readAnnouncementIds]);

  const bannerAnnouncement = useMemo(
    () =>
      unreadAnnouncements.find(
        (item) => !dismissedBannerIds.has(announcementReadKey(item)),
      ) ?? null,
    [unreadAnnouncements, dismissedBannerIds],
  );

  const applySelfUpdateCheckResult = useCallback((res: SelfUpdateCheckResult) => {
    setSelfUpdateError(null);
    if (res.available && res.version) {
      setSelfUpdate({ version: res.version, notes: res.notes, source: res.source });
      setSelfUpdateStatus((prev) =>
        prev === "downloading" || prev === "installing" ? prev : "available",
      );
    } else {
      setSelfUpdate(null);
      setSelfUpdateStatus((prev) =>
        prev === "downloading" || prev === "installing" ? prev : "latest",
      );
    }
  }, []);

  const runUpdateChecks = useCallback(
    async (silent = false) => {
      if (updateCheckInFlightRef.current) return;
      updateCheckInFlightRef.current = true;
      lastCheckTsRef.current = Date.now();
      setCheckingUpdates(true);
      if (!silent) {
        setSelfUpdateStatus((prev) =>
          prev === "downloading" || prev === "installing" ? prev : "checking",
        );
        setSelfUpdateError(null);
      }
      try {
        const [manifestRes, selfRes] = await Promise.allSettled([
          api.checkAppUpdates(),
          api.checkSelfUpdateSmart(),
        ]);
        if (manifestRes.status === "fulfilled") {
          const map: Partial<Record<AppId, AppUpdateStatus>> = {};
          for (const item of manifestRes.value.updates) map[item.appId] = item;
          setUpdatesMap(map);
        } else if (!silent) {
          setErrorMsg(`检查客户端更新失败：${String(manifestRes.reason)}`);
        }
        if (selfRes.status === "fulfilled") {
          applySelfUpdateCheckResult(selfRes.value);
        } else {
          setSelfUpdateStatus((prev) =>
            prev === "downloading" || prev === "installing" ? prev : silent ? "idle" : "error",
          );
          if (!silent) setSelfUpdateError(String(selfRes.reason));
        }
        lastCheckTsRef.current = Date.now();
        setLastCheckedAt(formatTimeHHMM());
        if (!silent) {
          const selfAvail = selfRes.status === "fulfilled" && Boolean(selfRes.value.available);
          const appUpdCount =
            manifestRes.status === "fulfilled"
              ? manifestRes.value.updates.filter((u) => u.installed && u.hasUpdate).length
              : 0;
          const totalAvail = (selfAvail ? 1 : 0) + appUpdCount;
          if (totalAvail > 0) showTransientNote(`检测到 ${totalAvail} 项可用更新`);
          else if (manifestRes.status === "fulfilled" && selfRes.status === "fulfilled") {
            showTransientNote("当前已是最新版本");
          }
        }
      } finally {
        updateCheckInFlightRef.current = false;
        setCheckingUpdates(false);
      }
    },
    [applySelfUpdateCheckResult, setErrorMsg, setUpdatesMap, showTransientNote],
  );

  useEffect(() => {
    const unlistenSelfProgressPromise = listen<SelfUpdateProgressEvent>(
      "self-update-progress",
      (event) => {
        const { stage, downloaded, total } = event.payload;
        if (stage === "started") {
          setSelfUpdateStatus("downloading");
          setSelfUpdateProgress({ downloaded: 0, total, percent: 4 });
        } else if (stage === "progress") {
          const pct =
            total && total > 0
              ? Math.min(96, Math.max(4, Math.round((downloaded / total) * 96)))
              : Math.min(90, Math.round(4 + downloaded / 524_288));
          setSelfUpdateStatus("downloading");
          setSelfUpdateProgress({ downloaded, total, percent: pct });
        } else if (stage === "finished") {
          setSelfUpdateStatus("installing");
          setSelfUpdateProgress({ downloaded, total: total ?? downloaded, percent: 100 });
        }
      },
    );

    const unlistenSelfStatusPromise = listen<SelfUpdateCheckResult>(
      "self-update-status",
      (event) => {
        applySelfUpdateCheckResult(event.payload);
        lastCheckTsRef.current = Date.now();
        setLastCheckedAt(formatTimeHHMM());
      },
    );

    const unlistenUpdatesPromise = listen("request-check-updates", () => {
      void runUpdateChecks(false);
    });

    return () => {
      void unlistenSelfProgressPromise.then((fn) => fn());
      void unlistenSelfStatusPromise.then((fn) => fn());
      void unlistenUpdatesPromise.then((fn) => fn());
    };
  }, [applySelfUpdateCheckResult, runUpdateChecks]);

  const handleInstallSelfUpdate = async () => {
    if (!selfUpdate || selfUpdateStatus === "downloading" || selfUpdateStatus === "installing") {
      return;
    }
    setSelfUpdateStatus("downloading");
    setSelfUpdateError(null);
    setSelfUpdateProgress({ downloaded: 0, total: null, percent: 2 });
    try {
      await api.installSelfUpdate();
      setSelfUpdateStatus("installing");
    } catch (err) {
      const msg = String(err);
      setSelfUpdateStatus("error");
      setSelfUpdateError(msg);
      setErrorMsg(`Tako Switch 更新失败：${msg}`);
    }
  };

  const requestSelfUpdate = () => {
    void handleInstallSelfUpdate();
  };

  return {
    publishedAnnouncements,
    readAnnouncementIds,
    unreadAnnouncements,
    announcementsLoading,
    showAnnouncementDrawer,
    setShowAnnouncementDrawer,
    announcementDetail,
    setAnnouncementDetail,
    announcementPopup,
    setAnnouncementPopup,
    bannerAnnouncement,
    setDismissedBannerIds,
    markAnnouncementsRead,
    handleAnnouncementQuickAction,
    loadAnnouncements,
    checkingUpdates,
    selfUpdate,
    selfUpdateStatus,
    selfUpdateProgress,
    selfUpdateError,
    selfUpdateNoteLines,
    lastCheckedAt,
    lastCheckTsRef,
    runUpdateChecks,
    handleInstallSelfUpdate,
    requestSelfUpdate,
  };
}
