import { useCallback, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { api } from "../../lib/api/client";
import { byteLength, LOG_PASTE_MAX_BYTES } from "../../lib/api/limits";
import { ApiError } from "../../lib/api/types";
import type { SessionSummaryDto, SopSegment, TriageStage } from "../../lib/api/types";
import { ChatComposer } from "./ChatComposer";
import { GuidedEmptyState } from "./GuidedEmptyState";
import { HandoverModal } from "./HandoverModal";
import { MessageList } from "./MessageList";
import { PasteLogPanel, PasteLogTrigger } from "./PasteLogDrawer";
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

const BULK_CLOSE_CONCURRENCY = 3;
const BULK_CLOSE_MAX_RETRIES = 2;
const BULK_CLOSE_MAX_PAGES = 20;

function rateLimitDelayMs(caught: unknown): number | null {
  if (!(caught instanceof ApiError)) {
    return null;
  }
  if (caught.status !== 429 && caught.code !== "RATE_LIMITED") {
    return null;
  }
  const raw = caught.details?.retry_after_secs;
  if (typeof raw === "number" && Number.isFinite(raw) && raw > 0) {
    return Math.min(Math.max(raw, 0.05), 65) * 1000;
  }
  return 1500;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, ms);
  });
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    return true;
  }
  return target.isContentEditable;
}

interface ContextStageClasses {
  contextBarInterview: string;
  contextBarAnalyze: string;
  contextBarConfirm: string;
  contextBarVerdict: string;
}

const stageClasses = styles as unknown as ContextStageClasses;

