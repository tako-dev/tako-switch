import { useMemo } from "react";
import { encodeQrMatrix, qrMatrixToSvgPath } from "../../lib/qrcode";

export interface QrSvgProps {
  url: string;
  size?: number;
  quietZone?: number;
  ariaLabel?: string;
  className?: string;
  testId?: string;
}

export function QrSvg({
  url,
  size = 132,
  quietZone = 2,
  ariaLabel,
  className = "block rounded-md bg-white",
  testId,
}: QrSvgProps) {
  const { viewBox, path } = useMemo(() => {
    const matrix = encodeQrMatrix(url);
    return qrMatrixToSvgPath(matrix, quietZone);
  }, [url, quietZone]);

  return (
    <svg
      width={size}
      height={size}
      viewBox={`0 0 ${viewBox} ${viewBox}`}
      shapeRendering="crispEdges"
      role="img"
      aria-label={ariaLabel ?? `二维码 ${url}`}
      data-testid={testId}
      data-qr-url={url}
      className={className}
    >
      <rect width={viewBox} height={viewBox} fill="#ffffff" />
      <path d={path} fill="#111827" />
    </svg>
  );
}
