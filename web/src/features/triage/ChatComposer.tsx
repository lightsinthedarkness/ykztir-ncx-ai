import { useState } from "react";
import type { RefObject } from "react";
import { byteLength, bytesRemaining, MESSAGE_MAX_BYTES } from "../../lib/api/limits";
import styles from "./triage.module.css";

interface ChatComposerProps {
  disabled: boolean;
  streaming: boolean;
  /** The paste log is over its own limit, so sending is blocked until it is fixed. */
  blocked?: boolean;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  onSend: (content: string) => void;
  onStop: () => void;
}

/**
 * Message composer. The limit is UTF-8 bytes (backend String::len), not characters, so a
 * multi-byte character counts for its full encoded width.
 */
export function ChatComposer({
  disabled,
  streaming,
  blocked = false,
  textareaRef,
  onSend,
  onStop,
}: ChatComposerProps) {
  const [value, setValue] = useState("");
  const remaining = bytesRemaining(value, MESSAGE_MAX_BYTES);
  const overLimit = remaining < 0;
  const empty = value.trim().length === 0;
  const canSend = !disabled && !streaming && !overLimit && !empty && !blocked;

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
        placeholder="Tanya langkah SOP, tulis kode error ORA-/SBL-, atau jelaskan gejala... (Enter / Ctrl+Enter kirim)"
        aria-invalid={overLimit}
        aria-describedby="composer-counter"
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
          <span id="composer-counter" className={overLimit ? styles.counterOver : styles.counter}>
            {String(bytesRemaining(value, MESSAGE_MAX_BYTES))} byte tersisa dari{" "}
            {String(MESSAGE_MAX_BYTES)}
          </span>
          <span className={styles.kbdHint} aria-hidden="true">
            <kbd>/</kbd> fokus · <kbd>Ctrl+Enter</kbd> kirim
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
          Pesan melebihi 16 KiB ({String(byteLength(value))} byte terpakai).
        </p>
      ) : null}
    </div>
  );
}
