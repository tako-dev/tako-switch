import { useEffect, useMemo, useRef, useState } from "react";
import { ClipboardPaste, ExternalLink, Loader2, X } from "lucide-react";
import { api, type RegisterRequirements } from "../lib/api";
import {
  buildSignUpUrl,
  extractReferralCode,
  normalizeOrigin,
} from "../lib/growth";

interface RegisterModalProps {
  baseUrl?: string | null;
  onClose: () => void;
  onRegistered: () => Promise<void> | void;
  onToast: (message: string) => void;
}

const inputClass =
  "h-9 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]";

const TURNSTILE_LOAD_TIMEOUT_MS = 10_000;

type TurnstileFrameStatus = "loading" | "verified" | "error" | "disabled";

function canonicalMessageOrigin(rawOrigin: string): string {
  const trimmed = rawOrigin.trim().replace(/\/+$/, "");
  try {
    const parsed = new URL(trimmed).origin;
    if (parsed && parsed !== "null") return parsed;
  } catch {
    // fall through to the raw form
  }
  return trimmed;
}

// Real verification messages are posted by the backend-hosted turnstile iframe
// itself, so per the HTML spec ev.origin is the iframe's own https origin — never
// the WebView self-origin of the parent window (verified against WKWebView +
// WKURLSchemeHandler with a tauri://localhost parent). Origin is therefore a
// single canonical comparison against the backend origin; the unforgeable
// identity check is ev.source === the verification iframe's contentWindow.
export function isAcceptedTurnstileMessageOrigin(
  messageOrigin: string,
  backendOrigin: string,
): boolean {
  if (!messageOrigin) return false;
  return canonicalMessageOrigin(messageOrigin) === backendOrigin;
}

