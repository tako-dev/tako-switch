import type { ClientModelOption } from "./api";

const labels: Record<string, string> = {
  none: "关闭", minimal: "最低", low: "低", medium: "中", high: "高", xhigh: "极高", max: "最高",
};

type EffortModel = Pick<ClientModelOption, "id" | "effortLevels" | "reasoningDeclared" | "defaultReasoningLevel">;

function wireLevel(level: string) {
  return level === "off" ? "none" : level;
}

export function traexEfforts(model?: EffortModel) {
  const declared = model?.reasoningDeclared || model?.effortLevels?.length;
  const levels = declared && model ? model.effortLevels : ["low", "medium", "high", "xhigh"];
  return [...new Set(levels.map(wireLevel))]
    .filter((level) => Object.hasOwn(labels, level))
    .map((id) => ({ id, label: labels[id] }));
}

export function traexModelPatch(model: EffortModel, current?: string | null) {
  const options = traexEfforts(model);
  const effort = [model.defaultReasoningLevel, current, "medium", "high"]
    .map((level) => wireLevel(level ?? ""))
    .find((level) => options.some((option) => option.id === level)) ?? options[0]?.id;
  return { model: model.id, effort };
}
