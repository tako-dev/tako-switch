import type { Dispatch, SetStateAction } from "react";
import type { DashboardPayload } from "../../lib/api";

export type SelfUpdateStatus =
  | "idle"
  | "checking"
  | "latest"
  | "available"
  | "downloading"
  | "installing"
  | "error";

export interface SelfUpdateInfo {
  version: string;
  notes: string | null;
  source: string;
}

export interface SelfUpdateProgress {
  downloaded: number;
  total: number | null;
  percent: number;
}

export const SELF_UPDATE_INTERVAL_MS = 30 * 60 * 1000;
export const FOCUS_RECHECK_THRESHOLD_MS = 10 * 60 * 1000;

export const NON_CLIENT_ROUTES = new Set<string>([
  "overview",
  "plans",
  "usage",
  "modules",
  "general",
  "remote",
  "mcp",
  "webpage",
  "extensions",
  "growth",
  "ide-plugins",
  "model-square",
  "cloud-seats",
]);

export type SetDashboard = Dispatch<SetStateAction<DashboardPayload | null>>;
export type LoadDashboardFn = (refreshAccount: boolean) => Promise<DashboardPayload | null>;
