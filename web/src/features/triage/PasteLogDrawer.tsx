import { bytesRemaining, LOG_PASTE_MAX_BYTES } from "../../lib/api/limits";
import styles from "./triage.module.css";

interface PasteLogDrawerProps {
  open: boolean;
  value: string;
  disabled: boolean;
  onToggle: () => void;
  onChange: (value: string) => void;
  onClear: () => void;
}

/**
 * Separate paste-log panel. It is attached to the next message; Enter here always inserts a
 * newline (never sends) so pasted stacks stay intact.
 */
export function PasteLogDrawer({
  open,
  value,
  disabled,
  onToggle,
  onChange,
  onClear,
}: PasteLogDrawerProps) {
  const remaining = bytesRemaining(value, LOG_PASTE_MAX_BYTES);
  const overLimit = remaining < 0;
  return (
    <div>
      <button type="button" className={styles.ghostButton} onClick={onToggle}>
        {open ? "Tutup Paste Log" : "Buka Paste Log"}
      </button>
      {open ? (
        <div className={styles.drawer}>
          <p className={styles.banner + " " + styles.bannerInfo}>
            Log yang ditempel akan otomatis di-scrub dari password/token sebelum diproses.
          </p>
          <label className="sr-only" htmlFor="paste-log">
            Paste log
          </label>
          <textarea
            id="paste-log"
            className={styles.textarea}
            value={value}
            disabled={disabled}
            onChange={(event) => onChange(event.target.value)}
          />
          <div className={styles.composerRow}>
            <span className={overLimit ? styles.counterOver : styles.counter}>
              {String(remaining)} byte tersisa dari {String(LOG_PASTE_MAX_BYTES)}
            </span>
            <button type="button" className={styles.ghostButton} onClick={onClear}>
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
