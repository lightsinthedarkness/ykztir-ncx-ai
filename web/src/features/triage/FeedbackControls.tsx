import { useState } from "react";
import type {
  FeedbackDto,
  FeedbackReasonCode,
  SubmitFeedbackRequest,
} from "../../lib/api/types";
import styles from "./triage.module.css";

const MAX_NOTE_CHARS = 500;

const REASON_OPTIONS: ReadonlyArray<{ value: FeedbackReasonCode; label: string }> = [
  { value: "inaccurate", label: "Tidak akurat" },
  { value: "incomplete", label: "Belum lengkap" },
  { value: "wrong_sop", label: "SOP kurang tepat" },
  { value: "unsafe_or_off_topic", label: "Di luar cakupan / tidak aman" },
  { value: "other", label: "Lainnya" },
];

interface FeedbackControlsProps {
  turnIndex: number;
  existing: FeedbackDto | undefined;
  onSubmit: (payload: SubmitFeedbackRequest) => Promise<FeedbackDto>;
}

/** Accessible per-turn rating controls (WCAG 2.2 AA, zero inline styles). */
export function FeedbackControls({ turnIndex, existing, onSubmit }: FeedbackControlsProps) {
  const [formOpen, setFormOpen] = useState(false);
  const [reasonCode, setReasonCode] = useState<FeedbackReasonCode | "">(
    existing?.reason_code ?? "",
  );
  const [note, setNote] = useState(existing?.note ?? "");
  const [busy, setBusy] = useState(false);
  const [savedNotice, setSavedNotice] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const noteCount = Array.from(note.trim()).length;
  const noteTooLong = noteCount > MAX_NOTE_CHARS;

  const submitHelpful = async () => {
    setBusy(true);
    setErrorMessage(null);
    setSavedNotice(null);
    try {
      await onSubmit({ turn_index: turnIndex, rating: "helpful" });
      setFormOpen(false);
      setReasonCode("");
      setNote("");
      setSavedNotice("Masukan tersimpan.");
    } catch {
      setErrorMessage("Gagal menyimpan masukan. Coba lagi.");
    } finally {
      setBusy(false);
    }
  };

  const openUnhelpful = () => {
    setErrorMessage(null);
    setSavedNotice(null);
    setReasonCode(existing?.reason_code ?? "");
    setNote(existing?.note ?? "");
    setFormOpen(true);
  };

  const submitUnhelpful = async () => {
    if (noteTooLong) {
      return;
    }
    setBusy(true);
    setErrorMessage(null);
    setSavedNotice(null);
    try {
      const payload: SubmitFeedbackRequest = {
        turn_index: turnIndex,
        rating: "unhelpful",
      };
      if (reasonCode !== "") {
        payload.reason_code = reasonCode;
      }
      const trimmedNote = note.trim();
      if (trimmedNote.length > 0) {
        payload.note = trimmedNote;
      }
      await onSubmit(payload);
      setFormOpen(false);
      setSavedNotice("Masukan tersimpan.");
    } catch {
      setErrorMessage("Gagal menyimpan masukan. Coba lagi.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={styles.feedbackBar}>
      <div className={styles.feedbackActions}>
        <button
          type="button"
          className={
            existing?.rating === "helpful"
              ? styles.feedbackButton + " " + styles.feedbackButtonActive
              : styles.feedbackButton
          }
          aria-pressed={existing?.rating === "helpful"}
          disabled={busy}
          onClick={() => void submitHelpful()}
        >
          Membantu
        </button>
        <button
          type="button"
          className={
            existing?.rating === "unhelpful" || formOpen
              ? styles.feedbackButton + " " + styles.feedbackButtonActive
              : styles.feedbackButton
          }
          aria-pressed={existing?.rating === "unhelpful"}
          disabled={busy}
          onClick={openUnhelpful}
        >
          Perlu perbaikan
        </button>
        {savedNotice === null ? null : (
          <span role="status" className={styles.counter}>
            {savedNotice}
          </span>
        )}
      </div>
      {errorMessage === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
          {errorMessage}
        </p>
      )}
      {formOpen ? (
        <div className={styles.feedbackForm}>
          <label className={styles.feedbackLabel} htmlFor={"fb-reason-" + String(turnIndex)}>
            Alasan (opsional)
          </label>
          <select
            id={"fb-reason-" + String(turnIndex)}
            className={styles.feedbackSelect}
            value={reasonCode}
            disabled={busy}
            onChange={(event) => setReasonCode(event.target.value as FeedbackReasonCode | "")}
          >
            <option value="">Pilih alasan...</option>
            {REASON_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
          <label className={styles.feedbackLabel} htmlFor={"fb-note-" + String(turnIndex)}>
            Catatan (opsional, maks 500 karakter)
          </label>
          <textarea
            id={"fb-note-" + String(turnIndex)}
            className={styles.feedbackTextarea}
            value={note}
            disabled={busy}
            rows={2}
            onChange={(event) => setNote(event.target.value)}
          />
          <div className={styles.composerRow}>
            <span className={noteTooLong ? styles.counter + " " + styles.counterOver : styles.counter}>
              {noteCount}/{MAX_NOTE_CHARS} karakter
            </span>
            <div className={styles.feedbackActions}>
              <button
                type="button"
                className={styles.ghostButton}
                disabled={busy}
                onClick={() => setFormOpen(false)}
              >
                Batal
              </button>
              <button
                type="button"
                className={styles.feedbackSubmit}
                disabled={busy || noteTooLong}
                onClick={() => void submitUnhelpful()}
              >
                Kirim masukan
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
