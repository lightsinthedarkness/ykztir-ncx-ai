import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { FEEDBACK_RATINGS } from "../../lib/api/wire";
import type {
  AdminFeedbackResponse,
  FeedbackDto,
  FeedbackRating,
  FeedbackReasonCode,
} from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import { AdminPageHeader } from "./AdminPageHeader";
import styles from "./admin.module.css";

const RATING_LABEL: Record<FeedbackRating, string> = {
  helpful: "Membantu",
  unhelpful: "Kurang membantu",
};

const REASON_LABEL: Record<FeedbackReasonCode, string> = {
  inaccurate: "Tidak akurat",
  incomplete: "Kurang lengkap",
  wrong_sop: "SOP tidak tepat",
  unsafe_or_off_topic: "Di luar topik / tidak aman",
  other: "Lainnya",
};

function mergeFeedback(existing: FeedbackDto[], incoming: FeedbackDto[]): FeedbackDto[] {
  const seen = new Set(existing.map((item) => item.feedback_id));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.feedback_id)) {
      seen.add(item.feedback_id);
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

export function FeedbackPage() {
  const [rating, setRating] = useState<FeedbackRating | "">("");
  const [items, setItems] = useState<FeedbackDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const generation = useRef(0);

  const load = useCallback(
    async (cursor: string | null) => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      setFailure(null);
      try {
        const params: {
          rating?: FeedbackRating;
          limit: number;
          cursor?: string;
        } = { limit: 25 };
        if (rating !== "") {
          params.rating = rating;
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: AdminFeedbackResponse = await api.listAdminFeedback(params);
        if (generation.current !== requestGeneration) {
          return;
        }
        setItems((previous) =>
          cursor === null ? page.items : mergeFeedback(previous, page.items),
        );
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
    [rating],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  return (
    <div className={styles.page}>
      <AdminPageHeader
        group="Basis SOP"
        groupTo="/admin/documents"
        title="Feedback User"
        description="Evaluasi penilaian dan catatan user terhadap jawaban AI untuk menentukan perbaikan SOP."
      />
      {failure === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerError}>
          {failureText(failure)}
        </p>
      )}
      <div className={styles.filters}>
        <div className={styles.field}>
          <label htmlFor="feedback-rating-filter">Rating</label>
          <select
            id="feedback-rating-filter"
            className={styles.select}
            value={rating}
            onChange={(event) => setRating(event.target.value as FeedbackRating | "")}
          >
            <option value="">Semua rating</option>
            {FEEDBACK_RATINGS.map((item) => (
              <option key={item} value={item}>
                {RATING_LABEL[item] + " (" + item + ")"}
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
              <th scope="col">Rating</th>
              <th scope="col">Alasan</th>
              <th scope="col">Sesi / Turn</th>
              <th scope="col">Catatan</th>
              <th scope="col">Waktu</th>
            </tr>
          </thead>
          <tbody>
            {!loading && items.length === 0 ? (
              <tr>
                <td colSpan={5}>Belum ada feedback pada filter ini.</td>
              </tr>
            ) : (
              items.map((item) => (
                <tr key={item.feedback_id}>
                  <td>{RATING_LABEL[item.rating]}</td>
                  <td>{item.reason_code === null ? "-" : REASON_LABEL[item.reason_code]}</td>
                  <td className={styles.mono}>
                    {item.session_id} #{String(item.turn_index)}
                  </td>
                  <td>{item.note === null ? "-" : item.note}</td>
                  <td className={styles.mono}>{item.updated_at}</td>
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
