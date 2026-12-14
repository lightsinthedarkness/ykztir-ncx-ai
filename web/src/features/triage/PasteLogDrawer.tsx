import { useEffect, useRef } from "react";
import { bytesRemaining, LOG_PASTE_MAX_BYTES } from "../../lib/api/limits";
import styles from "./triage.module.css";

interface PasteLogDrawerProps {
  open: boolean;
  value: string;
  disabled: boolean;
  onToggle: () => void;
  onClose?: () => void;
  onChange: (value: string) => void;
  onClear: () => void;
}

/**
 * Separate paste-log panel. It is attached to the next message; Enter here always inserts a
 * newline (never sends) so pasted stacks stay intact. Escape closes the drawer unless a modal
 * dialog is currently open on top.
 */
export function PasteLogDrawer({
  open,
  value,
  disabled,
  onToggle,
  onClose,
  onChange,
  onClear,
}: PasteLogDrawerProps) {
  const toggleRef = useRef<HTMLButtonElement>(null);
  const closeHandlerRef = useRef(onClose ?? onToggle);

  useEffect(() => {
    closeHandlerRef.current = onClose ?? onToggle;
  }, [onClose, onToggle]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") {
        return;
      }
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
        return;
      }
      event.preventDefault();
      closeHandlerRef.current();
      toggleRef.current?.focus();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const remaining = bytesRemaining(value, LOG_PASTE_MAX_BYTES);
  const overLimit = remaining < 0;
  return (
    <div>
      <button
        ref={toggleRef}
        type="button"
        className={styles.ghostButton}
        aria-expanded={open}
        aria-controls="paste-log-panel"
        onClick={onToggle}
      >
        {open ? "Tutup Paste Log" : "Buka Paste Log"}
      </button>
      {open ? (
        <div className={styles.drawer} id="paste-log-panel">
          <p className={styles.banner + " " + styles.bannerInfo}>
            Log yang ditempel akan otomatis di-scrub dari password/token sebelum diproses. Tekan
            Esc untuk menutup panel.
          </p>
          <label className="sr-only" htmlFor="paste-log">
            Paste log
          </label>
          <textarea
            id="paste-log"
            className={styles.pasteTextarea}
            value={value}
            disabled={disabled}
            aria-invalid={overLimit}
            aria-describedby="paste-log-counter"
            onChange={(event) => onChange(event.target.value)}
          />
          <div className={styles.composerRow}>
            <span id="paste-log-counter" className={overLimit ? styles.counterOver : styles.counter}>
              {String(remaining)} byte tersisa dari {String(LOG_PASTE_MAX_BYTES)}
            </span>
            <button
              type="button"
              className={styles.ghostButton}
              disabled={disabled || value.length === 0}
              onClick={onClear}
            >
              Kosongkan
            </button>
          </div>
          {overLimit ? (
            <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
              Log melebihi 200 KiB.
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}
