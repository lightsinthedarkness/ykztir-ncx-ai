import { useState } from "react";
import type { ReactNode, RefObject } from "react";
import { byteLength, MESSAGE_MAX_BYTES } from "../../lib/api/limits";
import styles from "./triage.module.css";

interface ChatComposerProps {
  disabled: boolean;
  streaming: boolean;
  /** The paste log is over its own limit, so sending is blocked until it is fixed. */
  blocked?: boolean;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** Optional toolbar slot (e.g. Paste Log trigger + attached line badge). */
  leadingToolbar?: ReactNode;
  onSend: (content: string) => void;
  onStop: () => void;
}

const COUNTER_THRESHOLD = 0.7;

/**
 * Message composer. Capacity counter stays hidden below 70% and renders KB + percent at >= 70%.
 * Limit is UTF-8 bytes (backend String::len), not characters.
 */
export function ChatComposer({
  disabled,
  streaming,
  blocked = false,
  textareaRef,
  leadingToolbar,
  onSend,
  onStop,
}: ChatComposerProps) {
  const [value, setValue] = useState("");
  const usedBytes = byteLength(value);
  const ratio = usedBytes / MESSAGE_MAX_BYTES;
  const showCounter = ratio >= COUNTER_THRESHOLD;
  const overLimit = usedBytes > MESSAGE_MAX_BYTES;
  const empty = value.trim().length === 0;
  const canSend = !disabled && !streaming && !overLimit && !empty && !blocked;
  const kbLabel = (usedBytes / 1024).toFixed(1) + " KB · " + String(Math.round(ratio * 100)) + "%";

  const submit = () => {
    if (!canSend) {
      return;
    }
    onSend(value);
    setValue("");
  };

  return (
    <div className={styles.composer}>
      <label className="sr-only" htmlFor="triage-composer">
        Pesan triage
      </label>
      <textarea
        ref={textareaRef}
        id="triage-composer"
        className={styles.textarea}
        value={value}
        disabled={disabled || streaming}
        placeholder="Tanya langkah SOP, tulis kode error ORA-/SBL-, atau jelaskan gejala…"
        aria-invalid={overLimit}
        aria-describedby={showCounter ? "composer-counter" : undefined}
        onChange={(event) => setValue(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && (event.ctrlKey || event.metaKey || !event.shiftKey)) {
            event.preventDefault();
            submit();
          }
        }}
      />
      <div className={styles.composerRow}>
        <div className={styles.composerMeta}>
          {leadingToolbar}
          {showCounter ? (
            <span id="composer-counter" className={overLimit ? styles.counterOver : styles.counter}>
              {kbLabel}
            </span>
          ) : null}
          <span className={styles.kbdHint} aria-hidden="true">
            <kbd>/</kbd> fokus · <kbd>Enter</kbd> kirim · <kbd>Shift+Enter</kbd> baris baru
          </span>
        </div>
        <div className={styles.filters}>
          {streaming ? (
            <button type="button" className={styles.ghostButton} onClick={onStop}>
              Hentikan
            </button>
          ) : null}
          <button
            type="button"
            className={styles.primaryButton}
            disabled={!canSend}
            onClick={submit}
          >
            Kirim
          </button>
        </div>
      </div>
      {overLimit ? (
        <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
          Pesan melebihi 16 KiB ({String(usedBytes)} byte terpakai).
        </p>
      ) : null}
    </div>
  );
}
