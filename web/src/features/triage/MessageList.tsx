import { useEffect, useRef, useState } from "react";
import { SafeMarkdown } from "../../components/SafeMarkdown";
import { copyText } from "../../lib/clipboard";
import type {
  CitationsEvent,
  FeedbackDto,
  GroundingStatus,
  MessageDto,
  StatusEvent,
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
  SESSION_TOKEN_BUDGET_EXHAUSTED: "Batas token sesi tercapai — mulai sesi baru",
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
  REPLY_SANITIZED: "Jawaban disanitasi",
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

const COPY_RESET_MS = 2000;

interface CopyAnswerButtonProps {
  content: string;
}

function CopyAnswerButton({ content }: CopyAnswerButtonProps) {
  const [copied, setCopied] = useState(false);
  const mountedRef = useRef(true);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (timerRef.current !== null) {
        clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };
  }, []);

  const handleCopy = () => {
    void copyText(content).then((ok) => {
      if (!mountedRef.current || !ok) {
        return;
      }
      setCopied(true);
      if (timerRef.current !== null) {
        clearTimeout(timerRef.current);
      }
      timerRef.current = setTimeout(() => {
        if (mountedRef.current) {
          setCopied(false);
        }
        timerRef.current = null;
      }, COPY_RESET_MS);
    });
  };

  return (
    <span className={styles.copyAnswerWrap}>
      <button
        type="button"
        className={
          copied
            ? styles.copyAnswerButton + " " + styles.copyAnswerButtonCopied
            : styles.copyAnswerButton
        }
        aria-label={copied ? "Jawaban tersalin" : "Salin jawaban"}
        onClick={handleCopy}
      >
        {copied ? "Tersalin" : "Salin"}
      </button>
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {copied ? "Jawaban berhasil disalin" : ""}
      </span>
    </span>
  );
}

