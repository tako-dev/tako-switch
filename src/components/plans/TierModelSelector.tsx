import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown } from "lucide-react";
import type { ProtocolDialect } from "../../lib/planLedgerApi";
import { CleanProviderLogo } from "./vendorPresets";

export interface TierModelSelectorProps {
  testId: string;
  value: string;
  onChange: (next: string) => void;
  candidates: string[];
  vendorName?: string;
  vendorBaseUrl?: string;
  vendorProtocol?: ProtocolDialect;
  placeholder?: string;
}

export function TierModelSelector({
  testId,
  value,
  onChange,
  candidates,
  vendorName,
  vendorBaseUrl,
  vendorProtocol,
  placeholder = "选择或输入模型 ID",
}: TierModelSelectorProps) {
  const [open, setOpen] = useState(false);
  const boxRef = useRef<HTMLDivElement | null>(null);
  const popRef = useRef<HTMLDivElement | null>(null);
  const [coords, setCoords] = useState<{
    top: number;
    left: number;
    width: number;
    placeAbove: boolean;
  }>({ top: 0, left: 0, width: 220, placeAbove: false });

  const updateCoords = () => {
    const el = boxRef.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const estH = Math.min(220, Math.max(90, candidates.length * 34 + 16));
    const placeAbove = r.bottom + estH > window.innerHeight - 12 && r.top > estH;
    setCoords({
      top: placeAbove ? r.top - 5 : r.bottom + 5,
      left: Math.max(8, Math.min(r.left, window.innerWidth - r.width - 8)),
      width: Math.max(200, r.width),
      placeAbove,
    });
  };

  useLayoutEffect(() => {
    if (open) updateCoords();
  }, [open, candidates.length]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (boxRef.current?.contains(t) || popRef.current?.contains(t)) return;
      setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", updateCoords);
    window.addEventListener("scroll", updateCoords, true);
    return () => {
      window.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", updateCoords);
      window.removeEventListener("scroll", updateCoords, true);
    };
  }, [open]);

  return (
    <>
      <div
        ref={boxRef}
        className={`relative h-[33px] w-full rounded-[8.5px] border bg-[var(--bg-card)] flex items-center pl-2.5 pr-1.5 gap-2 transition ${
          open
            ? "border-[var(--accent)] ring-2 ring-[var(--accent)]/15"
            : "border-[var(--border)] hover:border-[var(--border-strong)]"
        }`}
      >
        <CleanProviderLogo
          name={vendorName}
          baseUrl={vendorBaseUrl}
          protocol={vendorProtocol}
          className="h-3.5 w-3.5"
        />
        <input
          type="text"
          data-testid={testId}
          value={value}
          onFocus={() => {
            if (candidates.length > 0) setOpen(true);
          }}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          className="flex-1 min-w-0 bg-transparent font-mono text-[12px] font-semibold text-[var(--text-primary)] outline-none"
        />
        {candidates.length > 0 && (
          <button
            type="button"
            tabIndex={-1}
            aria-label="展开可选模型列表"
            onClick={() => setOpen((v) => !v)}
            className="h-6 w-6 rounded-[6px] hover:bg-[var(--bg-subtle)] text-[var(--text-muted)] hover:text-[var(--text-primary)] inline-flex items-center justify-center shrink-0 cursor-pointer"
          >
            <ChevronDown
              className={`h-3.5 w-3.5 transition-transform ${open ? "rotate-180" : ""}`}
            />
          </button>
        )}
      </div>

      {open &&
        candidates.length > 0 &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            ref={popRef}
            style={{
              position: "fixed",
              top: coords.top,
              left: coords.left,
              width: coords.width,
              transform: coords.placeAbove ? "translateY(-100%)" : undefined,
              zIndex: 95,
            }}
            className="rounded-[11px] border border-[var(--border-strong)] bg-[var(--bg-card)] shadow-[var(--shadow-modal)] p-1.5 flex flex-col gap-0.5 max-h-[220px] overflow-y-auto subtle-scroll"
          >
            <div className="px-2 py-1 text-[10px] font-semibold text-[var(--text-muted)]">
              点选预设模型（也可直接在框内手填新模型）
            </div>
            {candidates.map((m) => {
              const selected = value.trim() === m;
              return (
                <button
                  key={m}
                  type="button"
                  onClick={() => {
                    onChange(m);
                    setOpen(false);
                  }}
                  className={`w-full px-2.5 py-1.5 rounded-[7.5px] text-left flex items-center justify-between gap-2 transition cursor-pointer ${
                    selected
                      ? "bg-[var(--accent-soft)] text-[var(--accent)] font-semibold"
                      : "hover:bg-[var(--bg-subtle)] text-[var(--text-primary)]"
                  }`}
                >
                  <span className="inline-flex items-center gap-2 min-w-0">
                    <CleanProviderLogo
                      name={vendorName}
                      baseUrl={vendorBaseUrl}
                      protocol={vendorProtocol}
                      className="h-3.5 w-3.5"
                    />
                    <span className="font-mono text-[12px] truncate">{m}</span>
                  </span>
                  {selected && <Check className="h-3.5 w-3.5 shrink-0" />}
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </>
  );
}
