import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { DURABLE_JOB_KINDS, DURABLE_JOB_STATUSES } from "../../lib/api/wire";
import { ApiError } from "../../lib/api/types";
import type {
  DurableJobDto,
  DurableJobKind,
  DurableJobListResponse,
  DurableJobStatus,
} from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import { AdminPageHeader } from "./AdminPageHeader";
import styles from "./admin.module.css";

const KIND_LABEL: Record<DurableJobKind, string> = {
  sop_freshness_audit: "Audit Kesegaran SOP",
  knowledge_consistency_sync: "Cek Konsistensi PG/Qdrant",
  periodic_triage_report_draft: "Draft Laporan Periodik",
  hermes_eval_cycle: "Siklus Hermes Eval",
  workflow_run: "Workflow Visual",
};

const STATUS_LABEL: Record<DurableJobStatus, string> = {
  queued: "Antre",
  running: "Berjalan",
  completed: "Selesai",
  dead_letter: "Dead Letter",
};

function mergeJobs(existing: DurableJobDto[], incoming: DurableJobDto[]): DurableJobDto[] {
  const seen = new Set(existing.map((item) => item.job_id));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.job_id)) {
      seen.add(item.job_id);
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

function workerOrErrorText(job: DurableJobDto): string {
  if (job.last_error_code !== null && job.leased_by !== null) {
    return job.leased_by + " · " + job.last_error_code;
  }
  if (job.last_error_code !== null) {
    return job.last_error_code;
  }
  if (job.leased_by !== null) {
    return job.leased_by;
  }
  return "-";
}

export function JobsPage() {
  const [status, setStatus] = useState<DurableJobStatus | "">("");
  const [jobKind, setJobKind] = useState<DurableJobKind | "">("");
  const [items, setItems] = useState<DurableJobDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [requeuingId, setRequeuingId] = useState<string | null>(null);
  const generation = useRef(0);
  const requeuingRef = useRef<string | null>(null);

  const load = useCallback(
    async (cursor: string | null) => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      setFailure(null);
      try {
        const params: {
          status?: DurableJobStatus;
          jobKind?: DurableJobKind;
          limit: number;
          cursor?: string;
        } = { limit: 25 };
        if (status !== "") {
          params.status = status;
        }
        if (jobKind !== "") {
          params.jobKind = jobKind;
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: DurableJobListResponse = await api.listAdminJobs(params);
        if (generation.current !== requestGeneration) {
          return;
        }
        setItems((previous) => (cursor === null ? page.items : mergeJobs(previous, page.items)));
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
    [jobKind, status],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  const requeue = async (job: DurableJobDto) => {
    if (requeuingRef.current !== null) {
      return;
    }
    const actionGeneration = generation.current;
    requeuingRef.current = job.job_id;
    setRequeuingId(job.job_id);
    setFailure(null);
    setNotice(null);
    try {
      const updated = await api.requeueDurableJob(job.job_id);
      if (generation.current === actionGeneration) {
        if (status === "dead_letter") {
          setItems((previous) => previous.filter((item) => item.job_id !== updated.job_id));
        } else {
          setItems((previous) =>
            previous.map((item) => (item.job_id === updated.job_id ? updated : item)),
          );
        }
        setNotice("Job " + updated.job_id + " dikembalikan ke antrean.");
      }
    } catch (caught) {
      if (generation.current === actionGeneration) {
        if (
          caught instanceof ApiError &&
          (caught.code === "REVIEW_CONFLICT" || caught.code === "JOB_NOT_FOUND")
        ) {
          await load(null);
          setFailure(toFailure(caught));
        } else {
          setFailure(toFailure(caught));
        }
      }
    } finally {
      requeuingRef.current = null;
      setRequeuingId(null);
    }
  };

  return (
    <div className={styles.page}>
      <AdminPageHeader
        group="Automation"
        groupTo="/admin/board"
        title="Antrean Job"
        description="Awasi eksekusi job latar belakang, status percobaan ulang, dan requeue tugas dead-letter."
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
          <label htmlFor="jobs-status-filter">Status</label>
          <select
            id="jobs-status-filter"
            className={styles.select}
            value={status}
            onChange={(event) => setStatus(event.target.value as DurableJobStatus | "")}
          >
            <option value="">Semua status</option>
            {DURABLE_JOB_STATUSES.map((item) => (
              <option key={item} value={item}>
                {STATUS_LABEL[item] + " (" + item + ")"}
              </option>
            ))}
          </select>
        </div>
        <div className={styles.field}>
          <label htmlFor="jobs-kind-filter">Jenis Job</label>
          <select
            id="jobs-kind-filter"
            className={styles.select}
            value={jobKind}
            onChange={(event) => setJobKind(event.target.value as DurableJobKind | "")}
          >
            <option value="">Semua jenis</option>
            {DURABLE_JOB_KINDS.map((item) => (
              <option key={item} value={item}>
                {KIND_LABEL[item] + " (" + item + ")"}
              </option>
            ))}
          </select>
        </div>
        <button
          type="button"
          className={styles.button}
          disabled={loading}
          onClick={() => void load(null)}
        >
          {loading ? "Memuat..." : "Muat Ulang"}
        </button>
      </div>

      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th scope="col">Jenis Job</th>
              <th scope="col">Status</th>
              <th scope="col">Percobaan</th>
              <th scope="col">Worker / Error</th>
              <th scope="col">Kunci Idempotensi</th>
              <th scope="col">Aksi</th>
            </tr>
          </thead>
          <tbody>
            {!loading && items.length === 0 ? (
              <tr>
                <td colSpan={6}>Belum ada job pada filter ini.</td>
              </tr>
            ) : (
              items.map((job) => (
                <tr key={job.job_id}>
                  <td>{KIND_LABEL[job.job_kind]}</td>
                  <td className={styles.mono}>{STATUS_LABEL[job.status]}</td>
                  <td>
                    {String(job.attempts)} / {String(job.max_attempts)}
                  </td>
                  <td className={styles.mono}>{workerOrErrorText(job)}</td>
                  <td className={styles.mono}>{job.idempotency_key}</td>
                  <td>
                    {job.status === "dead_letter" ? (
                      <button
                        type="button"
                        className={styles.buttonPrimary}
                        aria-label={"Antrekan ulang job " + job.job_id}
                        disabled={requeuingId !== null}
                        onClick={() => void requeue(job)}
                      >
                        {requeuingId === job.job_id ? "Mengantrekan..." : "Antrekan Ulang"}
                      </button>
                    ) : (
                      "-"
                    )}
                  </td>
                </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {nextCursor !== null ? (
        <div className={styles.actions}>
          <button
            type="button"
            className={styles.button}
            disabled={loading}
            onClick={() => void load(nextCursor)}
          >
            Muat lebih banyak
          </button>
        </div>
      ) : null}
    </div>
  );
}
