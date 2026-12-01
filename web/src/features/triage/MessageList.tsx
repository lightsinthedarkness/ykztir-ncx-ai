import type { CitationsEvent, MessageCitationsEnvelope, MessageDto } from "../../lib/api/types";
import type { Notice, StreamFailure } from "./types";
import styles from "./triage.module.css";

const ERROR_LABEL: Record<string, string> = {
  TURN_TIMEOUT: "Jawaban melewati batas waktu",
  MODEL_UNAVAILABLE: "Model triage tidak tersedia",
  PROVIDER_FALLBACK_EXHAUSTED: "Semua penyedia model gagal",
  STAGE_STALLED: "Tahap tidak berkembang",
  SLOT_INCOMPLETE: "Slot wajib belum lengkap",
  LOOP_BUDGET_EXHAUSTED: "Batas putaran habis",
  NO_PROGRESS: "Tidak ada kemajuan",
  SESSION_CLOSED: "Sesi sudah ditutup",
  TURN_IN_FLIGHT: "Giliran sebelumnya masih diproses",
  PAYLOAD_TOO_LARGE: "Pesan melebihi batas ukuran",
  SESSION_NOT_FOUND: "Sesi tidak ditemukan",
};

const NOTICE_LABEL: Record<string, string> = {
  ZERO_DB_REFUSAL: "Permintaan eksekusi ditolak (advisory-only)",
  INJECTION_REFUSED: "Permintaan injection ditolak",
  PROVIDER_FALLBACK: "Model fallback dipakai",
  CONTEXT_COMPACTED: "Konteks diringkas",
};

function describeFailure(failure: StreamFailure): string {
  if (failure.code === "STAGE_CONFLICT") {
    if (failure.reason === "TURN_IN_FLIGHT") {
      return "Giliran sebelumnya masih diproses.";
    }
    if (failure.reason === "SESSION_CLOSED") {
      return "Sesi sudah ditutup.";
    }
    return "Konflik tahap: " + (failure.reason ?? failure.message);
  }
  const label = ERROR_LABEL[failure.code] ?? failure.code;
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return label + suffix;
}

function describeCitations(citations: MessageCitationsEnvelope): string {
  if (citations.status === "no_sop_match") {
    return "Tidak ada SOP yang cocok — tercatat sebagai SOP-Gap.";
  }
  if (citations.hits.length === 0) {
    return "Tidak ada sitasi.";
  }
  const first = citations.hits[0];
  const heading = first === undefined ? "" : " — " + first.section_heading;
  return String(citations.hits.length) + " sitasi SOP" + heading;
}

interface MessageListProps {
  messages: MessageDto[];
  notices: Notice[];
  failure: StreamFailure | null;
  partial: boolean;
  streaming: boolean;
  citations: CitationsEvent | null;
  onReload?: () => void;
}

/** Conversation log. Everything renders as text: no raw HTML reaches this tree. */
export function MessageList({
  messages,
  notices,
  failure,
  partial,
  streaming,
  citations,
  onReload,
}: MessageListProps) {
  return (
    <section aria-label="Percakapan triage">
      {notices.length === 0 ? null : (
        <ul className={styles.examples}>
          {notices.map((notice) => (
            <li
              key={notice.code + notice.message}
              role="status"
              className={styles.banner + " " + styles.bannerWarn}
            >
              {NOTICE_LABEL[notice.code] ?? notice.code}: {notice.message}
            </li>
          ))}
        </ul>
      )}
      {failure === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
          {describeFailure(failure)}
        </p>
      )}
      {partial ? (
        <p role="status" className={styles.banner + " " + styles.bannerWarn}>
          Jawaban terpotong — turn bisa diulang.{" "}
          {onReload === undefined ? null : (
            <button type="button" className={styles.ghostButton} onClick={onReload}>
              Muat ulang sesi
            </button>
          )}
        </p>
      ) : null}
      <ol className={styles.messages} role="log" aria-live="polite" aria-atomic="false">
        {messages.map((message) => {
          const assistant = message.role !== "user";
          return (
            <li
              key={String(message.turn_index) + "-" + message.role}
              className={
                assistant ? styles.message + " " + styles.messageAssistant : styles.message
              }
            >
              <span className={styles.messageRole}>{assistant ? "Asisten" : "Anda"}</span>
              <p className={styles.messageText}>{message.content}</p>
              {message.citations === null ? null : (
                <p className={styles.citationSummary}>{describeCitations(message.citations)}</p>
              )}
            </li>
          );
        })}
      </ol>
      {streaming ? (
        <p role="status" className={styles.counter}>
          Asisten sedang menjawab...
        </p>
      ) : null}
      {citations === null ? null : (
        <p className={styles.citationSummary}>
          Sitasi terbaru: {citations.status === "matched" ? "cocok" : "tanpa SOP"} (
          {String(citations.hits.length)} hit)
        </p>
      )}
    </section>
  );
}
