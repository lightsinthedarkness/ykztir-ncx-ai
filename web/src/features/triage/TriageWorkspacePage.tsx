import { useCallback, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { api } from "../../lib/api/client";
import type { SessionSummaryDto, SopSegment } from "../../lib/api/types";
import { ChatComposer } from "./ChatComposer";
import { GuidedEmptyState } from "./GuidedEmptyState";
import { MessageList } from "./MessageList";
import { PasteLogDrawer } from "./PasteLogDrawer";
import { SessionSidebar } from "./SessionSidebar";
import { SlotTracker } from "./SlotTracker";
import { StageProgressBar } from "./StageProgressBar";
import { useTriageSession, toFailure } from "./useTriageSession";
import type { StreamFailure } from "./types";
import styles from "./triage.module.css";

const SESSION_LIMIT_NOTICE =
  "Batas 3 sesi aktif tercapai. Tutup salah satu sesi di sidebar lalu coba lagi.";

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
  const [logPaste, setLogPaste] = useState("");
  const consumedRef = useRef<string | null>(null);

  const loadSessions = useCallback(
    async (cursor: string | null, includeClosedValue: boolean) => {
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
        setSessions((previous) => (cursor === null ? page.items : [...previous, ...page.items]));
        setNextCursor(page.next_cursor);
      } catch (caught) {
        setSidebarFailure(toFailure(caught));
      } finally {
        setSessionsLoading(false);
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
  useEffect(() => {
    if (pendingFirstMessage === undefined || sessionId === undefined || !triage.loaded) {
      return;
    }
    const key = sessionId + ":" + pendingFirstMessage;
    if (consumedRef.current === key) {
      return;
    }
    consumedRef.current = key;
    navigate(location.pathname, { replace: true, state: null });
    void triage.sendTurn(pendingFirstMessage);
  }, [pendingFirstMessage, sessionId, triage, navigate, location.pathname]);

  const closeSession = async (id: string) => {
    setSidebarFailure(null);
    try {
      await api.closeSession(id);
    } catch (caught) {
      setSidebarFailure(toFailure(caught));
      return;
    }
    await loadSessions(null, includeClosed);
    if (id === sessionId) {
      triage.reload();
    }
  };

  const send = (content: string) => {
    const paste = logPaste.length > 0 ? logPaste : undefined;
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
      />
      <section className={styles.workspace} aria-label="Workspace triage">
        {sidebarFailure === null ? null : (
          <p role="alert" className={styles.banner + " " + styles.bannerDanger}>
            {sidebarFailure.code}: {sidebarFailure.message}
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
          </p>
        ) : (
          <>
            <StageProgressBar
              stage={triage.stage}
              fastPath={triage.fastPath}
              verdictKind={triage.verdictKind}
            />
            <SlotTracker slots={triage.slots} missing={triage.missing} />
            <MessageList
              messages={triage.messages}
              notices={triage.notices}
              failure={triage.failure}
              partial={triage.partial}
              streaming={triage.streaming}
              citations={triage.citations}
            />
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
              onSend={send}
              onStop={triage.stop}
            />
          </>
        )}
      </section>
    </div>
  );
}
