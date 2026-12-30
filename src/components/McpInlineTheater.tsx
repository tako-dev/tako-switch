import { useEffect, useRef, useState } from "react";
import {
  Brain,
  Check,
  Copy,
  Film,
  Globe,
  Headphones,
  Image as ImageIcon,
  Loader2,
  Pause,
  Play,
  SplitSquareHorizontal,
  Zap,
} from "lucide-react";
import { api, type LiveDemoResult, type McpToolsConfig } from "../lib/api";

export type McpToolKey = "image" | "video" | "audio" | "search" | "consult";
type TheaterMode = "showcase" | "live";
type AudioEmotionKey = "warm" | "lively" | "radio";

interface McpInlineTheaterProps {
  open: boolean;
  activeTab: McpToolKey;
  mcp: McpToolsConfig | null;
  savingMcp: boolean;
  loggedIn: boolean;
  loggingIn: boolean;
  onSelectTab: (tab: McpToolKey) => void;
  onToggleMcp: (key: McpToolKey) => void;
  onSelectConsultModel: (model: string) => void;
  onRequestLogin: () => void;
}

const TOOL_TABS: {
  key: McpToolKey;
  label: string;
  Icon: typeof ImageIcon;
  samplePrompt: string;
}[] = [
  {
    key: "image",
    label: "生图",
    Icon: ImageIcon,
    samplePrompt: "把桌面暖陶橘马克杯的釉面改成森林墨绿陶瓷质感，保留自然光影与木纹桌面。",
  },
  {
    key: "video",
    label: "生视频",
    Icon: Film,
    samplePrompt: "以空中花园概念图为首帧，生成 5 秒慢推进镜头：瀑布流动、云雾轻飘。",
  },
  {
    key: "audio",
    label: "声音",
    Icon: Headphones,
    samplePrompt: "用「冰糖」温柔叙述语气朗读一段产品开场旁白。",
  },
  {
    key: "search",
    label: "联网",
    Icon: Globe,
    samplePrompt: "检索 2026 年主流桌面 AI 工具的 MCP 协议与本地网关集成规范，附引用来源。",
  },
  {
    key: "consult",
    label: "外脑",
    Icon: Brain,
    samplePrompt: "评审异步任务超时重试与支付回调并发场景的幂等与防重扣边界。",
  },
];

const IMAGE_REF_SAMPLES = [
  { src: "/mcp-demo/multi-reference-1.webp", label: "@image0" },
  { src: "/mcp-demo/multi-reference-2.webp", label: "@image1" },
  { src: "/mcp-demo/forest-cabin.webp", label: "合成成片" },
  { src: "/mcp-demo/multi-reference-comparison.webp", label: "对比参考" },
] as const;

const AUDIO_SAMPLES: {
  key: AudioEmotionKey;
  label: string;
  src: string;
  subtitle: string;
}[] = [
  {
    key: "warm",
    label: "温柔叙述",
    src: "/mcp-demo/voice-bingtang-warm.mp3",
    subtitle: "在 Tako Switch 一键挂载之后，写方案或配旁白一句话即可直接合成。",
  },
  {
    key: "lively",
    label: "灵动解说",
    src: "/mcp-demo/voice-bingtang-lively.mp3",
    subtitle: "开启对应 MCP 能力后，所有 Tako 模式客户端自动同步生效。",
  },
  {
    key: "radio",
    label: "深夜电台",
    src: "/mcp-demo/voice-bingtang-radio.mp3",
    subtitle: "把繁琐配置留给本地网关，把专注留给真正想创造的作品。",
  },
];

export const CONSULT_MODEL_PRESETS = [
  "gpt-6.2-sol",
  "gpt-6.2-astra",
  "claude-opus-5-5",
  "deepseek-v4.1-flash",
  "swe-2-1",
] as const;

