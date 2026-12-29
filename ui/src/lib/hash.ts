/* Hash display helpers (brief §5.2). Base64 always, never hex. */

import { encodeHashToBase64, type HoloHash } from "@holochain/client";

/** `abc123…wxyz` — `head` leading chars + `…` + last 4, from the base64 form. */
export function shortHash(hash: HoloHash | string, head = 6): string {
  const b64 = typeof hash === "string" ? hash : encodeHashToBase64(hash);
  if (b64.length <= head + 5) return b64;
  return `${b64.slice(0, head)}…${b64.slice(-4)}`;
}

export function toB64(hash: HoloHash | string): string {
  return typeof hash === "string" ? hash : encodeHashToBase64(hash);
}

/** Copy `text` to the clipboard, best-effort. */
export async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
