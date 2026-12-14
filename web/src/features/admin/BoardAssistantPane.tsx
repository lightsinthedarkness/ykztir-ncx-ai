import { useEffect, useRef, useState } from "react";
import { SafeMarkdown } from "../../components/SafeMarkdown";
import { api } from "../../lib/api/client";
import type { KanbanCardDto } from "../../lib/api/types";
import { useTriageSession, toFailure } from "../triage/useTriageSession";
import type { StreamFailure } from "../triage/types";
import adminStyles from "./admin.module.css";
import styles from "./KanbanBoardPage.module.css";

interface BoardAssistantPaneProps {
  selectedCard: KanbanCardDto | null;
  onClearCard: () => void;
  onClose: () => void;
}

/**
 * Vibe-Kanban inspired side-panel AI chat for admin_sop operations.
 * Lazily creates a GENERAL triage session on the first message and streams grounded answers.
 */
export function BoardAssistantPane({
  selectedCard,
  onClearCard,
  onClose,
}: BoardAssistantPaneProps) {
  const scopeKey = selectedCard === null ? "__board__" : selectedCard.card_id;
  const [sessionsByScope, setSessionsByScope] = useState<Record<string, string>>({});
  const sessionId = sessionsByScope[scopeKey];
  const [pendingPrompt, setPendingPrompt] = useState<{
    targetSessionId: string;
    content: string;
    logPaste: string | undefined;
  } | null>(null);
  const [draft, setDraft] = useState("");
  const [creating, setCreating] = useState(false);
  const [createFailure, setCreateFailure] = useState<StreamFailure | null>(null);
  const triage = useTriageSession(sessionId);
  const sentPendingRef = useRef<string | null>(null);

  const { loadedSessionId, failure: sessionFailure, sendTurn } = triage;
  useEffect(() => {
    if (pendingPrompt === null || sessionId === undefined) {
      return;
    }
    if (
      pendingPrompt.targetSessionId !== sessionId ||
      loadedSessionId !== sessionId ||
      sessionFailure !== null
    ) {
      return;
    }
    const key = sessionId + ":" + pendingPrompt.content;
    if (sentPendingRef.current === key) {
      return;
    }
    sentPendingRef.current = key;
    const toSend = pendingPrompt;
    setPendingPrompt(null);
    void sendTurn(toSend.content, toSend.logPaste);
  }, [pendingPrompt, sessionId, loadedSessionId, sessionFailure, sendTurn]);

  const sendMessage = async (rawText: string) => {
    const text = rawText.trim();
    if (text.length === 0 || creating || triage.streaming) {
      return;
    }
    setCreateFailure(null);
    // Pass untrusted Kanban card content via `log_paste` so the backend scrubs and frames it
    // inside `<untrusted_log_paste>` instead of mixing it into the admin's own prompt (ASI06).
    const cardContext =
      selectedCard === null
        ? undefined
        : "[Konteks Kartu Kanban: " +
          selectedCard.title +
          " | Kolom: " +
          selectedCard.column_status +
          " | Jenis: " +
          selectedCard.card_kind +
          " | Prioritas: " +
          selectedCard.priority +
          (selectedCard.description.length > 0 ? " | Deskripsi: " + selectedCard.description : "") +
          "]";

    if (sessionId === undefined) {
      setCreating(true);
      try {
        const created = await api.createSession("GENERAL");
        setDraft("");
        setPendingPrompt({
          targetSessionId: created.session_id,
          content: text,
          logPaste: cardContext,
        });
        setSessionsByScope((prev) => ({ ...prev, [scopeKey]: created.session_id }));
      } catch (caught) {
        setCreateFailure(toFailure(caught));
      } finally {
        setCreating(false);
      }
      return;
    }
    setDraft("");
    void sendTurn(text, cardContext);
  };

  const busy = creating || triage.streaming;
  const activeFailure = createFailure ?? triage.failure;

  return (
    <aside className={styles.assistantPane} aria-label="Panel Asisten AI Kanban">
      <div className={styles.assistantHeader}>
        <div className={styles.assistantTitleGroup}>
          <span className={styles.assistantBadge} aria-hidden="true">
            AI
          </span>
          <div>
            <h2 className={styles.assistantTitle}>Asisten Operasi AI</h2>
            <p className={styles.assistantSubtitle}>Vibe-Kanban Split Chat · Advisory-Only</p>
          </div>
        </div>
        <button
          type="button"
          className={adminStyles.button}
          aria-label="Tutup asisten AI"
          onClick={onClose}
        >
          Tutup
        </button>
      </div>

      {selectedCard === null ? null : (
        <div className={styles.cardContextBox}>
          <div className={styles.cardContextHead}>
            <span className={styles.cardContextLabel}>Konteks Kartu Aktif</span>
            <button type="button" className={styles.textAction} onClick={onClearCard}>
              Lepas
            </button>
          </div>
          <p className={styles.cardContextTitle}>{selectedCard.title}</p>
          {selectedCard.description.length > 0 ? (
            <p className={styles.cardContextDesc}>{selectedCard.description}</p>
          ) : null}
          <div className={styles.quickPrompts}>
            <button
              type="button"
              className={styles.quickPromptChip}
              disabled={busy}
              onClick={() =>
                void sendMessage(
                  "Ringkas konteks kartu ini dan berikan langkah tindak lanjut manual sesuai SOP.",
                )
              }
            >
              Ringkas &amp; Saran Tindakan
            </button>
            <button
              type="button"
              className={styles.quickPromptChip}
              disabled={busy}
              onClick={() =>
                void sendMessage(
                  "Apa checklist verifikasi sebelum menyetujui atau menutup kartu ini?",
                )
              }
            >
              Checklist Review
            </button>
          </div>
        </div>
      )}

      {activeFailure === null ? null : (
        <p role="alert" className={adminStyles.banner + " " + adminStyles.bannerError}>
          {activeFailure.code}: {activeFailure.message}
        </p>
      )}

      <div role="log" aria-live="polite" aria-label="Percakapan AI Kanban" className={styles.assistantLogWrap}>
        <ol className={styles.assistantLog}>
          {triage.messages.length === 0 ? (
            <li className={styles.assistantEmpty}>
              Pilih kartu Kanban lalu klik <strong>Tanya AI</strong>, atau ketik pertanyaan
              operasional langsung di bawah.
            </li>
          ) : (
            triage.messages.map((msg) => {
              const isAssistant = msg.role !== "user";
              return (
                <li
                  key={String(msg.turn_index) + "-" + msg.role}
                  className={isAssistant ? styles.chatBubbleAi : styles.chatBubbleUser}
                >
                  <span className={styles.chatRole}>{isAssistant ? "Asisten" : "Anda"}</span>
                  {isAssistant ? (
                    <SafeMarkdown markdown={msg.content} />
                  ) : (
                    <p className={styles.chatUserText}>{msg.content}</p>
                  )}
                </li>
              );
            })
          )}
        </ol>
      </div>

      {triage.streaming ? (
        <p role="status" className={styles.assistantStatus}>
          Asisten sedang menjawab...
        </p>
      ) : null}

      <div className={styles.assistantComposer}>
        <label className="sr-only" htmlFor="kanban-ai-prompt">
          Tanya AI tentang kartu atau otomasi
        </label>
        <textarea
          id="kanban-ai-prompt"
          className={styles.assistantTextarea}
          value={draft}
          disabled={busy}
          placeholder="Tanya AI terkait kartu, SOP, atau approval..."
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              void sendMessage(draft);
            }
          }}
        />
        <div className={styles.assistantComposerActions}>
          {triage.streaming ? (
            <button type="button" className={adminStyles.button} onClick={triage.stop}>
              Hentikan
            </button>
          ) : null}
          <button
            type="button"
            className={adminStyles.buttonPrimary}
            disabled={busy || draft.trim().length === 0}
            onClick={() => void sendMessage(draft)}
          >
            Kirim
          </button>
        </div>
      </div>
    </aside>
  );
}
