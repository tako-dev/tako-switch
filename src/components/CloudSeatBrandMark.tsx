import { useId } from "react";

export function CloudSeatBrandMark({ className = "h-5 w-5" }: { className?: string }) {
  const uid = useId().replace(/:/g, "");
  const gradId = `tako-seat-grad-${uid}`;
  return (
    <svg viewBox="0 0 24 24" fill="none" className={className} aria-hidden="true">
      <defs>
        <linearGradient id={gradId} x1="0" y1="0" x2="24" y2="24" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stopColor="#6366F1" />
          <stop offset="55%" stopColor="#8B5CF6" />
          <stop offset="100%" stopColor="#0EA5E9" />
        </linearGradient>
      </defs>
      <rect x="0" y="0" width="24" height="24" rx="6" fill={`url(#${gradId})`} />
      <path
        d="M7.5 16.2h9a3.15 3.15 0 0 0 .5-6.24A4.75 4.75 0 0 0 7.7 8.9a3.55 3.55 0 0 0-.2 7.3Z"
        fill="white"
        fillOpacity="0.95"
      />
      <path
        d="M12 7.8l.85 2.05L14.9 10.7l-2.05.85L12 13.6l-.85-2.05-2.05-.85 2.05-.85L12 7.8Z"
        fill={`url(#${gradId})`}
      />
    </svg>
  );
}
