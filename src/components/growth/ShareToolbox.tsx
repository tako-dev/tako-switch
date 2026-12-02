import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  ClipboardCopy,
  Download,
  ExternalLink,
  FolderOpen,
  Image as ImageIcon,
  Loader2,
  ShieldCheck,
  X,
} from "lucide-react";
import {
  api,
  type AccountStatus,
  type DesktopReferral,
  type DesktopUsage,
} from "../../lib/api";
import {
  buildInviteLink,
  buildShareCopy,
  copyTextWithFallback,
  hasUsageActivity,
  normalizeOrigin,
  type ShareCopyStyle,
} from "../../lib/growth";
import {
  blobToBase64,
  buildPosterViewModel,
  canvasToPngBlob,
  DEFAULT_POSTER_PRIVACY,
  POSTER_HEIGHT,
  POSTER_WIDTH,
  renderPosterToCanvas,
  tryCopyPngBlobToClipboard,
  type PosterPrivacyOptions,
} from "../../lib/share-poster";
import { ToggleSwitch } from "../UiPrimitives";

interface ShareToolboxProps {
  usage: DesktopUsage | null;
  referral: DesktopReferral | null;
  account?: AccountStatus | null;
  baseUrl?: string | null;
  days: 7 | 30;
  autoOpenPoster?: boolean;
  onAutoOpenPosterHandled?: () => void;
  onToast: (message: string) => void;
}

const COPY_STYLE_ITEMS: { id: ShareCopyStyle; label: string; desc: string }[] = [
  { id: "concise", label: "简洁安利版", desc: "适合微信私聊 / 群聊一句话安利" },
  { id: "report", label: "战报数据版", desc: "带上本周请求次数与主力模型" },
  { id: "geek", label: "极客短句版", desc: "突出多模型统一 Key + 6 合 1 MCP" },
];