export function RegisterModal({
  baseUrl,
  onClose,
  onRegistered,
  onToast,
}: RegisterModalProps) {
  const [requirements, setRequirements] = useState<RegisterRequirements | null>(
    null,
  );
  const [password, setPassword] = useState("");
  const [email, setEmail] = useState("");
  const [verificationCode, setVerificationCode] = useState("");
  const [inviteCode, setInviteCode] = useState("");
  const [inviteHintSource, setInviteHintSource] = useState<string | null>(null);
  const [turnstileToken, setTurnstileToken] = useState("");
  const [turnstileKey, setTurnstileKey] = useState(0);
  const [turnstileStatus, setTurnstileStatus] =
    useState<TurnstileFrameStatus>("loading");
  const [turnstileFrameLoaded, setTurnstileFrameLoaded] = useState(false);
  // The backend-hosted frame asks to grow when it falls back to the puzzle
  // slider, which needs far more vertical space than the compact checkbox.
  const [turnstileFrameHeight, setTurnstileFrameHeight] = useState(70);
  const [submitting, setSubmitting] = useState(false);
  const [sendingCode, setSendingCode] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const consumedTurnstileTokensRef = useRef<Set<string>>(new Set());
  const turnstileFrameRef = useRef<HTMLIFrameElement | null>(null);

  const normalizedOrigin = useMemo(() => normalizeOrigin(baseUrl), [baseUrl]);
  const expectedMessageOrigin = useMemo(
    () => canonicalMessageOrigin(normalizedOrigin),
    [normalizedOrigin],
  );
  const fallbackSignUpUrl = useMemo(
    () => buildSignUpUrl(baseUrl, inviteCode),
    [baseUrl, inviteCode],
  );

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const [req, installCode, detectedHint] = await Promise.all([
          api.getRegisterRequirements(),
          api.getInstallInviteCode(),
          typeof api.detectInviteHint === "function"
            ? api.detectInviteHint(true).catch(() => null)
            : Promise.resolve(null),
        ]);
        if (cancelled) return;
        setRequirements(req);
        if (installCode) {
          setInviteCode(installCode);
          setInviteHintSource("installer");
        } else if (
          detectedHint?.matched &&
          detectedHint.autoApply &&
          detectedHint.code
        ) {
          setInviteCode(detectedHint.code);
          setInviteHintSource(detectedHint.source || "clipboard");
        }
      } catch (err) {
        if (!cancelled) {
          setError(err instanceof Error ? err.message : String(err));
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const needsTurnstile = Boolean(
    requirements?.turnstileCheck && requirements?.turnstileSiteKey,
  );
  const turnstileReady = !needsTurnstile || Boolean(turnstileToken);

  useEffect(() => {
    if (!needsTurnstile) return;
    const onMessage = (ev: MessageEvent) => {
      // Source identity is the unforgeable primary check: a real postMessage
      // carries the sender's WindowProxy, which cannot be faked. Anything not
      // sent by our verification iframe itself — including synthetic
      // dispatchEvent messages (ev.source === null), decoy frames, or foreign
      // windows — is dropped regardless of what its origin string claims.
      const frameWindow = turnstileFrameRef.current?.contentWindow;
      if (!frameWindow || ev.source !== frameWindow) return;
      // Defense-in-depth secondary check: compare the canonicalized message
      // origin against the canonicalized backend origin exactly once each.
      if (!isAcceptedTurnstileMessageOrigin(ev.origin, expectedMessageOrigin)) {
        return;
      }
      const data = ev.data as
        | { source?: string; event?: string; token?: string }
        | undefined;
      if (!data || data.source !== "tako-desktop-turnstile") return;
      if (data.event === "resize") {
        // Only a genuine positive number counts: Number(true) would coerce to 1
        // and clamp the frame down to 48px, hiding the puzzle again.
        const height = (data as { height?: unknown }).height;
        if (
          typeof height === "number" &&
          Number.isFinite(height) &&
          height > 0
        ) {
          setTurnstileFrameHeight(Math.max(48, Math.min(320, Math.round(height))));
        }
        return;
      }
      if (data.event === "verify" && data.token) {
        if (consumedTurnstileTokensRef.current.has(data.token)) return;
        setTurnstileToken(data.token);
        setTurnstileStatus("verified");
      } else if (data.event === "expire") {
        setTurnstileToken("");
        setTurnstileStatus((prev) => (prev === "verified" ? "loading" : prev));
      } else if (data.event === "error") {
        setTurnstileToken("");
        setTurnstileStatus("error");
      } else if (data.event === "disabled") {
        setTurnstileToken("");
        setTurnstileStatus("disabled");
        setRequirements((prev) =>
          prev ? { ...prev, turnstileCheck: false } : prev,
        );
      }
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [needsTurnstile, expectedMessageOrigin]);

  useEffect(() => {
    // The timeout only guards a frame that never finishes loading (offline /
    // backend unreachable). Once the iframe has loaded, the user may be in the
    // middle of an interactive challenge that legitimately takes minutes, so the
    // failure overlay must never cover the widget after that point.
    if (!needsTurnstile || turnstileStatus !== "loading" || turnstileFrameLoaded) {
      return;
    }
    const timer = window.setTimeout(() => {
      setTurnstileStatus((current) => {
        if (current !== "loading") return current;
        setTurnstileToken("");
        return "error";
      });
    }, TURNSTILE_LOAD_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [needsTurnstile, turnstileStatus, turnstileFrameLoaded]);

  const handleTurnstileFrameLoad = () => {
    setTurnstileFrameLoaded(true);
    // A frame that finally arrives after the load timeout must not stay hidden
    // under the failure overlay: resume waiting for its verification message.
    setTurnstileStatus((prev) => (prev === "error" ? "loading" : prev));
  };

  const refreshTurnstile = () => {
    if (!needsTurnstile) return;
    setTurnstileToken("");
    setTurnstileStatus("loading");
    setTurnstileFrameLoaded(false);
    setTurnstileFrameHeight(70);
    setTurnstileKey((k) => k + 1);
  };

  const openBrowserSignUp = () => {
    void api.openUrl(fallbackSignUpUrl).catch((err) => {
      setError(err instanceof Error ? err.message : String(err));
    });
  };

  const handlePasteClipboardInvite = async () => {
    try {
      if (typeof api.readClipboardInviteCode === "function") {
        const nativeCode = await api.readClipboardInviteCode().catch(() => null);
        if (
          nativeCode &&
          /^[0-9A-Za-z][0-9A-Za-z_-]{1,31}$/.test(nativeCode)
        ) {
          setInviteCode(nativeCode);
          setInviteHintSource("clipboard");
          onToast(`已填入邀请口令：${nativeCode}`);
          return;
        }
      }
      if (!navigator.clipboard?.readText) {
        onToast("当前环境不支持直接读取剪贴板，请按 ⌘V / Ctrl+V 粘贴");
        return;
      }
      const text = await navigator.clipboard.readText();
      const extracted = extractReferralCode(text);
      if (
        extracted &&
        /^[0-9A-Za-z][0-9A-Za-z_-]{1,31}$/.test(extracted)
      ) {
        setInviteCode(extracted);
        setInviteHintSource("clipboard");
        onToast(`已填入邀请码：${extracted}`);
      } else {
        onToast("剪贴板中未识别到有效邀请码或推广口令");
      }
    } catch {
      onToast("请点击输入框后按 ⌘V / Ctrl+V 粘贴邀请码");
    }
  };

  const registrationOpen = Boolean(
    requirements?.registerEnabled && requirements?.passwordRegisterEnabled,
  );
  const needsEmailCode = Boolean(requirements?.emailVerification);

  const handleSendCode = async () => {
    const trimmed = email.trim();
    if (!trimmed || sendingCode) return;
    if (needsTurnstile && !turnstileToken) {
      setError("请先完成下方安全人机验证");
      return;
    }
    const tokenToConsume = needsTurnstile ? turnstileToken : null;
    if (tokenToConsume) {
      consumedTurnstileTokensRef.current.add(tokenToConsume);
    }
    setSendingCode(true);
    setError(null);
    try {
      await api.sendRegisterVerificationCode(trimmed, tokenToConsume);
      onToast("验证码已发送，请查收邮件");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      if (needsTurnstile) {
        refreshTurnstile();
      }
      setSendingCode(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    if (needsTurnstile && !turnstileToken) {
      setError("请先完成下方安全人机验证后再提交注册");
      return;
    }
    const tokenToConsume = needsTurnstile ? turnstileToken : null;
    if (tokenToConsume) {
      consumedTurnstileTokensRef.current.add(tokenToConsume);
    }
    setSubmitting(true);
    setError(null);
    try {
      await api.registerAccount({
        password,
        email: email.trim(),
        verificationCode: verificationCode.trim() || null,
        affCode: extractReferralCode(inviteCode) || null,
        turnstileToken: tokenToConsume,
      });
      await onRegistered();
      onClose();
    } catch (err) {
      if (needsTurnstile) {
        refreshTurnstile();
      }
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 modal-backdrop flex items-center justify-center p-4"
      onClick={onClose}
    >
      <form
        role="dialog"
        aria-modal="true"
        aria-label="注册 Tako 账号"
        onSubmit={handleSubmit}
        onClick={(e) => e.stopPropagation()}
        className="w-full max-w-[404px] max-h-[calc(100vh-32px)] overflow-y-auto subtle-scroll rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5"
      >
        <div className="flex items-center justify-between">
          <h3 className="text-[14px] font-semibold text-[var(--text-primary)]">
            注册 Tako 账号
          </h3>
          <button
            type="button"
            aria-label="关闭弹窗"
            onClick={onClose}
            className="p-1 rounded-md text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-subtle)] cursor-pointer"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {!requirements ? (
          error ? (
            <p
              data-testid="register-error"
              className="text-[12px] text-[var(--danger)] break-words"
            >
              {error}
            </p>
          ) : (
            <div className="h-[120px] rounded-[9px] bg-[var(--bg-subtle)] animate-pulse" />
          )
        ) : !registrationOpen ? (
          <>
            <p className="text-[12px] text-[var(--text-secondary)] leading-relaxed">
              当前站点未开放客户端注册，请前往网页完成注册后再回来登录。
            </p>
            <button
              type="button"
              data-testid="register-browser-fallback"
              onClick={openBrowserSignUp}
              className="h-9 px-3 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12.5px] font-medium transition cursor-pointer"
            >
              打开网页注册
            </button>
          </>
        ) : (
          <>
            <div className="flex flex-col gap-2.5">
              <div className="flex flex-col gap-1">
                <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  邮箱
                </label>
                <input
                  type="email"
                  autoFocus
                  required
                  maxLength={50}
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  placeholder="you@example.com"
                  className={inputClass}
                />
              </div>

              {needsEmailCode && (
                <div className="flex flex-col gap-1">
                  <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                    邮箱验证码
                  </label>
                  <div className="flex items-center gap-2">
                    <input
                      type="text"
                      required
                      value={verificationCode}
                      onChange={(e) => setVerificationCode(e.target.value)}
                      placeholder="6 位验证码"
                      className={`${inputClass} flex-1 min-w-0`}
                    />
                    <button
                      type="button"
                      data-testid="send-register-code"
                      onClick={() => void handleSendCode()}
                      disabled={sendingCode || !email.trim() || !turnstileReady}
                      title={
                        needsTurnstile && !turnstileToken
                          ? "请先完成下方人机验证"
                          : undefined
                      }
                      className="h-9 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 shrink-0 transition cursor-pointer disabled:opacity-50"
                    >
                      {sendingCode && (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      )}
                      <span>发送验证码</span>
                    </button>
                  </div>
                </div>
              )}

              <div className="flex flex-col gap-1">
                <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  密码
                </label>
                <input
                  type="password"
                  required
                  minLength={8}
                  maxLength={128}
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  placeholder="至少 8 位"
                  className={inputClass}
                />
              </div>

              <div className="flex flex-col gap-1">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-1.5 min-w-0">
                    <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                      邀请码（选填）
                    </label>
                    {inviteHintSource && inviteCode && (
                      <span className="text-[10.5px] font-medium px-1.5 py-0.5 rounded bg-[var(--success-soft)] text-[var(--success)] truncate">
                        {inviteHintSource === "installer"
                          ? "已从安装包识别"
                          : inviteHintSource === "clipboard"
                            ? "已从剪贴板识别口令"
                            : "已自动识别邀请来源"}
                      </span>
                    )}
                  </div>
                  <button
                    type="button"
                    onClick={() => void handlePasteClipboardInvite()}
                    className="text-[11px] font-medium text-[var(--accent)] hover:underline inline-flex items-center gap-1 cursor-pointer shrink-0"
                  >
                    <ClipboardPaste className="h-3 w-3" />
                    <span>粘贴剪贴板口令</span>
                  </button>
                </div>
                <input
                  type="text"
                  value={inviteCode}
                  onChange={(e) => setInviteCode(e.target.value)}
                  placeholder="粘贴好友的邀请码或 /i/推广短链"
                  className={inputClass}
                />
                <span className="text-[11px] text-[var(--text-muted)]">
                  填写后注册即绑定邀请归属，立享新人体验金。
                </span>
              </div>

              {needsTurnstile && (
                <div className="flex flex-col gap-1.5">
                  <div className="flex items-center justify-between">
                    <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                      安全人机验证
                    </label>
                    <button
                      type="button"
                      data-testid="turnstile-reload"
                      onClick={refreshTurnstile}
                      className="text-[11px] text-[var(--accent)] hover:underline cursor-pointer"
                    >
                      重新加载验证
                    </button>
                  </div>
                  <div
                    data-testid="turnstile-frame-shell"
                    className="relative shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--bg-subtle)]/50 overflow-hidden min-h-[70px]"
                  >
                    <iframe
                      ref={turnstileFrameRef}
                      key={turnstileKey}
                      title="Cloudflare Turnstile"
                      src={`${normalizedOrigin}/desktop/turnstile?k=${turnstileKey}`}
                      onLoad={handleTurnstileFrameLoad}
                      className="w-full border-0 relative z-10"
                      style={{ height: `${turnstileFrameHeight}px` }}
                    />
                    {turnstileStatus === "loading" && !turnstileFrameLoaded && (
                      <div
                        data-testid="turnstile-loading"
                        className="absolute inset-0 z-0 flex items-center justify-center gap-2 px-3 text-[11.5px] text-[var(--text-muted)]"
                      >
                        <Loader2 className="h-3.5 w-3.5 animate-spin shrink-0" />
                        <span>正在加载人机验证…</span>
                      </div>
                    )}
                  </div>
                  {turnstileStatus === "error" && (
                    <div
                      data-testid="turnstile-error"
                      className="flex items-center justify-between gap-2 text-[11.5px] text-[var(--danger)]"
                    >
                      <span className="min-w-0 break-words">
                        人机验证加载失败，可能是网络无法访问验证服务
                      </span>
                      <button
                        type="button"
                        onClick={refreshTurnstile}
                        className="shrink-0 font-medium text-[var(--accent)] hover:underline cursor-pointer"
                      >
                        重试
                      </button>
                    </div>
                  )}
                  {turnstileStatus === "verified" && (
                    <span
                      data-testid="turnstile-verified"
                      className="text-[11px] text-[var(--success)]"
                    >
                      人机验证已通过，可以继续发送验证码或注册
                    </span>
                  )}
                  {needsTurnstile && !turnstileToken && (
                    <span
                      data-testid="turnstile-required-hint"
                      className="text-[11px] text-[var(--text-muted)]"
                    >
                      请先完成上方人机验证，再发送验证码或提交注册。
                    </span>
                  )}
                  <button
                    type="button"
                    data-testid="turnstile-browser-fallback"
                    onClick={openBrowserSignUp}
                    className="text-[11px] text-[var(--text-secondary)] hover:text-[var(--accent)] inline-flex items-center gap-1 self-start cursor-pointer"
                  >
                    <ExternalLink className="h-3 w-3" />
                    <span>去官网浏览器注册{inviteCode.trim() ? "（自动携带邀请码）" : ""}</span>
                  </button>
                </div>
              )}
            </div>

            {error && (
              <p
                data-testid="register-error"
                className="text-[12px] text-[var(--danger)] break-words"
              >
                {error}
              </p>
            )}

            <div className="flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={onClose}
                className="h-9 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12.5px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] transition cursor-pointer"
              >
                取消
              </button>
              <button
                type="submit"
                data-testid="register-submit"
                disabled={submitting || !turnstileReady}
                title={
                  needsTurnstile && !turnstileToken
                    ? "请先完成上方人机验证"
                    : undefined
                }
                className="h-9 px-4 rounded-[8px] bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-[var(--on-accent)] text-[12.5px] font-medium inline-flex items-center gap-1.5 transition cursor-pointer disabled:opacity-60"
              >
                {submitting && (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                )}
                <span>{submitting ? "注册中..." : "注册并登录"}</span>
              </button>
            </div>
          </>
        )}
      </form>
    </div>
  );
}
