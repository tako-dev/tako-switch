import { useEffect, useState } from "react";
import { Loader2, X } from "lucide-react";
import { api, type RegisterRequirements } from "../lib/api";
import { buildSignUpUrl, extractReferralCode } from "../lib/growth";

interface RegisterModalProps {
  baseUrl?: string | null;
  onClose: () => void;
  onRegistered: () => Promise<void> | void;
  onToast: (message: string) => void;
}

const inputClass =
  "h-9 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]";

export function RegisterModal({
  baseUrl,
  onClose,
  onRegistered,
  onToast,
}: RegisterModalProps) {
  const [requirements, setRequirements] = useState<RegisterRequirements | null>(
    null,
  );
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [email, setEmail] = useState("");
  const [verificationCode, setVerificationCode] = useState("");
  const [inviteCode, setInviteCode] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [sendingCode, setSendingCode] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const [req, installCode] = await Promise.all([
          api.getRegisterRequirements(),
          api.getInstallInviteCode(),
        ]);
        if (cancelled) return;
        setRequirements(req);
        if (installCode) setInviteCode(installCode);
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

  const registrationOpen = Boolean(
    requirements?.registerEnabled && requirements?.passwordRegisterEnabled,
  );
  const needsEmailCode = Boolean(requirements?.emailVerification);

  const handleSendCode = async () => {
    const trimmed = email.trim();
    if (!trimmed || sendingCode) return;
    setSendingCode(true);
    setError(null);
    try {
      await api.sendRegisterVerificationCode(trimmed);
      onToast("验证码已发送，请查收邮件");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSendingCode(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (submitting) return;
    setSubmitting(true);
    setError(null);
    try {
      await api.registerAccount({
        username: username.trim(),
        password,
        email: email.trim() || null,
        verificationCode: verificationCode.trim() || null,
        affCode: extractReferralCode(inviteCode) || null,
      });
      await onRegistered();
      onClose();
    } catch (err) {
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
        className="w-full max-w-[404px] rounded-[15px] border border-[var(--border)] bg-[var(--bg-card)] p-5 shadow-[var(--shadow-modal)] flex flex-col gap-3.5"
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
              onClick={() =>
                void api.openUrl(buildSignUpUrl(baseUrl, inviteCode))
              }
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
                  用户名
                </label>
                <input
                  type="text"
                  autoFocus
                  required
                  maxLength={20}
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="用于登录 Tako"
                  className={inputClass}
                />
              </div>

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

              {needsEmailCode && (
                <>
                  <div className="flex flex-col gap-1">
                    <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                      邮箱
                    </label>
                    <input
                      type="email"
                      required
                      maxLength={50}
                      value={email}
                      onChange={(e) => setEmail(e.target.value)}
                      placeholder="you@example.com"
                      className={inputClass}
                    />
                  </div>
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
                        onClick={() => void handleSendCode()}
                        disabled={sendingCode || !email.trim()}
                        className="h-9 px-3 rounded-[8px] border border-[var(--border)] bg-[var(--bg-card)] hover:bg-[var(--bg-subtle)] text-[12px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)] inline-flex items-center gap-1.5 shrink-0 transition cursor-pointer disabled:opacity-50"
                      >
                        {sendingCode && (
                          <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        )}
                        <span>发送验证码</span>
                      </button>
                    </div>
                  </div>
                </>
              )}

              <div className="flex flex-col gap-1">
                <label className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                  邀请码（选填）
                </label>
                <input
                  type="text"
                  value={inviteCode}
                  onChange={(e) => setInviteCode(e.target.value)}
                  placeholder="粘贴好友的邀请码或邀请链接"
                  className={inputClass}
                />
                <span className="text-[11px] text-[var(--text-muted)]">
                  填写后注册即完成邀请，好友获得返利。
                </span>
              </div>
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
                disabled={submitting}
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
