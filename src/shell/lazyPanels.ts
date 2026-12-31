import { lazy } from "react";

export const PlansAndLedgerPanel = lazy(() =>
  import("../components/plans/PlansAndLedgerPanel").then((m) => ({
    default: m.PlansAndLedgerPanel,
  })),
);
export const UsageLedgerView = lazy(() =>
  import("../components/plans/UsageLedgerView").then((m) => ({
    default: m.UsageLedgerView,
  })),
);
export const ModulesBoxPanel = lazy(() =>
  import("../components/modules/ModulesBoxPanel").then((m) => ({
    default: m.ModulesBoxPanel,
  })),
);
export const CliToolDetailPanel = lazy(() =>
  import("../components/CliToolDetailPanel").then((m) => ({
    default: m.CliToolDetailPanel,
  })),
);
export const GeneralSettingsPanel = lazy(() =>
  import("../components/GeneralSettingsPanel").then((m) => ({
    default: m.GeneralSettingsPanel,
  })),
);
export const GrowthPanel = lazy(() =>
  import("../components/GrowthPanel").then((m) => ({
    default: m.GrowthPanel,
  })),
);
export const IdePluginsPanel = lazy(() =>
  import("../components/IdePluginsPanel").then((m) => ({
    default: m.IdePluginsPanel,
  })),
);
export const ExtensionsHubPanel = lazy(() =>
  import("../components/ExtensionsHubPanel").then((m) => ({
    default: m.ExtensionsHubPanel,
  })),
);
export const McpCenterPanel = lazy(() =>
  import("../components/McpCenterPanel").then((m) => ({
    default: m.McpCenterPanel,
  })),
);
export const ModelPickerModal = lazy(() =>
  import("../components/ModelPickerModal").then((m) => ({
    default: m.ModelPickerModal,
  })),
);
export const CloudSeatsPanel = lazy(() =>
  import("../components/CloudSeatsPanel").then((m) => ({
    default: m.CloudSeatsPanel,
  })),
);
export const RemoteSyncPanel = lazy(() =>
  import("../components/RemoteSyncPanel").then((m) => ({
    default: m.RemoteSyncPanel,
  })),
);
export const WebPagePanel = lazy(() =>
  import("../components/WebPagePanel").then((m) => ({
    default: m.WebPagePanel,
  })),
);
export const DoctorHarnessDrawer = lazy(() =>
  import("../components/doctor/DoctorHarnessDrawer").then((m) => ({
    default: m.DoctorHarnessDrawer,
  })),
);
export const FeedbackModal = lazy(() =>
  import("../components/FeedbackModal").then((m) => ({
    default: m.FeedbackModal,
  })),
);
export const NetworkDiagnosticsModal = lazy(() =>
  import("../components/NetworkDiagnosticsModal").then((m) => ({
    default: m.NetworkDiagnosticsModal,
  })),
);
