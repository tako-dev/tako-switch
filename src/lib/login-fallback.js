export const OPEN_URL_MANUAL_MARKER = "OPEN_URL_MANUAL:";

export function manualUrlFromError(error) {
  const idx = String(error).indexOf(OPEN_URL_MANUAL_MARKER);
  if (idx < 0) return null;
  const url = String(error).slice(idx + OPEN_URL_MANUAL_MARKER.length).trim();
  if (!url.startsWith("https://") && !url.startsWith("http://")) return null;
  return url;
}

export function displayErrorText(error) {
  const text = String(error);
  const idx = text.indexOf(OPEN_URL_MANUAL_MARKER);
  return (idx < 0 ? text : text.slice(0, idx)).trim();
}
