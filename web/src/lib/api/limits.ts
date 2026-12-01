/**
 * Wire limits from the Rust API (sessions.rs:46-47). Counted in UTF-8 bytes, not characters:
 * the backend compares String::len(), which is the byte length.
 */
export const MESSAGE_MAX_BYTES = 16 * 1024;
export const LOG_PASTE_MAX_BYTES = 200 * 1024;

export function byteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

export function bytesRemaining(value: string, max: number): number {
  return max - byteLength(value);
}
