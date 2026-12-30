import { useId } from "react";

export function CloudSeatBrandMark({ className = "h-5 w-5" }: { className?: string }) {
  const uid = useId().replace(/:/g, "");
  const gradId = `tako-seat-grad-${uid}`;
  return (
    <svg viewBox="0 0 28 28" fill="none" className={className} aria-hidden="true">
      <defs>
        <linearGradient id={gradId} x1="2" y1="2" x2="26" y2="26" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#6366F1" />
          <stop offset="55%" stopColor="#8B5CF6" />
          <stop offset="100%" stopColor="#0EA5E9" />
        </linearGradient>
      </defs>
      <rect x="2" y="2" width="24" height="24" rx="7" fill={`url(#${gradId})`} />
      <path
        d="M9.4 17.8h8.9a3.1 3.1 0 0 0 .5-6.16A4.7 4.7 0 0 0 9.6 10.6a3.5 3.5 0 0 0-.2 7.2Z"
        fill="white"
        fillOpacity="0.95"
      />
      <path
        d="M14 9.5l.85 2.05L16.9 12.4l-2.05.85L14 15.3l-.85-2.05-2.05-.85 2.05-.85L14 9.5Z"
        fill={`url(#${gradId})`}
      />
    </svg>
  );
}
