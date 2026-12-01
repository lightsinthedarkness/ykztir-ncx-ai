import { useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { copyText } from "../../lib/clipboard";
import { SafeMarkdown } from "../../components/SafeMarkdown";
import mdStyles from "../../components/markdown.module.css";
import type { HandoverResponse } from "../../lib/api/types";
import { CitationCardList } from "./CitationCardList";
import { toFailure } from "./useTriageSession";
import type { StreamFailure } from "./types";
import styles from "./citation.module.css";

type HandoverState =
  | { status: "loading" }
  | { status: "ready"; data: HandoverResponse }
  | { status: "error"; failure: StreamFailure };

interface HandoverModalProps {
  sessionId: string;
  onClose: () => void;
}

/** Generates the handover note on open; the markdown is rendered through SafeMarkdown. */
export function HandoverModal({ sessionId, onClose }: HandoverModalProps) {
  const [state, setState] = useState<HandoverState>({ status: "loading" });
  const [copied, setCopied] = useState(false);
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    closeRef.current?.focus();
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onClose]);


  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const data = await api.createHandover(sessionId);
        if (!cancelled) {
          setState({ status: "ready", data });
        }
      } catch (caught) {
        if (!cancelled) {
          setState({ status: "error", failure: toFailure(caught) });
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  return (
    <div
      className={mdStyles.backdrop}
      role="presentation"
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Handover Note"
        className={mdStyles.dialog}
      >
        <h3>Handover Note</h3>
        {state.status === "loading" ? <p>Menyiapkan handover...</p> : null}
        {state.status === "error" ? (
          <p role="alert" className={styles.error}>
            {state.failure.code}: {state.failure.message}
            {state.failure.requestId === undefined
              ? ""
              : " (ID permintaan: " + state.failure.requestId + ")"}
          </p>
        ) : null}
        {state.status === "ready" ? (
          <>
            <div className={styles.handoverBody}>
              <SafeMarkdown markdown={state.data.markdown} />
            </div>
            {state.data.citations.length === 0 ? null : (
              <CitationCardList citations={{ status: "matched", hits: state.data.citations }} />
            )}
            <div className={styles.handoverBar}>
              <button
                type="button"
                className={mdStyles.copyButton}
                onClick={() => {
                  void copyText(state.data.markdown).then((ok) => {
                    setCopied(ok);
                  });
                }}
              >
                Salin Markdown
              </button>
              <span role="status" aria-live="polite" className={styles.hint}>
                {copied ? "Tersalin" : ""}
              </span>
            </div>
          </>
        ) : null}
        <div className={styles.handoverBar}>
          <button ref={closeRef} type="button" className={mdStyles.copyButton} onClick={onClose}>
            Tutup
          </button>
        </div>
      </div>
    </div>
  );
}
