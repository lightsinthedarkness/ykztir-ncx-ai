import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { GAP_STATUSES, SOP_SEGMENTS } from "../../lib/api/wire";
import { ApiError } from "../../lib/api/types";
import type { GapListResponse, GapStatus, GapSummaryDto, SopSegment } from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import { AdminPageHeader } from "./AdminPageHeader";
import styles from "./admin.module.css";

const STATUS_LABEL: Record<GapStatus, string> = {
  open: "Terbuka",
  triaged: "Ditriage",
  resolved: "Selesai",
  dismissed: "Diabaikan",
};

function mergeGaps(existing: GapSummaryDto[], incoming: GapSummaryDto[]): GapSummaryDto[] {
  const seen = new Set(existing.map((item) => item.gap_id));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.gap_id)) {
      seen.add(item.gap_id);
      merged.push(item);
    }
  }
  return merged;
}

function failureText(failure: StreamFailure): string {
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return failure.code + ": " + failure.message + suffix;
}

export function GapsPage() {
  const [status, setStatus] = useState<GapStatus | "">("");
  const [segment, setSegment] = useState<SopSegment | "">("");
  const [items, setItems] = useState<GapSummaryDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [savingId, setSavingId] = useState<string | null>(null);
  const [draftStatus, setDraftStatus] = useState<Record<string, GapStatus>>({});
  const generation = useRef(0);
  const savingRef = useRef<string | null>(null);

  const load = useCallback(
    async (cursor: string | null) => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      setFailure(null);
      try {
        const params: {
          status?: GapStatus;
          segment?: SopSegment;
          limit: number;
          cursor?: string;
        } = { limit: 25 };
        if (status !== "") {
          params.status = status;
        }
        if (segment !== "") {
          params.segment = segment;
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: GapListResponse = await api.listGaps(params);
        if (generation.current !== requestGeneration) {
          return;
        }
        setItems((previous) => (cursor === null ? page.items : mergeGaps(previous, page.items)));
        if (cursor === null) {
          setDraftStatus({});
        }
        setNextCursor(page.next_cursor);
      } catch (caught) {
        if (generation.current === requestGeneration) {
          setFailure(toFailure(caught));
        }
      } finally {
        if (generation.current === requestGeneration) {
          setLoading(false);
        }
      }
    },
    [segment, status],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  const saveStatus = async (gap: GapSummaryDto) => {
    if (savingRef.current !== null) {
      return;
    }
    const nextStatus = draftStatus[gap.gap_id] ?? gap.status;
    savingRef.current = gap.gap_id;
    setSavingId(gap.gap_id);
    setFailure(null);
    setNotice(null);
    try {
      const updated = await api.updateGap(gap.gap_id, nextStatus);
      setItems((previous) =>
        previous.map((item) =>
          item.gap_id === updated.gap_id
            ? { ...item, status: updated.status, updated_at: updated.updated_at }
            : item,
        ),
      );
      setDraftStatus((previous) => {
        const next = { ...previous };
        delete next[updated.gap_id];
        return next;
      });
      setNotice("Status " + updated.gap_id + " disimpan sebagai " + updated.status + ".");
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === "GAP_NOT_FOUND") {
        setItems((previous) => previous.filter((item) => item.gap_id !== gap.gap_id));
        setDraftStatus((previous) => {
          const next = { ...previous };
          delete next[gap.gap_id];
          return next;
        });
      }
      setFailure(toFailure(caught));
    } finally {
      savingRef.current = null;
      setSavingId(null);
    }
  };

  return (
    <div className={styles.page}>
      <AdminPageHeader
        group="Basis SOP"
        groupTo="/admin/documents"
        title="Gap SOP"
        description="Pantau pertanyaan user yang belum memiliki rujukan SOP resmi dan perbarui status tindak lanjutnya."
      />
      {failure === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerError}>
          {failureText(failure)}
        </p>
      )}
      {notice === null ? null : (
        <p role="status" className={styles.banner + " " + styles.bannerOk}>
          {notice}
        </p>
      )}
      <div className={styles.filters}>
        <div className={styles.field}>
          <label htmlFor="gap-status-filter">Status</label>
          <select
            id="gap-status-filter"
            className={styles.select}
            value={status}
            onChange={(event) => setStatus(event.target.value as GapStatus | "")}
          >
            <option value="">Semua</option>
            {GAP_STATUSES.map((item) => (
              <option key={item} value={item}>
                {STATUS_LABEL[item] + " (" + item + ")"}
              </option>
            ))}
          </select>
        </div>
        <div className={styles.field}>
          <label htmlFor="gap-segment-filter">Segmen</label>
          <select
            id="gap-segment-filter"
            className={styles.select}
            value={segment}
            onChange={(event) => setSegment(event.target.value as SopSegment | "")}
          >
            <option value="">Semua</option>
            {SOP_SEGMENTS.map((item) => (
              <option key={item} value={item}>
                {item}
              </option>
            ))}
          </select>
        </div>
      </div>
      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th scope="col">Gap ID</th>
              <th scope="col">Segmen</th>
              <th scope="col">Pertanyaan</th>
              <th scope="col">Kemunculan</th>
              <th scope="col">Status</th>
              <th scope="col">Diperbarui</th>
              <th scope="col">Ubah status</th>
            </tr>
          </thead>
          <tbody>
            {items.map((gap) => {
              const selected = draftStatus[gap.gap_id] ?? gap.status;
              return (
                <tr key={gap.gap_id}>
                  <td className={styles.mono} title={gap.gap_id}>
                    {gap.gap_id}
                  </td>
                  <td>
                    <span className={styles.badge}>{gap.segment}</span>
                  </td>
                  <td>{gap.query_text}</td>
                  <td>{String(gap.occurrence_count)}</td>
                  <td>
                    <span className={styles.badge}>{STATUS_LABEL[gap.status]}</span>
                  </td>
                  <td className={styles.muted}>
                    {Number.isFinite(Date.parse(gap.updated_at))
                      ? new Intl.DateTimeFormat("id-ID", {
                          dateStyle: "medium",
                          timeStyle: "short",
                        }).format(new Date(gap.updated_at))
                      : gap.updated_at}
                  </td>
                  <td>
                    <div className={styles.actions}>
                      <select
                        aria-label={"Ubah status gap " + gap.gap_id}
                        className={styles.select}
                        value={selected}
                        onChange={(event) =>
                          setDraftStatus((previous) => ({
                            ...previous,
                            [gap.gap_id]: event.target.value as GapStatus,
                          }))
                        }
                      >
                        {GAP_STATUSES.map((item) => (
                          <option key={item} value={item}>
                            {STATUS_LABEL[item]}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        className={styles.buttonPrimary}
                        aria-label={"Simpan status " + gap.gap_id}
                        disabled={savingId !== null || selected === gap.status}
                        onClick={() => void saveStatus(gap)}
                      >
                        {savingId === gap.gap_id ? "Menyimpan..." : "Simpan"}
                      </button>
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {!loading && items.length === 0 ? (
        <p className={styles.muted}>Tidak ada gap pada filter ini.</p>
      ) : null}
      {nextCursor === null ? null : (
        <button
          type="button"
          className={styles.button}
          disabled={loading}
          onClick={() => void load(nextCursor)}
        >
          Muat lebih banyak
        </button>
      )}
    </div>
  );
}
