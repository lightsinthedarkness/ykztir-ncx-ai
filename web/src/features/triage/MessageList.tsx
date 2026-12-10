import { SafeMarkdown } from "../../components/SafeMarkdown";
import type {
  CitationsEvent,
  FeedbackDto,
  MessageDto,
  SubmitFeedbackRequest,
  VerdictKind,
} from "../../lib/api/types";
import { CitationCardList } from "./CitationCardList";
import { FeedbackControls } from "./FeedbackControls";
import { GapBanner } from "./GapBanner";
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
  GROUNDING_UNVERIFIED: "Verifikasi grounding tidak selesai",
};

function withRequestId(label: string, failure: StreamFailure): string {
  return failure.requestId === undefined
    ? label
    : label + " (ID permintaan: " + failure.requestId + ")";
}

function describeFailure(failure: StreamFailure): string {
  if (failure.code === "STAGE_CONFLICT") {
    if (failure.reason === "TURN_IN_FLIGHT") {
      return withRequestId("Giliran sebelumnya masih diproses.", failure);
    }
    if (failure.reason === "SESSION_CLOSED") {
      return withRequestId("Sesi sudah ditutup.", failure);
    }
    return withRequestId("Konflik tahap: " + (failure.reason ?? failure.message), failure);
  }
  const label = ERROR_LABEL[failure.code] ?? failure.code;
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return label + suffix;
}

interface MessageListProps {
  messages: MessageDto[];
  notices: Notice[];
  failure: StreamFailure | null;
  partial: boolean;
  streaming: boolean;
  hasStreamedTokens?: boolean;
  citations: CitationsEvent | null;
  verdictKind?: VerdictKind | null;
  feedbackByTurn?: Record<number, FeedbackDto>;
  onSubmitFeedback?: (payload: SubmitFeedbackRequest) => Promise<FeedbackDto>;
  onReload?: () => void;
}

function hasActiveAssistantTokens(messages: MessageDto[]): boolean {
  return messages.some(
    (message) =>
      message.role === "assistant" &&
      message.persisted === false &&
      message.content.length > 0,
  );
}

function streamingStatusText(citations: CitationsEvent | null, hasTokens: boolean): string {
  if (hasTokens) {
    return "Menulis jawaban...";
  }
  if (citations !== null && citations.hits.length > 0) {
    return (
      "Membaca " +
      String(citations.hits.length) +
      " referensi SOP dan menyusun jawaban..."
    );
  }
  return "Mencari referensi SOP yang relevan...";
}

/** Conversation log. Everything renders as text: no raw HTML reaches this tree. */
export function MessageList({
  messages,
  notices,
  failure,
  partial,
  streaming,
  hasStreamedTokens,
  citations,
  verdictKind = null,
  feedbackByTurn,
  onSubmitFeedback,
  onReload,
}: MessageListProps) {
  const tokensStarted = hasStreamedTokens ?? hasActiveAssistantTokens(messages);
  const hasGapBanner =
    citations?.status === "no_sop_match" ||
    messages.some((message) => message.citations?.status === "no_sop_match");
  return (
    <section aria-label="Percakapan triage">
      {notices.length === 0 ? null : (
        <ul className={styles.examples}>
          {notices.map((notice) => (
            <li
              key={notice.code + notice.message}
              className={styles.banner + " " + styles.bannerWarn}
            >
              <span role="status">
                {NOTICE_LABEL[notice.code] ?? notice.code}: {notice.message}
              </span>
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
      <div role="log" aria-live="polite" aria-atomic="false">
        <ol className={styles.messages}>
          {messages.map((message) => {
            const assistant = message.role !== "user";
            return (
              <li
                key={String(message.turn_index) + "-" + message.role}
                className={
                  assistant ? styles.message + " " + styles.messageAssistant : styles.message + " " + styles.messageUser
                }
              >
                <div className={styles.messageHeader}>
                  {assistant ? <span className={styles.avatarAssistant} aria-hidden="true">AI</span> : null}
                  <span className={styles.messageRole}>{assistant ? "Asisten" : "Anda"}</span>
                </div>
                {assistant ? (
                  <div className={styles.assistantBody}>
                    <SafeMarkdown markdown={message.content} />
                  </div>
                ) : (
                  <p className={styles.messageText}>{message.content}</p>
                )}
                {message.citations === null || (streaming && message.persisted === false) ? null : (
                  <CitationCardList citations={message.citations} />
                )}
                {message.role === "assistant" &&
                message.persisted !== false &&
                !streaming &&
                onSubmitFeedback !== undefined ? (
                  <FeedbackControls
                    turnIndex={message.turn_index}
                    existing={feedbackByTurn?.[message.turn_index]}
                    onSubmit={onSubmitFeedback}
                  />
                ) : null}
              </li>
            );
          })}
        </ol>
      </div>
      {streaming ? (
        <p role="status" className={styles.streamingIndicator}>
          <span className={styles.streamingDot} aria-hidden="true" />
          {streamingStatusText(citations, tokensStarted)}
        </p>
      ) : null}
      {!streaming && verdictKind === "no_sop_match" && !hasGapBanner ? <GapBanner gap={null} /> : null}
      {!streaming && citations !== null ? <CitationCardList citations={citations} /> : null}
    </section>
  );
}
