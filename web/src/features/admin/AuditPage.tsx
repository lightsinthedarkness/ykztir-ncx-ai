import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import type { AuditListResponse, AuditRecordDto, AuditVerifyResponse } from "../../lib/api/types";
import { ApiError } from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import { AdminPageHeader } from "./AdminPageHeader";
import styles from "./admin.module.css";

import { parseRange } from "./audit-range";

function mergeAudit(existing: AuditRecordDto[], incoming: AuditRecordDto[]): AuditRecordDto[] {
  const seen = new Set(existing.map((item) => item.seq));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.seq)) {
      seen.add(item.seq);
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

type VerifyState =
  | { kind: "ok"; data: AuditVerifyResponse }
  | { kind: "broken"; failure: StreamFailure }
  | null;

export function AuditPage() {
  const [fromText, setFromText] = useState("");
  const [toText, setToText] = useState("");
  const [range, setRange] = useState<{ fromSeq: number | null; toSeq: number | null }>({
    fromSeq: null,
    toSeq: null,
  });
  const [rangeError, setRangeError] = useState<string | null>(null);
  const [items, setItems] = useState<AuditRecordDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [verify, setVerify] = useState<VerifyState>(null);
  const [verifying, setVerifying] = useState(false);
  const generation = useRef(0);
  const verifyingRef = useRef(false);
  const verifyGeneration = useRef(0);

  const load = useCallback(
    async (cursor: string | null) => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      setFailure(null);
      try {
        const params: { fromSeq?: number; toSeq?: number; limit: number; cursor?: string } = {
          limit: 50,
        };
        if (range.fromSeq !== null) {
          params.fromSeq = range.fromSeq;
        }
        if (range.toSeq !== null) {
          params.toSeq = range.toSeq;
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: AuditListResponse = await api.listAudit(params);
        if (generation.current !== requestGeneration) {
          return;
        }
        setItems((previous) => (cursor === null ? page.items : mergeAudit(previous, page.items)));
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
    [range.fromSeq, range.toSeq],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  const applyRange = () => {
    const next = parseRange(fromText, toText);
    setVerify(null);
    if (next.error !== null) {
      setRangeError(next.error);
      return;
    }
    setRangeError(null);
    const unchanged =
      next.fromSeq === range.fromSeq && next.toSeq === range.toSeq;
    if (unchanged) {
      void load(null);
      return;
    }
    verifyGeneration.current += 1;
    setRange({ fromSeq: next.fromSeq, toSeq: next.toSeq });
  };

  const runVerify = async () => {
    const next = parseRange(fromText, toText);
    setVerify(null);
    if (next.error !== null) {
      setRangeError(next.error);
      return;
    }
    setRangeError(null);
    if (verifyingRef.current) {
      return;
    }
    const verifyGenerationValue = ++verifyGeneration.current;
    verifyingRef.current = true;
    setVerifying(true);
    setFailure(null);
    try {
      const data = await api.verifyAudit(
        next.fromSeq !== null && next.toSeq !== null
          ? { fromSeq: next.fromSeq, toSeq: next.toSeq }
          : next.fromSeq !== null
            ? { fromSeq: next.fromSeq }
            : next.toSeq !== null
              ? { toSeq: next.toSeq }
              : {},
      );
      if (verifyGeneration.current === verifyGenerationValue) {
        setVerify({ kind: "ok", data });
      }
    } catch (caught) {
      if (verifyGeneration.current !== verifyGenerationValue) {
        return;
      }
      if (caught instanceof ApiError && caught.code === "AUDIT_CHAIN_BROKEN") {
        setVerify({ kind: "broken", failure: toFailure(caught) });
      } else {
        setFailure(toFailure(caught));
      }
    } finally {
      verifyingRef.current = false;
      setVerifying(false);
    }
  };

  return (
    <div className={styles.page}>
      <AdminPageHeader
        title="Audit Log"
        description="Telusuri jejak audit berantai SHA-256 dan verifikasi integritas catatan aktivitas sistem."
      />
      {failure === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerError}>
          {failureText(failure)}
        </p>
      )}
      <div className={styles.filters}>
        <div className={styles.field}>
          <label htmlFor="audit-from">from_seq</label>
          <input
            id="audit-from"
            className={styles.input}
            inputMode="numeric"
            value={fromText}
            aria-invalid={rangeError !== null}
            aria-describedby={rangeError === null ? undefined : "audit-range-error"}
            onChange={(event) => {
              verifyGeneration.current += 1;
              setFromText(event.target.value);
              setVerify(null);
            }}
          />
        </div>
        <div className={styles.field}>
          <label htmlFor="audit-to">to_seq</label>
          <input
            id="audit-to"
            className={styles.input}
            inputMode="numeric"
            value={toText}
            aria-invalid={rangeError !== null}
            aria-describedby={rangeError === null ? undefined : "audit-range-error"}
            onChange={(event) => {
              verifyGeneration.current += 1;
              setToText(event.target.value);
              setVerify(null);
            }}
          />
        </div>
        <button type="button" className={styles.button} onClick={applyRange}>
          Terapkan rentang
        </button>
        <button
          type="button"
          className={styles.buttonPrimary}
          disabled={verifying}
          onClick={() => void runVerify()}
        >
          {verifying ? "Memverifikasi..." : "Verifikasi Integritas Rantai"}
        </button>
      </div>
      {rangeError === null ? null : (
        <p id="audit-range-error" role="alert" className={styles.banner + " " + styles.bannerError}>
          {rangeError}
        </p>
      )}
      {verify === null ? null : verify.kind === "ok" ? (
        <p role="status" className={styles.banner + " " + styles.bannerOk}>
          {"Rantai utuh. " + String(verify.data.checked) + " record terverifikasi. head_hash: "}
          <span className={styles.mono}>{verify.data.head_hash ?? "belum ada"}</span>
        </p>
      ) : (
        <p role="alert" className={styles.banner + " " + styles.bannerError}>
          {"Rantai audit rusak pada seq " +
            String(verify.failure.firstBrokenSeq ?? "?") +
            ". Diperiksa " +
            String(verify.failure.checked ?? "?") +
            " record." +
            (verify.failure.requestId === undefined
              ? ""
              : " (ID permintaan: " + verify.failure.requestId + ")")}
        </p>
      )}
      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th scope="col">Seq</th>
              <th scope="col">Event</th>
              <th scope="col">Aktor</th>
              <th scope="col">Sesi</th>
              <th scope="col">Request</th>
              <th scope="col">Waktu</th>
              <th scope="col">Hash</th>
            </tr>
          </thead>
          <tbody>
            {items.map((record) => (
              <tr key={record.seq}>
                <td className={styles.mono}>{record.seq}</td>
                <td>
                  <span className={styles.badge}>{record.event_type}</span>
                </td>
                <td className={styles.mono + " " + styles.nowrap} title={record.actor_user_id ?? undefined}>
                  {record.actor_user_id ?? "—"}
                </td>
                <td className={styles.mono + " " + styles.nowrap} title={record.session_id ?? undefined}>
                  {record.session_id === null
                    ? "—"
                    : record.session_id.length > 8
                      ? record.session_id.slice(0, 8) + "…"
                      : record.session_id}
                </td>
                <td className={styles.mono + " " + styles.nowrap} title={record.request_id}>
                  {record.request_id}
                </td>
                <td className={styles.muted + " " + styles.nowrap} title={record.recorded_at}>
                  {Number.isFinite(Date.parse(record.recorded_at))
                    ? new Intl.DateTimeFormat("id-ID", {
                        dateStyle: "medium",
                        timeStyle: "short",
                      }).format(new Date(record.recorded_at))
                    : record.recorded_at}
                </td>
                <td className={styles.mono} title={record.record_hash}>
                  {record.record_hash.slice(0, 12) + "..."}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {!loading && items.length === 0 ? (
        <p className={styles.muted}>Tidak ada record audit pada rentang ini.</p>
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
