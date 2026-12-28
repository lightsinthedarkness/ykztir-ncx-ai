import { useEffect, useRef } from "react";
import type { RefObject } from "react";
import { bytesRemaining, LOG_PASTE_MAX_BYTES } from "../../lib/api/limits";
import styles from "./triage.module.css";

function countLogLines(value: string): number {
  if (value.trim().length === 0) {
    return 0;
  }
  return value.replace(/\r\n/g, "\n").split("\n").length;
}

interface PasteLogTriggerProps {
  open: boolean;
  value: string;
  triggerRef?: RefObject<HTMLButtonElement | null>;
  onToggle: () => void;
}

/** Compact toolbar trigger for Paste Log with `Log terlampir · N baris` badge when populated. */
export function PasteLogTrigger({ open, value, triggerRef, onToggle }: PasteLogTriggerProps) {
  const lineCount = countLogLines(value);
  return (
    <span className={styles.pasteTriggerGroup}>
      <button
        ref={triggerRef}
        type="button"
        className={styles.ghostButton}
        aria-expanded={open}
        aria-controls="paste-log-panel"
        onClick={onToggle}
      >
        {open ? "Tutup Paste Log" : "Buka Paste Log"}
      </button>
      {lineCount > 0 ? (
        <span className={styles.badge + " " + styles.badgeOk}>
          {"Log terlampir · " + String(lineCount) + " baris"}
        </span>
      ) : null}
    </span>
  );
}

interface PasteLogPanelProps {
  open: boolean;
  value: string;
  disabled: boolean;
  toggleRef?: RefObject<HTMLButtonElement | null>;
  onClose: () => void;
  onChange: (value: string) => void;
  onClear: () => void;
}

/** Collapsible paste-log panel attached to the next turn. */
export function PasteLogPanel({
  open,
  value,
  disabled,
  toggleRef,
  onClose,
  onChange,
  onClear,
}: PasteLogPanelProps) {
  const closeHandlerRef = useRef(onClose);

  useEffect(() => {
    closeHandlerRef.current = onClose;
  }, [onClose]);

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
      toggleRef?.current?.focus();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open, toggleRef]);

  if (!open) {
    return null;
  }

  const remaining = bytesRemaining(value, LOG_PASTE_MAX_BYTES);
  const overLimit = remaining < 0;
  return (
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
  );
}

interface PasteLogDrawerProps {
  open: boolean;
  value: string;
  disabled: boolean;
  onToggle: () => void;
  onClose?: () => void;
  onChange: (value: string) => void;
  onClear: () => void;
}

/** Combined drawer (kept for direct standalone usage and existing tests). */
export function PasteLogDrawer({
  open,
  value,
  disabled,
  onToggle,
  onClose,
  onChange,
  onClear,
}: PasteLogDrawerProps) {
  const toggleRef = useRef<HTMLButtonElement | null>(null);
  return (
    <div>
      <PasteLogTrigger open={open} value={value} triggerRef={toggleRef} onToggle={onToggle} />
      <PasteLogPanel
        open={open}
        value={value}
        disabled={disabled}
        toggleRef={toggleRef}
        onClose={onClose ?? onToggle}
        onChange={onChange}
        onClear={onClear}
      />
    </div>
  );
}