export function ShareToolbox({
  usage,
  referral,
  account,
  baseUrl,
  days,
  autoOpenPoster = false,
  onAutoOpenPosterHandled,
  onToast,
}: ShareToolboxProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [copiedStyle, setCopiedStyle] = useState<ShareCopyStyle | null>(null);
  const [manualText, setManualText] = useState<string | null>(null);
  const [posterOpen, setPosterOpen] = useState(false);
  const [privacy, setPrivacy] = useState<PosterPrivacyOptions>(DEFAULT_POSTER_PRIVACY);
  const [exporting, setExporting] = useState<"copy" | "save" | null>(null);
  const [savedPath, setSavedPath] = useState<string | null>(null);
  const [posterError, setPosterError] = useState<string | null>(null);

  const menuRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);

  const canGeneratePoster = Boolean(usage && referral && hasUsageActivity(usage));
  const inviteLinkForCopy = useMemo(() => {
    if (!referral?.code) return `${normalizeOrigin(baseUrl)}/sign-up`;
    return buildInviteLink(baseUrl, referral.code, "copy", referral.signUpPath);
  }, [baseUrl, referral?.code, referral?.signUpPath]);

  const posterVm = useMemo(() => {
    if (!usage || !referral) return null;
    return buildPosterViewModel({
      usage,
      referral,
      account,
      privacy,
      baseUrl,
    });
  }, [usage, referral, account, privacy, baseUrl]);

  useEffect(() => {
    if (!autoOpenPoster) return;
    if (canGeneratePoster) {
      setPosterOpen(true);
      setSavedPath(null);
      setPosterError(null);
      onAutoOpenPosterHandled?.();
    } else if (usage && referral) {
      onToast("还没有用量记录，先在首页体验 Tako 后再生成战报");
      onAutoOpenPosterHandled?.();
    }
  }, [autoOpenPoster, canGeneratePoster, usage, referral, onAutoOpenPosterHandled, onToast]);

  // Close copy dropdown on outside click
  useEffect(() => {
    if (!menuOpen) return;
    const onPointerDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    return () => window.removeEventListener("mousedown", onPointerDown);
  }, [menuOpen]);

  // Capture Escape inside poster modal before App-level back-to-home listener
  useEffect(() => {
    if (!posterOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setPosterOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [posterOpen]);

  // Render canvas whenever poster modal opens or privacy toggles change
  useEffect(() => {
    if (!posterOpen || !posterVm || !canvasRef.current) return;
    renderPosterToCanvas(canvasRef.current, posterVm);
  }, [posterOpen, posterVm]);

  const handleCopyStyle = async (style: ShareCopyStyle) => {
    setMenuOpen(false);
    const copy = buildShareCopy(style, {
      link: inviteLinkForCopy,
      program: referral?.program,
      usage,
      days,
    });
    const ok = await copyTextWithFallback(copy);
    if (ok) {
      setManualText(null);
      setCopiedStyle(style);
      window.setTimeout(() => setCopiedStyle((prev) => (prev === style ? null : prev)), 1800);
      onToast("安利文案已复制，直接粘贴发给好友即可");
      void api.trackGrowthShare("copy_text");
    } else {
      setManualText(copy);
      onToast("自动复制受限，请选中下方文案按 ⌘C / Ctrl+C 复制");
    }
  };

  const savePosterFallback = async (blob: Blob, fromCopyFallback: boolean) => {
    const base64 = await blobToBase64(blob);
    const fullPath = await api.saveSharePoster(base64);
    setSavedPath(fullPath);
    onToast(
      fromCopyFallback
        ? "当前系统不支持直接复制图片，已自动保存 PNG 到下载目录"
        : "战报海报已保存到下载目录",
    );
    void api.trackGrowthShare("poster_save");
  };

  const handleCopyPosterImage = async () => {
    if (!canvasRef.current || exporting) return;
    setExporting("copy");
    setPosterError(null);
    try {
      const blob = await canvasToPngBlob(canvasRef.current);
      const copied = await tryCopyPngBlobToClipboard(blob);
      if (copied) {
        onToast("战报图片已复制到剪贴板，可直接粘贴到微信或朋友圈");
        void api.trackGrowthShare("poster_copy");
      } else {
        await savePosterFallback(blob, true);
      }
    } catch (err) {
      setPosterError(err instanceof Error ? err.message : String(err));
    } finally {
      setExporting(null);
    }
  };

  const handleSavePosterPng = async () => {
    if (!canvasRef.current || exporting) return;
    setExporting("save");
    setPosterError(null);
    try {
      const blob = await canvasToPngBlob(canvasRef.current);
      await savePosterFallback(blob, false);
    } catch (err) {
      setPosterError(err instanceof Error ? err.message : String(err));
    } finally {
      setExporting(null);
    }
  };

  const handleRevealSaved = async () => {
    if (!savedPath) return;
    try {
      await api.revealPath(savedPath);
    } catch (err) {
      setPosterError(err instanceof Error ? err.message : String(err));
    }
  };

  const webReferralUrl = `${normalizeOrigin(baseUrl)}/referral-program`;

  return (
    <>
      <section
        data-testid="growth-share-toolbox"
        className="tako-card-surface border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-card)] px-[var(--density-card-px)] py-[var(--density-card-py)] flex flex-col gap-2.5 min-w-0"
      >
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <div className="flex items-center gap-2 flex-wrap">
            {/* Copy Share Copy Dropdown */}
            <div className="relative" ref={menuRef}>
              <button
                type="button"
                data-testid="growth-copy-text-trigger"
                disabled={!referral}
                onClick={() => setMenuOpen((prev) => !prev)}
                className="h-[31px] px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-50"
              >
                {copiedStyle ? (
                  <Check className="h-3.5 w-3.5" />
                ) : (
                  <ClipboardCopy className="h-3.5 w-3.5" />
                )}
                <span>{copiedStyle ? "已复制安利文案" : "复制安利文案"}</span>
                <ChevronDown className="h-3.5 w-3.5 opacity-85" />
              </button>

              {menuOpen && (
                <div
                  data-testid="growth-copy-text-menu"
                  className="absolute left-0 top-full mt-1.5 z-30 w-[264px] rounded-[10px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-1.5 flex flex-col gap-1"
                >
                  {COPY_STYLE_ITEMS.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      data-testid={`growth-copy-style-${item.id}`}
                      onClick={() => void handleCopyStyle(item.id)}
                      className="w-full text-left rounded-[7px] px-2.5 py-2 hover:bg-[var(--bg-subtle)] transition cursor-pointer"
                    >
                      <div className="text-[12px] font-medium text-[var(--text-primary)]">
                        {item.label}
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                        {item.desc}
                      </div>
                    </button>
                  ))}
                </div>
              )}
            </div>

            {/* Generate Usage Poster Button */}
            <button
              type="button"
              data-testid="growth-open-poster"
              disabled={!canGeneratePoster}
              title={
                canGeneratePoster
                  ? "本地生成可脱敏的用量战报海报"
                  : "有用量后可生成"
              }
              onClick={() => {
                setSavedPath(null);
                setPosterError(null);
                setPosterOpen(true);
              }}
              className="h-[31px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] hover:border-[var(--border-strong)] text-[12px] font-medium text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
            >
              <ImageIcon className="h-3.5 w-3.5 text-[var(--accent)]" />
              <span>生成用量战报</span>
            </button>

            {/* Open Web Referral Page */}
            <button
              type="button"
              data-testid="growth-open-web-referral"
              onClick={() => void api.openUrl(webReferralUrl)}
              className="h-[31px] px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 transition cursor-pointer"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>打开 Web 返利页</span>
            </button>
          </div>

          <span className="text-[11px] text-[var(--text-muted)]">
            名额兑换与余额划转请前往 Web 返利页操作
          </span>
        </div>

        {manualText && (
          <div className="rounded-[8px] border border-[var(--warning-border)] bg-[var(--warning-soft)]/70 p-2 flex flex-col gap-1">
            <span className="text-[11px] text-[var(--warning)]">
              请手动全选复制安利文案：
            </span>
            <textarea
              readOnly
              rows={2}
              value={manualText}
              onFocus={(e) => e.currentTarget.select()}
              className="w-full p-2 rounded border border-[var(--border)] bg-[var(--bg-card)] text-[11.5px] text-[var(--text-primary)] resize-none"
            />
          </div>
        )}
      </section>

      {/* Poster Preview & Privacy Modal */}
      {posterOpen && posterVm && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="生成用量战报海报"
          data-testid="growth-poster-modal"
          data-poster-usage-text={posterVm.usageTexts.join(" | ")}
          data-poster-all-text={posterVm.allVisibleText}
          data-poster-qr-url={posterVm.qrUrl}
          className="fixed inset-0 z-50 bg-[var(--backdrop)] backdrop-blur-[2px] flex items-center justify-center p-4"
          onClick={(e) => {
            if (e.target === e.currentTarget) setPosterOpen(false);
          }}
        >
          <div className="w-full max-w-[700px] max-h-[90vh] overflow-y-auto subtle-scroll rounded-[14px] border border-[var(--border)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-4 flex flex-col gap-3">
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2 min-w-0">
                <span className="h-7 w-7 rounded-[8px] bg-[var(--accent-soft)] text-[var(--accent)] inline-flex items-center justify-center shrink-0">
                  <ImageIcon className="h-4 w-4" />
                </span>
                <div className="min-w-0">
                  <h3 className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
                    用量战报海报
                  </h3>
                  <p className="text-[11px] text-[var(--text-muted)]">
                    纯本地 Canvas 渲染 · 1080×1350 高清竖版，适合微信 / 朋友圈分享
                  </p>
                </div>
              </div>
              <button
                type="button"
                data-testid="growth-poster-close"
                onClick={() => setPosterOpen(false)}
                aria-label="关闭弹窗"
                className="h-7 w-7 rounded-[7px] hover:bg-[var(--bg-subtle)] text-[var(--text-secondary)] inline-flex items-center justify-center cursor-pointer"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="grid grid-cols-1 sm:grid-cols-[260px_1fr] gap-4 items-start">
              {/* Scaled Live Canvas Preview */}
              <div className="rounded-[12px] border border-[var(--border)] bg-[#0F1326] p-2 flex items-center justify-center">
                <canvas
                  ref={canvasRef}
                  width={POSTER_WIDTH}
                  height={POSTER_HEIGHT}
                  data-testid="growth-poster-canvas"
                  className="w-full max-w-[244px] h-auto rounded-[8px] block"
                />
              </div>

              {/* Privacy Controls & Export Actions */}
              <div className="flex flex-col gap-3 min-w-0">
                <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-subtle)]/50 p-3 flex flex-col gap-2.5">
                  <div className="flex items-center gap-1.5 text-[12px] font-semibold text-[var(--text-primary)]">
                    <ShieldCheck className="h-3.5 w-3.5 text-[var(--success)]" />
                    <span>隐私脱敏选项</span>
                  </div>

                  <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[12px] font-medium text-[var(--text-primary)]">
                        显示具体金额
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        默认关闭，隐藏消耗金额，仅保留趋势相对高度
                      </div>
                    </div>
                    <ToggleSwitch
                      checked={privacy.showCost}
                      ariaLabel="海报显示具体金额"
                      testId="poster-toggle-cost"
                      onChange={(next) =>
                        setPrivacy((p) => ({ ...p, showCost: next }))
                      }
                    />
                  </div>

                  <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[12px] font-medium text-[var(--text-primary)]">
                        显示请求次数
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        关闭后改为展示活跃天数
                      </div>
                    </div>
                    <ToggleSwitch
                      checked={privacy.showRequests}
                      ariaLabel="海报显示请求次数"
                      testId="poster-toggle-requests"
                      onChange={(next) =>
                        setPrivacy((p) => ({ ...p, showRequests: next }))
                      }
                    />
                  </div>

                  <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[12px] font-medium text-[var(--text-primary)]">
                        显示具体模型名
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        关闭后仅显示厂商（如 Anthropic / OpenAI）
                      </div>
                    </div>
                    <ToggleSwitch
                      checked={privacy.showModelName}
                      ariaLabel="海报显示具体模型名"
                      testId="poster-toggle-model-name"
                      onChange={(next) =>
                        setPrivacy((p) => ({ ...p, showModelName: next }))
                      }
                    />
                  </div>

                  <div className="flex items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[12px] font-medium text-[var(--text-primary)]">
                        显示脱敏昵称
                      </div>
                      <div className="text-[11px] text-[var(--text-muted)]">
                        默认显示「一位 Tako 用户」，开启后仅显示首字 + ***
                      </div>
                    </div>
                    <ToggleSwitch
                      checked={privacy.showNickname}
                      ariaLabel="海报显示脱敏昵称"
                      testId="poster-toggle-nickname"
                      onChange={(next) =>
                        setPrivacy((p) => ({ ...p, showNickname: next }))
                      }
                    />
                  </div>

                  <p className="text-[11px] text-[var(--text-muted)] pt-1 border-t border-[var(--border)]">
                    钱包余额、API 密钥（cr_）、用户 ID、邮箱与设备名永远不会写入海报。
                  </p>
                </div>

                {posterError && (
                  <div className="rounded-[8px] border border-[var(--danger)]/30 bg-[var(--danger-soft)] px-2.5 py-1.5 text-[11.5px] text-[var(--danger)]">
                    {posterError}
                  </div>
                )}

                {savedPath && (
                  <div
                    data-testid="growth-poster-saved-notice"
                    className="rounded-[8px] border border-[var(--success-border)] bg-[var(--success-soft)] px-2.5 py-2 flex items-center justify-between gap-2 text-[11.5px] text-[var(--success)]"
                  >
                    <span className="truncate" title={savedPath}>
                      已保存：{savedPath}
                    </span>
                    <button
                      type="button"
                      data-testid="growth-poster-reveal"
                      onClick={() => void handleRevealSaved()}
                      className="inline-flex items-center gap-1 font-medium underline shrink-0 cursor-pointer"
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      <span>在文件夹中显示</span>
                    </button>
                  </div>
                )}

                <div className="flex items-center gap-2 pt-1">
                  <button
                    type="button"
                    data-testid="growth-poster-copy"
                    disabled={exporting !== null}
                    onClick={() => void handleCopyPosterImage()}
                    className="flex-1 h-[34px] px-3 rounded-[9px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12.5px] font-medium inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-50"
                  >
                    {exporting === "copy" ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <ClipboardCopy className="h-3.5 w-3.5" />
                    )}
                    <span>复制图片</span>
                  </button>
                  <button
                    type="button"
                    data-testid="growth-poster-save"
                    disabled={exporting !== null}
                    onClick={() => void handleSavePosterPng()}
                    className="flex-1 h-[34px] px-3 rounded-[9px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12.5px] font-medium text-[var(--text-primary)] inline-flex items-center justify-center gap-1.5 transition cursor-pointer disabled:opacity-50"
                  >
                    {exporting === "save" ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    ) : (
                      <Download className="h-3.5 w-3.5" />
                    )}
                    <span>保存 PNG</span>
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