export function McpInlineTheater({
  open,
  activeTab,
  mcp,
  savingMcp,
  loggedIn,
  loggingIn,
  onSelectTab,
  onToggleMcp,
  onSelectConsultModel,
  onRequestLogin,
}: McpInlineTheaterProps) {
  const [mode, setMode] = useState<TheaterMode>("showcase");
  const [sliderPos, setSliderPos] = useState(50);
  const [compareVideoFrame, setCompareVideoFrame] = useState(false);
  const [audioKey, setAudioKey] = useState<AudioEmotionKey>("warm");
  const [audioPlaying, setAudioPlaying] = useState(false);
  const [copiedPrompt, setCopiedPrompt] = useState(false);
  const [livePrompt, setLivePrompt] = useState(TOOL_TABS[0].samplePrompt);
  const [runningLive, setRunningLive] = useState(false);
  const [liveError, setLiveError] = useState<string | null>(null);
  const [liveResult, setLiveResult] = useState<LiveDemoResult | null>(null);
  const audioRef = useRef<HTMLAudioElement | null>(null);

  const currentTab = TOOL_TABS.find((t) => t.key === activeTab) ?? TOOL_TABS[0];
  const currentAudio = AUDIO_SAMPLES.find((a) => a.key === audioKey) ?? AUDIO_SAMPLES[0];
  const consultModel = mcp?.consultModel?.trim() || "gpt-6.2-sol";
  const isToolEnabled = Boolean(mcp?.[activeTab]);

  useEffect(() => {
    setLivePrompt(currentTab.samplePrompt);
    setLiveError(null);
    setLiveResult(null);
  }, [activeTab, currentTab.samplePrompt]);

  useEffect(() => {
    const el = audioRef.current;
    if (!el) return;
    if (!open || mode !== "showcase" || activeTab !== "audio") {
      el.pause();
      setAudioPlaying(false);
    }
  }, [open, mode, activeTab]);

  useEffect(() => {
    const el = audioRef.current;
    if (!el) return;
    el.pause();
    el.currentTime = 0;
    setAudioPlaying(false);
    el.load();
  }, [audioKey]);

  const handleToggleAudio = async () => {
    const el = audioRef.current;
    if (!el) return;
    if (!el.paused) {
      el.pause();
      setAudioPlaying(false);
      return;
    }
    try {
      await el.play();
      setAudioPlaying(true);
    } catch {
      setAudioPlaying(false);
    }
  };

  const handleCopyPrompt = async () => {
    try {
      await navigator.clipboard?.writeText(currentTab.samplePrompt);
    } catch {
      // ignore clipboard errors in headless/sandbox environments
    }
    setCopiedPrompt(true);
    window.setTimeout(() => setCopiedPrompt(false), 1500);
  };

  const handleRunLive = async () => {
    if (runningLive || !livePrompt.trim()) return;
    setRunningLive(true);
    setLiveError(null);
    try {
      const res = await api.runMcpLiveDemo({
        tool: activeTab,
        prompt: livePrompt.trim(),
        model: activeTab === "consult" ? consultModel : undefined,
      });
      setLiveResult(res);
    } catch (err) {
      setLiveError(String(err));
    } finally {
      setRunningLive(false);
    }
  };

  return (
    <div
      data-testid="mcp-inline-theater"
      className="rounded-[12px] border border-[var(--border)] bg-[var(--bg-card)] p-3 flex flex-col gap-3 min-w-0"
    >
      {/* Compact Tab + Mode Bar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="inline-flex flex-wrap items-center gap-1 p-0.5 rounded-full bg-[var(--bg-pill)] border border-[var(--border)]">
          {TOOL_TABS.map(({ key, label, Icon }) => {
            const active = activeTab === key;
            return (
              <button
                key={key}
                type="button"
                data-testid={`mcp-demo-tab-${key}`}
                onClick={() => onSelectTab(key)}
                className={`px-2.5 py-1 rounded-full text-[11.5px] font-medium inline-flex items-center gap-1 transition cursor-pointer ${
                  active
                    ? "bg-[var(--bg-card)] text-[var(--text-primary)] shadow-[var(--shadow-segment)]"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                <Icon className="h-3 w-3 shrink-0" />
                <span>{label}</span>
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-1.5">
          <button
            type="button"
            disabled={!mcp || savingMcp}
            onClick={() => onToggleMcp(activeTab)}
            className="px-2 py-1 rounded-full text-[11px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer disabled:opacity-50"
          >
            {isToolEnabled ? "已开启" : "已关闭"}
          </button>
          <div className="inline-flex items-center p-0.5 rounded-full bg-[var(--bg-pill)] border border-[var(--border)]">
            <button
              type="button"
              data-testid="mcp-mode-showcase"
              onClick={() => setMode("showcase")}
              className={`px-2.5 py-1 rounded-full text-[11px] font-medium cursor-pointer ${
                mode === "showcase"
                  ? "bg-[var(--bg-card)] text-[var(--text-primary)]"
                  : "text-[var(--text-secondary)]"
              }`}
            >
              示例
            </button>
            <button
              type="button"
              data-testid="mcp-mode-live"
              onClick={() => setMode("live")}
              className={`px-2.5 py-1 rounded-full text-[11px] font-medium cursor-pointer ${
                mode === "live"
                  ? "bg-[var(--accent)] text-white"
                  : "text-[var(--text-secondary)]"
              }`}
            >
              试跑
            </button>
          </div>
        </div>
      </div>

      {mode === "showcase" ? (
        <div className="flex flex-col gap-2.5">
          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] px-3 py-2 text-[12px] text-[var(--text-secondary)] flex items-center justify-between gap-2">
            <span className="truncate">{currentTab.samplePrompt}</span>
            <button
              type="button"
              data-testid="mcp-demo-copy-prompt"
              onClick={() => void handleCopyPrompt()}
              className="h-6 px-2 rounded-md border border-[var(--border)] bg-[var(--bg-card)] text-[11px] text-[var(--text-primary)] inline-flex items-center gap-1 shrink-0 cursor-pointer"
            >
              {copiedPrompt ? <Check className="h-3 w-3 text-[var(--success)]" /> : <Copy className="h-3 w-3" />}
              <span>{copiedPrompt ? "已复制" : "复制"}</span>
            </button>
          </div>

          {activeTab === "image" && (
            <div className="flex flex-col gap-2">
              <div
                data-testid="mcp-image-slider"
                className="relative w-full max-w-[320px] mx-auto aspect-square rounded-[12px] overflow-hidden border border-[var(--border)] bg-[var(--bg-canvas)] select-none"
              >
                <img
                  src="/mcp-demo/ceramic-mug-edited.webp"
                  alt="改图示例"
                  className="absolute inset-0 w-full h-full object-cover"
                />
                <img
                  src="/mcp-demo/ceramic-mug.webp"
                  alt="原图示例"
                  style={{ clipPath: `inset(0 ${100 - sliderPos}% 0 0)` }}
                  className="absolute inset-0 w-full h-full object-cover"
                />
                <input
                  type="range"
                  min={0}
                  max={100}
                  value={sliderPos}
                  aria-label="原图与改图对比"
                  onChange={(e) => setSliderPos(Number(e.target.value))}
                  className="absolute inset-0 w-full h-full opacity-0 cursor-ew-resize m-0"
                />
              </div>
              <div className="grid grid-cols-4 gap-1.5">
                {IMAGE_REF_SAMPLES.map((item) => (
                  <div
                    key={item.src}
                    className="rounded-[8px] border border-[var(--border)] overflow-hidden bg-[var(--bg-canvas)]"
                  >
                    <img src={item.src} alt={item.label} className="w-full h-14 object-cover" />
                    <div className="px-1.5 py-0.5 text-[10px] text-center text-[var(--text-muted)] truncate">
                      {item.label}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}

          {activeTab === "video" && (
            <div className="flex flex-col gap-2">
              <div className="relative w-full max-w-[340px] mx-auto aspect-square rounded-[12px] overflow-hidden border border-[var(--border)] bg-black">
                <video
                  data-testid="mcp-demo-video"
                  src="/mcp-demo/floating-garden-hq.mp4"
                  poster="/mcp-demo/floating-garden.webp"
                  controls
                  muted
                  loop
                  playsInline
                  className="w-full h-full object-cover"
                />
                {compareVideoFrame && (
                  <img
                    src="/mcp-demo/floating-garden.webp"
                    alt="首帧参考图"
                    style={{ clipPath: "inset(0 50% 0 0)" }}
                    className="pointer-events-none absolute inset-0 w-full h-full object-cover"
                  />
                )}
              </div>
              <div className="flex justify-center">
                <button
                  type="button"
                  data-testid="mcp-video-compare-frame"
                  onClick={() => setCompareVideoFrame((v) => !v)}
                  className="h-7 px-2.5 rounded-[8px] border border-[var(--border)] bg-[var(--bg-canvas)] text-[11.5px] text-[var(--text-primary)] inline-flex items-center gap-1.5 cursor-pointer"
                >
                  <SplitSquareHorizontal className="h-3.5 w-3.5" />
                  <span>{compareVideoFrame ? "隐藏首帧对比" : "对比首帧原图"}</span>
                </button>
              </div>
            </div>
          )}

          {activeTab === "audio" && (
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3 flex flex-col gap-2.5">
              <audio
                ref={audioRef}
                src={currentAudio.src}
                preload="metadata"
                onEnded={() => setAudioPlaying(false)}
              />
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  {AUDIO_SAMPLES.map((sample) => (
                    <button
                      key={sample.key}
                      type="button"
                      onClick={() => setAudioKey(sample.key)}
                      className={`px-2.5 py-1 rounded-full text-[11px] border cursor-pointer ${
                        audioKey === sample.key
                          ? "bg-[var(--accent)] text-white border-transparent"
                          : "bg-[var(--bg-card)] text-[var(--text-secondary)] border-[var(--border)]"
                      }`}
                    >
                      {sample.label}
                    </button>
                  ))}
                </div>
                <button
                  type="button"
                  data-testid="mcp-demo-play-audio"
                  onClick={() => void handleToggleAudio()}
                  className="h-8 px-3 rounded-full bg-[var(--accent)] text-white text-[11.5px] font-medium inline-flex items-center gap-1 cursor-pointer"
                >
                  {audioPlaying ? <Pause className="h-3.5 w-3.5" /> : <Play className="h-3.5 w-3.5" />}
                  <span>{audioPlaying ? "暂停" : "试听"}</span>
                </button>
              </div>
              <div
                data-testid="mcp-audio-subtitles"
                className="text-[12px] text-[var(--text-secondary)] leading-relaxed"
              >
                {currentAudio.subtitle}
              </div>
            </div>
          )}

          {activeTab === "search" && (
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3 text-[12px] text-[var(--text-secondary)] leading-relaxed">
              开启后，所有 Tako 模式客户端均可通过本地网关实时检索公开网页并返回来源链接与摘要，无需单独配置搜索密钥。
            </div>
          )}

          {activeTab === "consult" && (
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-3 flex flex-col gap-2">
              <div className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                默认外脑参谋模型
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                {CONSULT_MODEL_PRESETS.map((m) => (
                  <button
                    key={m}
                    type="button"
                    data-testid={`consult-preset-${m}`}
                    disabled={!mcp || savingMcp}
                    onClick={() => onSelectConsultModel(m)}
                    className={`px-2 py-0.5 rounded-full text-[11px] font-mono border cursor-pointer disabled:opacity-50 ${
                      consultModel === m
                        ? "bg-[var(--accent)] text-white border-transparent font-semibold"
                        : "bg-[var(--bg-card)] border-[var(--border)] text-[var(--text-secondary)]"
                    }`}
                  >
                    {m}
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="flex flex-col gap-2.5">
          {!loggedIn ? (
            <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-4 text-center flex flex-col items-center gap-2">
              <div className="text-[12px] text-[var(--text-secondary)]">
                登录后可现场试跑内置 MCP 能力
              </div>
              <button
                type="button"
                disabled={loggingIn}
                onClick={onRequestLogin}
                className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] text-white text-[12px] font-medium cursor-pointer disabled:opacity-50"
              >
                {loggingIn ? "登录中..." : "立即登录"}
              </button>
            </div>
          ) : (
            <>
              <textarea
                rows={2}
                value={livePrompt}
                onChange={(e) => setLivePrompt(e.target.value)}
                className="w-full rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-2.5 text-[12px] text-[var(--text-primary)] resize-none focus:outline-none focus:border-[var(--accent)]"
              />
              <div className="flex justify-end">
                <button
                  type="button"
                  data-testid="mcp-live-run-btn"
                  disabled={runningLive || !livePrompt.trim()}
                  onClick={() => void handleRunLive()}
                  className="h-8 px-3.5 rounded-[8px] bg-[var(--accent)] text-white text-[12px] font-medium inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  {runningLive ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Zap className="h-3.5 w-3.5" />}
                  <span>{runningLive ? "运行中..." : "立即试跑"}</span>
                </button>
              </div>
              {liveError && (
                <div className="text-[11.5px] text-[var(--danger)]">{liveError}</div>
              )}
              {liveResult?.textOutput && (
                <div className="rounded-[10px] border border-[var(--border)] bg-[var(--bg-canvas)] p-2.5 text-[12px] text-[var(--text-primary)] whitespace-pre-wrap">
                  {liveResult.textOutput}
                </div>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}
