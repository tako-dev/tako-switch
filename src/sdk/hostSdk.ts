import {
  createContext,
  createElement,
  useContext,
  type ReactNode,
} from "react";

export const HOST_SDK_VERSION = "1.0" as const;

export type HostUiMode = "simple" | "developer";
export type DoctorDrawerTab = "import-doc" | "client-doctor";

export interface HostSdkContextValue {
  readonly sdkVersion: typeof HOST_SDK_VERSION;
  readonly uiMode: HostUiMode;
  readonly loggedIn: boolean;
  readonly notify: (msg: string) => void;
  readonly openExternalUrl: (url: string) => void;
  readonly navigateToRoute: (route: string) => void;
  readonly openDoctorDrawer: (initialTab?: DoctorDrawerTab) => void;
}

const noop = () => {};

const DEFAULT_HOST_SDK: HostSdkContextValue = Object.freeze({
  sdkVersion: HOST_SDK_VERSION,
  uiMode: "simple",
  loggedIn: false,
  notify: noop,
  openExternalUrl: (url: string) => {
    if (typeof window !== "undefined" && /^https?:\/\//i.test(url)) {
      window.open(url, "_blank", "noopener,noreferrer");
    }
  },
  navigateToRoute: noop,
  openDoctorDrawer: noop,
});

export const HostSdkContext =
  createContext<HostSdkContextValue>(DEFAULT_HOST_SDK);

export interface HostSdkProviderProps {
  value: Omit<HostSdkContextValue, "sdkVersion"> & {
    sdkVersion?: typeof HOST_SDK_VERSION;
  };
  children: ReactNode;
}

/**
 * 隔离动态模块视图与根 AppShell 的版本化窄口 HostSDK Provider。
 * 模块只能通过此上下文访问白名单能力，无法触碰根壳内部状态或凭据。
 */
export function HostSdkProvider({ value, children }: HostSdkProviderProps) {
  const normalized: HostSdkContextValue = {
    sdkVersion: HOST_SDK_VERSION,
    uiMode: value.uiMode,
    loggedIn: value.loggedIn,
    notify: value.notify,
    openExternalUrl: value.openExternalUrl,
    navigateToRoute: value.navigateToRoute,
    openDoctorDrawer: value.openDoctorDrawer,
  };

  return createElement(HostSdkContext.Provider, { value: normalized }, children);
}

export function useHostSdk(): HostSdkContextValue {
  return useContext(HostSdkContext);
}
