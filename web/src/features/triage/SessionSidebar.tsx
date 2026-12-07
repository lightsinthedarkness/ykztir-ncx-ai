import { useState } from "react";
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

/** Compact, collapsible session history with segmented filter, conditional search, and calm card states. */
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
  const [query, setQuery] = useState("");

  const openCount = sessions.filter((s) => s.closed_at === null).length;
  const trimmedQuery = query.trim().toLowerCase();
  const visibleSessions =
    trimmedQuery.length === 0
      ? sessions
      : sessions.filter((s) => {
          const hay = [s.session_id, s.segment ?? "", s.stage].join(" ").toLowerCase();
          return hay.includes(trimmedQuery);
        });

  if (collapsed) {
    return (
      <aside className={styles.sidebar + " " + styles.sidebarCollapsed} aria-label="Riwayat sesi">
        <button
          type="button"
          className={styles.collapseButton}
          aria-label="Buka riwayat sesi"
          title="Buka riwayat sesi"
          onClick={() => setCollapsed(false)}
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
    <aside className={styles.sidebar} aria-label="Riwayat sesi">
      <div className={styles.sidebarPrimaryRow}>
        <button type="button" className={styles.newSessionButton} onClick={onNewSession}>
          Sesi Baru
        </button>
        <button
          type="button"
          className={styles.collapseButton}
          aria-label="Lipat riwayat sesi"
          title="Lipat riwayat sesi"
          onClick={() => setCollapsed(true)}
        >
          «
        </button>
      </div>

      {sessions.length >= 6 ? (
        <input
          type="search"
          className={styles.sessionSearchInput}
          placeholder="Cari sesi atau segmen…"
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
            const itemClass = [
              styles.sessionItem,
              selected ? styles.sessionSelected : "",
              closed ? styles.sessionClosed : "",
            ]
              .filter(Boolean)
              .join(" ");
            const metaParts = [
              session.segment,
              session.stage,
              String(session.turn_count) + " turn",
              closed ? "Ditutup" : null,
            ].filter((part): part is string => part !== null && part.length > 0);
            return (
              <li key={session.session_id} className={itemClass}>
                <button
                  type="button"
                  className={styles.sessionCardButton}
                  aria-label={"Sesi " + shortId(session.session_id)}
                  aria-current={selected ? "true" : undefined}
                  onClick={() => onSelect(session.session_id)}
                >
                  <span className={styles.sessionLink}>Sesi {shortId(session.session_id)}</span>
                  <span className={styles.sessionMeta}>{metaParts.join(" · ")}</span>
                </button>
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
