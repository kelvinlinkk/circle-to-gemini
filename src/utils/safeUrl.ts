import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";

export function isAllowedExternalUrl(raw: string | undefined | null): boolean {
  if (!raw) return false;
  const trimmed = raw.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  return (
    lower.startsWith("https://") ||
    lower.startsWith("http://") ||
    lower.startsWith("mailto:")
  );
}

export async function safeOpenExternalUrl(
  raw: string | undefined | null,
  sideWindow = false
): Promise<void> {
  if (!isAllowedExternalUrl(raw) || !raw) return;
  const target = raw.trim();
  try {
    await invoke("open_safe_url", { url: target, sideWindow });
  } catch {
    await openUrl(target);
  }
}
