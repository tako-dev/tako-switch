import { ExternalLink } from "lucide-react";
import {
  api,
  type CliToolId,
  type CliToolSnapshot,
  type ClientModelOption,
} from "../lib/api";
import { DEFAULT_TAKO_ORIGIN } from "../lib/growth";
import type { PlazaCurrency, TokenUnit } from "../lib/plaza-pricing";

const TAKO_WEB_PRICING_URL = `${DEFAULT_TAKO_ORIGIN}/pricing`;
const AIHOT_LEADERBOARD_URL = "https://aihot.news/leaderboard";

export interface ParetoBoardViewProps {
  models?: ClientModelOption[];
  loading?: boolean;
  searchQuery?: string;
  currency?: PlazaCurrency;
  tokenUnit?: TokenUnit;
  isSimpleMode?: boolean;
  simpleDefaultIds?: ReadonlySet<string>;
  cliTools?: CliToolSnapshot[];
  copiedId?: string | null;
  onChangeCurrency?: (next: PlazaCurrency) => void;
  onChangeTokenUnit?: (next: TokenUnit) => void;
  onCopyId?: (modelId: string) => void;
  onQuickApplyCli?: (
    toolId: CliToolId,
    modelId: string,
    launchNow: boolean,
  ) => void;
  onRefresh?: () => void;
}

export function ParetoBoardView(_props: ParetoBoardViewProps) {
  return (
    <div
      data-testid="pareto-board-view"
      className="flex-1 min-w-0 min-h-0 flex items-center justify-center p-6 bg-[var(--bg-canvas)]/35"
    >
      <div className="max-w-[420px] w-full rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-card)] flex flex-col gap-3 text-center">
        <div className="text-[13.5px] font-semibold text-[var(--text-primary)]">
          完整模型评测与榜单已迁至网页版模型广场
        </div>
        <p className="text-[12px] leading-relaxed text-[var(--text-secondary)]">
          桌面端聚焦快速搜模型、查看价格与上下文窗口并一键应用到客户端；如需查看完整综合评测榜，请前往主站模型广场。
        </p>
        <div className="flex items-center justify-center gap-2 pt-1">
          <button
            type="button"
            onClick={() => void api.openUrl(TAKO_WEB_PRICING_URL)}
            className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer transition"
          >
            <span>打开主站模型广场</span>
            <ExternalLink className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={() => void api.openUrl(AIHOT_LEADERBOARD_URL)}
            className="h-8 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer transition"
          >
            <span>AIHOT 能力榜</span>
            <ExternalLink className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>
    </div>
  );
}
