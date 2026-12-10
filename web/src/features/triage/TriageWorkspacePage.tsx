import { useCallback, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { api } from "../../lib/api/client";
import { byteLength, LOG_PASTE_MAX_BYTES } from "../../lib/api/limits";
import type { SessionSummaryDto, SopSegment } from "../../lib/api/types";
import { ChatComposer } from "./ChatComposer";
import { GuidedEmptyState } from "./GuidedEmptyState";
import { HandoverModal } from "./HandoverModal";
import { MessageList } from "./MessageList";
import { PasteLogDrawer } from "./PasteLogDrawer";
import { SessionSidebar } from "./SessionSidebar";
import { SlotTracker } from "./SlotTracker";
import { StageProgressBar } from "./StageProgressBar";
import { useTriageSession, toFailure } from "./useTriageSession";
import type { StreamFailure } from "./types";
import styles from "./triage.module.css";

function mergeSessions(
  existing: SessionSummaryDto[],
  incoming: SessionSummaryDto[],
  append: boolean,
): SessionSummaryDto[] {
  const merged = append ? [...existing] : [];
  const seen = new Set(merged.map((item) => item.session_id));
  for (const item of incoming) {
    if (!seen.has(item.session_id)) {
      seen.add(item.session_id);
      merged.push(item);
    }
  }
  return merged;
}

const SESSION_LIMIT_NOTICE =
  "Batas sesi aktif tercapai. Tutup salah satu sesi atau klik Tutup Semua di sidebar lalu coba lagi.";

function firstMessageFromState(state: unknown): string | undefined {
  if (state === null || typeof state !== "object") {
    return undefined;
  }
  const value = (state as { firstMessage?: unknown }).firstMessage;
  return typeof value === "string" && value.length > 0 ? value : undefined;
}

/** Core triage workspace: history sidebar, guided start, live turn and paste log. */
export function TriageWorkspacePage() {
  const { sessionId } = useParams();
  const navigate = useNavigate();
  const location = useLocation();
  const triage = useTriageSession(sessionId);
  const [sessions, setSessions] = useState<SessionSummaryDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [includeClosed, setIncludeClosed] = useState(false);
  const [sessionsLoading, setSessionsLoading] = useState(false);
  const [limitNotice, setLimitNotice] = useState<string | null>(null);
  const [sidebarFailure, setSidebarFailure] = useState<StreamFailure | null>(null);
  const [creating, setCreating] = useState(false);
  const [pasteOpen, setPasteOpen] = useState(false);
  const [handoverSessionId, setHandoverSessionId] = useState<string | null>(null);
  const [logPaste, setLogPaste] = useState("");
  const consumedRef = useRef<string | null>(null);
  const sessionsGeneration = useRef(0);
  const logOverLimit = byteLength(logPaste) > LOG_PASTE_MAX_BYTES;

  const loadSessions = useCallback(
    async (cursor: string | null, includeClosedValue: boolean) => {
      const generation = ++sessionsGeneration.current;
      setSessionsLoading(true);
      try {
        const params: { limit: number; cursor?: string; includeClosed: boolean } = {
          limit: 25,
          includeClosed: includeClosedValue,
        };
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page = await api.listSessions(params);
        if (sessionsGeneration.current !== generation) {
          return;
        }
        setSessions((previous) => mergeSessions(previous, page.items, cursor !== null));
        setNextCursor(page.next_cursor);
      } catch (caught) {
        if (sessionsGeneration.current === generation) {
          setSidebarFailure(toFailure(caught));
        }
      } finally {
        if (sessionsGeneration.current === generation) {
          setSessionsLoading(false);
        }
      }
    },
    [],
  );

  useEffect(() => {
    void loadSessions(null, includeClosed);
  }, [includeClosed, loadSessions]);

  const createSession = async (segment?: SopSegment, firstMessage?: string) => {
    if (creating) {
      return;
    }
    setCreating(true);
    setLimitNotice(null);
    setSidebarFailure(null);
    try {
      const created = await api.createSession(segment);
      await loadSessions(null, includeClosed);
      navigate("/triage/" + created.session_id, {
        state: firstMessage === undefined ? null : { firstMessage },
      });
    } catch (caught) {
      const failure = toFailure(caught);
      if (failure.code === "SESSION_LIMIT") {
        setLimitNotice(SESSION_LIMIT_NOTICE);
      } else {
        setSidebarFailure(failure);
      }
    } finally {
      setCreating(false);
    }
  };

  const pendingFirstMessage = firstMessageFromState(location.state);
  const { loadedSessionId, failure: sessionFailure, sendTurn } = triage;
  useEffect(() => {
    if (pendingFirstMessage === undefined || sessionId === undefined) {
      return;
    }
    if (loadedSessionId !== sessionId || sessionFailure !== null) {
      return;
    }
    const key = sessionId + ":" + pendingFirstMessage;
    if (consumedRef.current === key) {
      return;
    }
    consumedRef.current = key;
    navigate(location.pathname, { replace: true, state: null });
    void sendTurn(pendingFirstMessage);
  }, [
    pendingFirstMessage,
    sessionId,
    loadedSessionId,
    sessionFailure,
    sendTurn,
    navigate,
    location.pathname,
  ]);

  const closeSession = async (id: string) => {
    setSidebarFailure(null);
    try {
      await api.closeSession(id);
    } catch (caught) {
      setSidebarFailure(toFailure(caught));
      return;
    }
    setLimitNotice(null);
    await loadSessions(null, includeClosed);
    if (id === sessionId) {
      triage.reload();
    }
  };

  const closeAllOpenSessions = async () => {
    const openIds = sessions.filter((s) => s.closed_at === null).map((s) => s.session_id);
    if (openIds.length === 0) {
      return;
    }
    setSidebarFailure(null);
    try {
      for (const id of openIds) {
        await api.closeSession(id);
      }
    } catch (caught) {
      setSidebarFailure(toFailure(caught));
    }
    setLimitNotice(null);
    await loadSessions(null, includeClosed);
    if (sessionId !== undefined && openIds.includes(sessionId)) {
      triage.reload();
    }
  };

  const send = (content: string) => {
    if (logOverLimit) {
      return;
    }
    const paste = logPaste.trim().length === 0 ? undefined : logPaste;
    void triage.sendTurn(content, paste);
    setLogPaste("");
    setPasteOpen(false);
  };

  return (
    <div className={styles.layout}>
      <SessionSidebar
        sessions={sessions}
        nextCursor={nextCursor}
        includeClosed={includeClosed}
        selectedSessionId={sessionId}
        loading={sessionsLoading}
        limitNotice={limitNotice}
        onToggleIncludeClosed={() => setIncludeClosed((previous) => !previous)}
        onLoadMore={() => void loadSessions(nextCursor, includeClosed)}
        onSelect={(id) => navigate("/triage/" + id)}
        onNewSession={() => navigate("/triage")}
        onCloseSession={(id) => void closeSession(id)}
        onCloseAllOpen={() => void closeAllOpenSessions()}
      />
      <section className={styles.workspace} aria-label="Workspace triage">
        {sidebarFailure === null ? null : (
          <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
            {sidebarFailure.code}: {sidebarFailure.message}
            {sidebarFailure.requestId === undefined
              ? ""
              : " (ID permintaan: " + sidebarFailure.requestId + ")"}
          </p>
        )}
        {sessionId === undefined ? (
          <GuidedEmptyState
            busy={creating}
            limitNotice={limitNotice}
            onCreate={(segment, firstMessage) => void createSession(segment, firstMessage)}
          />
        ) : triage.loading ? (
          <p className={styles.counter}>Memuat sesi...</p>
        ) : triage.failure !== null && triage.messages.length === 0 ? (
          <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
            {triage.failure.code}: {triage.failure.message}
            {triage.failure.requestId === undefined
              ? ""
              : " (ID permintaan: " + triage.failure.requestId + ")"}
          </p>
        ) : (
          <div className={styles.chatShell}>
            <header className={styles.contextBar} aria-label="Ringkasan tahap dan slot">
              <div className={styles.contextBarTop}>
                <StageProgressBar
                  stage={triage.stage}
                  fastPath={triage.fastPath}
                  verdictKind={triage.verdictKind}
                />
                <button
                  type="button"
                  className={styles.ghostButton}
                  disabled={triage.stage !== "VERDICT" || triage.streaming}
                  onClick={() => setHandoverSessionId(sessionId)}
                >
                  Buat Handover Note
                </button>
              </div>
              <SlotTracker slots={triage.slots} missing={triage.missing} />
            </header>
            {handoverSessionId === sessionId ? (
              <HandoverModal
                sessionId={sessionId}
                onClose={() => setHandoverSessionId(null)}
              />
            ) : null}
            <div className={styles.conversationScroll}>
              <MessageList
                messages={triage.messages}
                notices={triage.notices}
                failure={triage.failure}
                partial={triage.partial}
                streaming={triage.streaming}
                hasStreamedTokens={
                  triage.streaming &&
                  triage.messages.some(
                    (message) =>
                      message.role === "assistant" &&
                      message.persisted === false &&
                      message.content.length > 0,
                  )
                }
                citations={triage.citations}
                verdictKind={triage.verdictKind}
                feedbackByTurn={triage.feedbackByTurn}
                onSubmitFeedback={triage.submitFeedback}
                onReload={triage.reload}
              />
            </div>
            <div className={styles.composerDock}>
              <PasteLogDrawer
                open={pasteOpen}
                value={logPaste}
                disabled={triage.closedAt !== null || triage.streaming}
                onToggle={() => setPasteOpen((previous) => !previous)}
                onChange={setLogPaste}
                onClear={() => setLogPaste("")}
              />
              <ChatComposer
                disabled={triage.closedAt !== null}
                streaming={triage.streaming}
                blocked={logOverLimit}
                onSend={send}
                onStop={triage.stop}
              />
            </div>
          </div>
        )}
      </section>
    </div>
  );
}
