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

/** Session history with cursor pagination, open/closed filter, active counter and quick close. */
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
  const openCount = sessions.filter((s) => s.closed_at === null).length;

  return (
    <aside className={styles.sidebar} aria-label="Riwayat sesi">
      <div className={styles.sidebarHeader}>
        <div className={styles.sidebarTitleGroup}>
          <h2 className={styles.sidebarTitle}>Riwayat Sesi</h2>
          <span className={styles.sessionCountBadge} aria-label={String(openCount) + " sesi aktif"}>
            {String(openCount)} aktif
          </span>
        </div>
        <button type="button" className={styles.primaryButton} onClick={onNewSession}>
          Sesi Baru
        </button>
      </div>
      <div className={styles.sidebarToolbar}>
        <div className={styles.filters}>
          <button
            type="button"
            className={
              includeClosed
                ? styles.filterButton
                : styles.filterButton + " " + styles.filterActive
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
                ? styles.filterButton + " " + styles.filterActive
                : styles.filterButton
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
      {sessions.length === 0 && !loading ? (
        <p className={styles.counter}>Belum ada sesi. Mulai dari Sesi Baru.</p>
      ) : (
        <ul className={styles.sessionList}>
          {sessions.map((session) => {
            const closed = session.closed_at !== null;
            const selected = session.session_id === selectedSessionId;
            const itemClass = [
              styles.sessionItem,
              selected ? styles.sessionSelected : "",
              closed ? styles.sessionClosed : "",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <li key={session.session_id} className={itemClass}>
                <div className={styles.sessionTopRow}>
                  <button
                    type="button"
                    className={styles.sessionLink}
                    aria-current={selected ? "true" : undefined}
                    onClick={() => onSelect(session.session_id)}
                  >
                    Sesi {shortId(session.session_id)}
                  </button>
                  <button
                    type="button"
                    className={styles.sessionCloseBtn}
                    aria-label={"Tutup sesi " + shortId(session.session_id)}
                    disabled={closed}
                    onClick={() => onCloseSession(session.session_id)}
                  >
                    {closed ? "Tertutup" : "Tutup"}
                  </button>
                </div>
                <div className={styles.sessionMeta}>
                  <span className={styles.badge}>{session.stage}</span>
                  {session.segment === null ? null : (
                    <span className={styles.segmentTag}>{session.segment}</span>
                  )}
                  <span>{String(session.turn_count)} turn</span>
                  {closed ? (
                    <span className={styles.badge + " " + styles.badgeClosed}>tertutup</span>
                  ) : null}
                </div>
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
