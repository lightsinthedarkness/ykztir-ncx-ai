import { useEffect, useRef, useState } from "react";
import type { SessionSummaryDto } from "../../lib/api/types";
import styles from "./triage.module.css";

interface SessionSidebarProps {
  sessions: SessionSummaryDto[];
  nextCursor: string | null;
  includeClosed: boolean;
  selectedSessionId: string | undefined;
  loading: boolean;
  limitNotice: string | null;
  onToggleIncludeClosed: () => void;
  onLoadMore: () => void;
  onSelect: (sessionId: string) => void;
  onNewSession: () => void;
  onCloseSession: (sessionId: string) => void;
  onCloseAllOpen?: () => void;
}

function shortId(value: string): string {
  return value.slice(0, 8);
}

function sessionLabel(session: SessionSummaryDto): string {
  const title = session.title?.trim() ?? "";
  if (title.length > 0) {
    return title;
  }
  const symptom = session.symptom_preview?.trim() ?? "";
  if (symptom.length > 0) {
    return symptom;
  }
  return "Sesi " + shortId(session.session_id);
}

function formatRelativeTime(iso: string): string {
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) {
    return "";
  }
  const diffSecs = Math.max(0, Math.floor((Date.now() - parsed) / 1000));
  if (diffSecs < 60) {
    return "Baru saja";
  }
  const diffMins = Math.floor(diffSecs / 60);
  if (diffMins < 60) {
    return String(diffMins) + " mnt lalu";
  }
  const diffHours = Math.floor(diffMins / 60);
  if (diffHours < 24) {
    return String(diffHours) + " jam lalu";
  }
  const diffDays = Math.floor(diffHours / 24);
  return String(diffDays) + " hari lalu";
}

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

const MOBILE_MEDIA_QUERY = "(max-width: 900px)";

function readIsMobile(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return false;
  }
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