interface MessageListProps {
  messages: MessageDto[];
  notices: Notice[];
  failure: StreamFailure | null;
  partial: boolean;
  streaming: boolean;
  hasStreamedTokens?: boolean;
  citations: CitationsEvent | null;
  /** Live `event: status` phase from the server (ephemeral progress label). */
  turnStatus?: StatusEvent | null;
  /** Turns flagged by a late `GROUNDING_UNVERIFIED` notice. */
  unverifiedTurns?: Record<number, boolean>;
  /** Server-owned final grounding_status for trailing citations. */
  groundingStatus?: GroundingStatus | null;
  suggestions?: string[];
  closed?: boolean;
  blocked?: boolean;
  verdictKind?: VerdictKind | null;
  feedbackByTurn?: Record<number, FeedbackDto>;
  onSubmitFeedback?: (payload: SubmitFeedbackRequest) => Promise<FeedbackDto>;
  onSelectSuggestion?: (prompt: string) => void;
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

function streamingStatusText(
  citations: CitationsEvent | null,
  hasTokens: boolean,
  turnStatus: StatusEvent | null,
): string {
  if (hasTokens) {
    return "Menulis jawaban...";
  }
  if (turnStatus !== null) {
    return turnStatus.label;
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

function resolveStreamStep(
  citations: CitationsEvent | null,
  hasTokens: boolean,
  turnStatus: StatusEvent | null,
): 1 | 2 | 3 | 4 {
  if (hasTokens) {
    return 4;
  }
  if (turnStatus?.phase === "verifying_grounding") {
    return 3;
  }
  if (turnStatus?.phase === "drafting_answer") {
    return 2;
  }
  if (turnStatus?.phase === "retrieving_sop") {
    return 1;
  }
  return citations !== null && citations.hits.length > 0 ? 2 : 1;
}

const STEP_PHASE_LABEL: Record<1 | 2 | 3 | 4, string> = {
  1: "Pencarian SOP",
  2: "Menganalisa SOP",
  3: "Verifikasi SOP",
  4: "Menyusun jawaban",
};

/** Conversation log. Everything renders as text: no raw HTML reaches this tree. */
export function MessageList({
  messages,
  notices,
  failure,
  partial,
  streaming,
  hasStreamedTokens,
  citations,
  turnStatus = null,
  unverifiedTurns,
  groundingStatus = null,
  suggestions = [],
  closed = false,
  blocked = false,
  verdictKind = null,
  feedbackByTurn,
  onSubmitFeedback,
  onSelectSuggestion,
  onReload,
}: MessageListProps) {
  const [elapsedSecs, setElapsedSecs] = useState(0);

  useEffect(() => {
    if (!streaming) {
      setElapsedSecs(0);
      return;
    }
    setElapsedSecs(0);
    const id = setInterval(() => {
      setElapsedSecs((prev) => prev + 1);
    }, 1000);
    return () => {
      clearInterval(id);
    };
  }, [streaming]);

  const tokensStarted = hasStreamedTokens ?? hasActiveAssistantTokens(messages);
  const streamStep = resolveStreamStep(citations, tokensStarted, turnStatus);
  const hasGapBanner =
    citations?.status === "no_sop_match" ||
    messages.some((message) => message.citations?.status === "no_sop_match");
  const hasUnverifiedNotice = notices.some((notice) => notice.code === "GROUNDING_UNVERIFIED");
  const fillClass =
    streamStep === 4
      ? styles.streamingFillStep4
      : streamStep === 3
        ? styles.streamingFillStep3
        : streamStep === 2
          ? styles.streamingFillStep2
          : styles.streamingFillStep1;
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
                  {assistant &&
                  !(streaming && message.persisted === false) &&
                  message.content.trim().length > 0 ? (
                    <CopyAnswerButton content={message.content} />
                  ) : null}
                </div>
                {assistant ? (
                  <div className={styles.assistantBody}>
                    <SafeMarkdown markdown={message.content} />
                  </div>
                ) : (
                  <p className={styles.messageText}>{message.content}</p>
                )}
                {message.citations === null || (streaming && message.persisted === false) ? null : (
                  <CitationCardList
                    citations={message.citations}
                    unverifiedNotice={unverifiedTurns?.[message.turn_index] === true}
                    partial={partial && message.persisted === false}
                  />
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
        <div role="status" className={styles.streamingCard} data-step={String(streamStep)}>
          <div className={styles.streamingHeader}>
            <span className={styles.streamingDots} aria-hidden="true">
              <span className={styles.streamingDot} />
              <span className={styles.streamingDot} />
              <span className={styles.streamingDot} />
            </span>
            <span className={styles.streamingPhase}>{STEP_PHASE_LABEL[streamStep]}</span>
            <span className={styles.streamingText}>
              {streamingStatusText(citations, tokensStarted, turnStatus)}
            </span>
            <span className={styles.streamingTimer}>{String(elapsedSecs) + " dtk"}</span>
          </div>
          {turnStatus?.phase === "verifying_grounding" ? (
            <p className={styles.streamingHint}>
              Memeriksa akurasi langkah terhadap SOP resmi...
            </p>
          ) : null}
          <span className={styles.streamingTrack} aria-hidden="true">
            <span className={styles.streamingFill + " " + fillClass} />
          </span>
        </div>
      ) : null}
      {streaming && citations !== null && citations.hits.length > 0 ? (
        <CitationCardList citations={citations} streamingPreview />
      ) : null}
      {!streaming && verdictKind === "no_sop_match" && !hasGapBanner ? <GapBanner gap={null} /> : null}
      {!streaming && citations !== null ? (
        <CitationCardList
          citations={
            groundingStatus !== null
              ? { ...citations, grounding_status: groundingStatus }
              : citations
          }
          partial={partial}
          unverifiedNotice={hasUnverifiedNotice}
        />
      ) : null}
      {suggestions.length > 0 ? (
        <div
          className={styles.suggestionsRegion}
          role="group"
          aria-label="Saran pertanyaan lanjutan"
        >
          <span className={styles.suggestionsLabel}>Lanjutkan pertanyaan</span>
          <div className={styles.suggestionsList}>
            {suggestions.map((item) => (
              <button
                key={item}
                type="button"
                className={styles.suggestionChip}
                disabled={streaming || closed || blocked}
                onClick={() => onSelectSuggestion?.(item)}
              >
                {item}
              </button>
            ))}
          </div>
        </div>
      ) : null}
    </section>
  );
}