const CONTEXT_STAGE_CLASS: Record<TriageStage, string> = {
  INTERVIEW: stageClasses.contextBarInterview,
  ANALYZE: stageClasses.contextBarAnalyze,
  CONFIRM: stageClasses.contextBarConfirm,
  VERDICT: stageClasses.contextBarVerdict,
};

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
  const [closingAll, setClosingAll] = useState(false);
  const [limitNotice, setLimitNotice] = useState<string | null>(null);
  const [sidebarFailure, setSidebarFailure] = useState<StreamFailure | null>(null);
  const [creating, setCreating] = useState(false);
  const [pasteOpen, setPasteOpen] = useState(false);
  const [handoverSessionId, setHandoverSessionId] = useState<string | null>(null);
  const [logPaste, setLogPaste] = useState("");
  const consumedRef = useRef<string | null>(null);
  const sessionsGeneration = useRef(0);
  const mountedRef = useRef(true);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const pasteToggleRef = useRef<HTMLButtonElement | null>(null);
  const welcomePromptRef = useRef<HTMLTextAreaElement | null>(null);
  const logOverLimit = byteLength(logPaste) > LOG_PASTE_MAX_BYTES;
  const handoverDisabled = triage.stage !== "VERDICT" || triage.streaming;
  const handoverHighlight = triage.stage === "VERDICT" && !triage.streaming;
  const showConfirmQuickActions =
    triage.stage === "CONFIRM" && !triage.streaming && triage.closedAt === null;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.ctrlKey || event.metaKey || event.altKey) {
        return;
      }
      if (isEditableTarget(event.target) || isEditableTarget(document.activeElement)) {
        return;
      }
      if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
        return;
      }
      const target =
        sessionId === undefined ? welcomePromptRef.current : composerRef.current;
      if (target !== null && !target.disabled) {
        event.preventDefault();
        target.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [sessionId]);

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
    if (closingAll) {
      return;
    }
    const seen = new Set<string>();
    const openIds: string[] = [];
    for (const item of sessions) {
      if (item.closed_at === null && !seen.has(item.session_id)) {
        seen.add(item.session_id);
        openIds.push(item.session_id);
      }
    }
    if (openIds.length === 0) {
      return;
    }

    setClosingAll(true);
    setSidebarFailure(null);
    let firstFailure: StreamFailure | null = null;

    try {
      // Collect any open sessions beyond page 1 so "Tutup Semua" truly closes all active sessions.
      let cursor = nextCursor;
      let pages = 0;
      while (cursor !== null && pages < BULK_CLOSE_MAX_PAGES && mountedRef.current) {
        pages += 1;
        try {
          const page = await api.listSessions({ limit: 50, cursor, includeClosed: false });
          for (const item of page.items) {
            if (item.closed_at === null && !seen.has(item.session_id)) {
              seen.add(item.session_id);
              openIds.push(item.session_id);
            }
          }
          cursor = page.next_cursor;
        } catch (caught) {
          firstFailure ??= toFailure(caught);
          break;
        }
      }

      const closeOneWithRetry = async (id: string) => {
        for (let attempt = 0; attempt <= BULK_CLOSE_MAX_RETRIES; attempt += 1) {
          if (!mountedRef.current) {
            return;
          }
          try {
            await api.closeSession(id);
            return;
          } catch (caught) {
            const delayMs = rateLimitDelayMs(caught);
            if (delayMs !== null && attempt < BULK_CLOSE_MAX_RETRIES) {
              await sleep(delayMs);
              continue;
            }
            firstFailure ??= toFailure(caught);
            return;
          }
        }
      };

      let nextIndex = 0;
      const workerCount = Math.min(BULK_CLOSE_CONCURRENCY, openIds.length);
      const workers = Array.from({ length: workerCount }, async () => {
        while (mountedRef.current) {
          const index = nextIndex;
          nextIndex += 1;
          const id = openIds[index];
          if (id === undefined) {
            return;
          }
          await closeOneWithRetry(id);
        }
      });
      await Promise.all(workers);

      if (!mountedRef.current) {
        return;
      }
      if (firstFailure !== null) {
        setSidebarFailure(firstFailure);
      }
      setLimitNotice(null);
      await loadSessions(null, includeClosed);
      if (sessionId !== undefined && openIds.includes(sessionId)) {
        triage.reload();
      }
    } finally {
      if (mountedRef.current) {
        setClosingAll(false);
      }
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
        loading={sessionsLoading || closingAll}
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
            textareaRef={welcomePromptRef}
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
            <header
              className={styles.contextBar + " " + CONTEXT_STAGE_CLASS[triage.stage]}
              data-stage={triage.stage}
              aria-label="Ringkasan tahap dan slot"
            >
              <div className={styles.contextBarTop}>
                <StageProgressBar
                  stage={triage.stage}
                  fastPath={triage.fastPath}
                  verdictKind={triage.verdictKind}
                />
                <button
                  type="button"
                  className={
                    handoverHighlight
                      ? styles.primaryButton + " " + styles.handoverHighlight
                      : styles.ghostButton
                  }
                  disabled={handoverDisabled}
                  title={
                    handoverDisabled
                      ? "Tersedia setelah tahap Solusi Final selesai"
                      : "Buat Handover Note dari solusi final"
                  }
                  aria-describedby={handoverDisabled ? "handover-disabled-hint" : undefined}
                  data-highlight={handoverHighlight ? "true" : undefined}
                  onClick={() => setHandoverSessionId(sessionId)}
                >
                  Buat Handover Note
                </button>
                {handoverDisabled ? (
                  <span id="handover-disabled-hint" className="sr-only">
                    Tersedia setelah tahap Solusi Final selesai
                  </span>
                ) : null}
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
                turnStatus={triage.turnStatus}
                unverifiedTurns={triage.unverifiedTurns}
                groundingStatus={triage.groundingStatus}
                suggestions={triage.suggestions}
                closed={triage.closedAt !== null}
                blocked={logOverLimit}
                verdictKind={triage.verdictKind}
                feedbackByTurn={triage.feedbackByTurn}
                onSubmitFeedback={triage.submitFeedback}
                onSelectSuggestion={send}
                onReload={triage.reload}
              />
            </div>
            <div className={styles.composerDock}>
              {showConfirmQuickActions ? (
                <div
                  className={styles.confirmQuickBar}
                  role="group"
                  aria-label="Aksi cepat konfirmasi SOP"
                >
                  <button
                    type="button"
                    className={styles.primaryButton}
                    disabled={logOverLimit}
                    onClick={() => send("Ya, sesuai — Buat Solusi Final")}
                  >
                    Ya, sesuai — Buat Solusi Final
                  </button>
                  <button
                    type="button"
                    className={styles.ghostButton}
                    onClick={() => composerRef.current?.focus()}
                  >
                    Koreksi Gejala / Tambah Detail
                  </button>
                </div>
              ) : null}
              <PasteLogPanel
                open={pasteOpen}
                value={logPaste}
                disabled={triage.closedAt !== null || triage.streaming}
                toggleRef={pasteToggleRef}
                onClose={() => setPasteOpen(false)}
                onChange={setLogPaste}
                onClear={() => setLogPaste("")}
              />
              <ChatComposer
                disabled={triage.closedAt !== null}
                streaming={triage.streaming}
                blocked={logOverLimit}
                textareaRef={composerRef}
                leadingToolbar={
                  <PasteLogTrigger
                    open={pasteOpen}
                    value={logPaste}
                    triggerRef={pasteToggleRef}
                    onToggle={() => setPasteOpen((previous) => !previous)}
                  />
                }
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