/** Compact, collapsible session history with human titles, relative timestamps, and symptom search. */
export function SessionSidebar({
  sessions,
  nextCursor,
  includeClosed,
  selectedSessionId,
  loading,
  limitNotice,
  onToggleIncludeClosed,
  onLoadMore,
  onSelect,
  onNewSession,
  onCloseSession,
  onCloseAllOpen,
}: SessionSidebarProps) {
  const [confirmCloseAll, setConfirmCloseAll] = useState(false);
  const [collapsed, setCollapsed] = useState(false);
  const [isMobile, setIsMobile] = useState<boolean>(readIsMobile);
  const [query, setQuery] = useState("");
  const sidebarRef = useRef<HTMLElement | null>(null);
  const toggleBtnRef = useRef<HTMLButtonElement | null>(null);
  const newSessionBtnRef = useRef<HTMLButtonElement | null>(null);
  const restoreFocusRef = useRef<"toggle" | "new" | null>(null);
  const effectiveCollapsed = !isMobile && collapsed;

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return;
    }
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const update = () => {
      if (sidebarRef.current?.contains(document.activeElement)) {
        restoreFocusRef.current = mq.matches ? "new" : "toggle";
      }
      setIsMobile(mq.matches);
    };
    update();
    mq.addEventListener("change", update);
    return () => mq.removeEventListener("change", update);
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (
        event.defaultPrevented ||
        event.repeat ||
        event.isComposing ||
        event.shiftKey ||
        event.altKey ||
        isMobile
      ) {
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "b") {
        if (isEditableTarget(event.target) || isEditableTarget(document.activeElement)) {
          return;
        }
        if (document.querySelector('[role="dialog"][aria-modal="true"]') !== null) {
          return;
        }
        event.preventDefault();
        if (sidebarRef.current?.contains(document.activeElement)) {
          restoreFocusRef.current = "toggle";
        }
        setCollapsed((prev) => !prev);
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [isMobile]);

  useEffect(() => {
    const target = restoreFocusRef.current;
    if (target !== null) {
      restoreFocusRef.current = null;
      if (target === "new" && !effectiveCollapsed) {
        newSessionBtnRef.current?.focus();
      } else {
        toggleBtnRef.current?.focus();
      }
    }
  }, [effectiveCollapsed]);

  const openCount = sessions.filter((s) => s.closed_at === null).length;
  const trimmedQuery = query.trim().toLowerCase();
  const visibleSessions =
    trimmedQuery.length === 0
      ? sessions
      : sessions.filter((s) => {
          const hay = [
            s.title ?? "",
            s.symptom_preview ?? "",
            s.session_id,
            s.segment ?? "",
            s.stage,
          ]
            .join(" ")
            .toLowerCase();
          return hay.includes(trimmedQuery);
        });

  if (effectiveCollapsed) {
    return (
      <aside
        ref={sidebarRef}
        className={styles.sidebar + " " + styles.sidebarCollapsed}
        aria-label="Riwayat sesi"
        data-collapsed="true"
      >
        <button
          ref={toggleBtnRef}
          type="button"
          className={styles.collapseButton}
          aria-label="Buka riwayat sesi"
          aria-expanded={!effectiveCollapsed}
          title="Buka riwayat sesi"
          onClick={() => {
            restoreFocusRef.current = "toggle";
            setCollapsed(false);
          }}
        >
          »
        </button>
        <button
          type="button"
          className={styles.collapsedNewBtn}
          aria-label="Sesi Baru"
          title="Sesi Baru"
          onClick={onNewSession}
        >
          +
        </button>
        <span className={styles.sessionCountBadge} aria-label={String(openCount) + " sesi aktif"}>
          {String(openCount)}
        </span>
      </aside>
    );
  }

  return (
    <aside ref={sidebarRef} className={styles.sidebar} aria-label="Riwayat sesi" data-collapsed="false">
      <div className={styles.sidebarPrimaryRow}>
        <button
          ref={newSessionBtnRef}
          type="button"
          className={styles.newSessionButton}
          onClick={onNewSession}
        >
          Sesi Baru
        </button>
        <button
          ref={toggleBtnRef}
          type="button"
          className={styles.collapseButton}
          aria-label="Lipat riwayat sesi"
          aria-expanded={!effectiveCollapsed}
          title="Lipat riwayat sesi"
          onClick={() => {
            restoreFocusRef.current = "toggle";
            setCollapsed(true);
          }}
        >
          «
        </button>
      </div>

      {sessions.length >= 6 ? (
        <input
          type="search"
          className={styles.sessionSearchInput}
          placeholder="Cari judul, gejala, atau segmen…"
          aria-label="Cari sesi"
          spellCheck={false}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      ) : null}

      <div className={styles.sidebarHeader}>
        <div className={styles.sidebarTitleGroup}>
          <h2 className={styles.sidebarTitle}>Riwayat Sesi</h2>
          <span className={styles.sessionCountBadge} aria-label={String(openCount) + " sesi aktif"}>
            {String(openCount)} aktif
          </span>
        </div>
      </div>

      <div className={styles.sidebarToolbar}>
        <div className={styles.segmentedTrack} role="group" aria-label="Filter status sesi">
          <button
            type="button"
            className={
              includeClosed
                ? styles.segmentedButton
                : styles.segmentedButton + " " + styles.segmentedActive
            }
            aria-pressed={!includeClosed}
            onClick={() => {
              if (includeClosed) {
                onToggleIncludeClosed();
              }
            }}
          >
            Aktif
          </button>
          <button
            type="button"
            className={
              includeClosed
                ? styles.segmentedButton + " " + styles.segmentedActive
                : styles.segmentedButton
            }
            aria-pressed={includeClosed}
            onClick={() => {
              if (!includeClosed) {
                onToggleIncludeClosed();
              }
            }}
          >
            Semua
          </button>
        </div>
        {onCloseAllOpen !== undefined && openCount >= 2 ? (
          confirmCloseAll ? (
            <div className={styles.confirmGroup} role="group" aria-label="Konfirmasi tutup semua sesi">
              <button
                type="button"
                className={styles.closeAllButton}
                disabled={loading}
                onClick={() => {
                  setConfirmCloseAll(false);
                  onCloseAllOpen();
                }}
              >
                Yakin ({String(openCount)})
              </button>
              <button
                type="button"
                className={styles.filterButton}
                onClick={() => setConfirmCloseAll(false)}
              >
                Batal
              </button>
            </div>
          ) : (
            <button
              type="button"
              className={styles.closeAllButton}
              disabled={loading}
              onClick={() => setConfirmCloseAll(true)}
            >
              Tutup Semua
            </button>
          )
        ) : null}
      </div>

      {limitNotice === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerWarn}>
          {limitNotice}
        </p>
      )}
      {loading ? <p className={styles.counter}>Memuat sesi...</p> : null}
      {visibleSessions.length === 0 && !loading ? (
        <p className={styles.counter}>
          {trimmedQuery.length > 0
            ? "Tidak ada sesi yang cocok."
            : "Belum ada sesi. Mulai dari Sesi Baru."}
        </p>
      ) : (
        <ul className={styles.sessionList}>
          {visibleSessions.map((session) => {
            const closed = session.closed_at !== null;
            const selected = session.session_id === selectedSessionId;
            const label = sessionLabel(session);
            const relTime = formatRelativeTime(session.updated_at);
            const itemClass = [
              styles.sessionItem,
              selected ? styles.sessionSelected : "",
              closed ? styles.sessionClosed : "",
            ]
              .filter(Boolean)
              .join(" ");
            const metaParts = [
              relTime,
              session.segment,
              String(session.turn_count) + " turn",
              closed ? "Ditutup" : null,
            ].filter((part): part is string => part !== null && part.length > 0);
            return (
              <li key={session.session_id} className={itemClass}>
                <div className={styles.sessionCardBody}>
                  <button
                    type="button"
                    className={styles.sessionLink}
                    title={label}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => onSelect(session.session_id)}
                  >
                    {label}
                  </button>
                  <span className={styles.sessionMeta}>{metaParts.join(" · ")}</span>
                </div>
                <button
                  type="button"
                  className={styles.sessionCloseBtn}
                  aria-label={"Tutup sesi " + shortId(session.session_id)}
                  title={closed ? "Sesi sudah ditutup" : "Tutup sesi"}
                  disabled={closed}
                  onClick={() => onCloseSession(session.session_id)}
                >
                  ×
                </button>
              </li>
            );
          })}
        </ul>
      )}
      {nextCursor === null ? null : (
        <button
          type="button"
          className={styles.ghostButton}
          disabled={loading}
          onClick={onLoadMore}
        >
          Muat lebih banyak
        </button>
      )}
    </aside>
  );
}
