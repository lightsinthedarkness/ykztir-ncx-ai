import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { ASSET_REVIEW_STATUSES } from "../../lib/api/wire";
import type {
  AssetDocPriorityDto,
  AssetListParams,
  AssetListResponse,
  AssetReviewStatus,
  AssetSort,
  AssetSummaryDto,
} from "../../lib/api/types";
import { AdminPageHeader } from "./AdminPageHeader";
import { AuthenticatedImage } from "../../components/AuthenticatedImage";
import type { ImageState } from "../../components/AuthenticatedImage";
import { ScreenshotLightbox } from "../../components/ScreenshotLightbox";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import styles from "./admin.module.css";

type ReviewFilter = "pending_review" | "approved" | "rejected" | "";

const FILTER_OPTIONS: Array<{ value: ReviewFilter; label: string }> = [
  { value: "pending_review", label: "Menunggu review" },
  { value: "approved", label: "Disetujui" },
  { value: "rejected", label: "Ditolak" },
  { value: "", label: "Semua" },
];

function mergeAssets(existing: AssetSummaryDto[], incoming: AssetSummaryDto[]): AssetSummaryDto[] {
  const seen = new Set(existing.map((item) => item.asset_id));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.asset_id)) {
      seen.add(item.asset_id);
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

export function AssetsReviewPage() {
  const [reviewStatus, setReviewStatus] = useState<ReviewFilter>("pending_review");
  const [sortMode, setSortMode] = useState<AssetSort>("default");
  const [docPrioritySummary, setDocPrioritySummary] = useState<AssetDocPriorityDto[]>([]);
  const [includeArchived, setIncludeArchived] = useState(false);
  const [totalMatching, setTotalMatching] = useState<number | null>(null);
  const [docIdInput, setDocIdInput] = useState("");
  const [docId, setDocId] = useState("");
  const [items, setItems] = useState<AssetSummaryDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [serverStatus, setServerStatus] = useState<Record<string, AssetReviewStatus>>({});
  const [previewState, setPreviewState] = useState<Record<string, ImageState>>({});
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [savingId, setSavingId] = useState<string | null>(null);
  const savingRef = useRef<string | null>(null);
  const [lightbox, setLightbox] = useState<{ src: string; caption: string } | null>(null);
  const generation = useRef(0);

  const load = useCallback(
    async (cursor: string | null): Promise<boolean> => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      setFailure(null);
      try {
        const params: AssetListParams = { limit: 25, includeArchived };
        if (sortMode === "priority") {
          params.sort = "priority";
          params.includeDocSummary = true;
        }
        if (reviewStatus !== "") {
          params.reviewStatus = reviewStatus;
        }
        if (docId.trim() !== "") {
          params.docId = docId.trim();
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: AssetListResponse = await api.listAssets(params);
        if (generation.current !== requestGeneration) {
          return false;
        }
        setItems((previous) => (cursor === null ? page.items : mergeAssets(previous, page.items)));
        setNextCursor(page.next_cursor);
        setTotalMatching(page.total_matching);
        if (cursor === null) {
          setServerStatus({});
          setDocPrioritySummary(page.doc_priority_summary ?? []);
        }
        return true;
      } catch (caught) {
        if (generation.current === requestGeneration) {
          setFailure(toFailure(caught));
        }
        return false;
      } finally {
        if (generation.current === requestGeneration) {
          setLoading(false);
        }
      }
    },
    [docId, reviewStatus, includeArchived, sortMode],
  );

  useEffect(() => {
    setItems([]);
    setNextCursor(null);
    setTotalMatching(null);
    void load(null);
  }, [load]);

  const refreshAfterDecision = async () => {
    setNextCursor(null);
    setTotalMatching(null);
    if (!(await load(null))) {
      // A failed refresh must never leave pre-decision rows actionable.
      setItems([]);
      setServerStatus({});
    }
  };

  const decide = async (asset: AssetSummaryDto, decision: "approved" | "rejected") => {
    if (savingRef.current !== null) {
      return;
    }
    savingRef.current = asset.asset_id;
    setSavingId(asset.asset_id);
    setFailure(null);
    setNotice(null);
    const note = (notes[asset.asset_id] ?? "").trim();
    try {
      const result = await api.reviewAsset(
        asset.asset_id,
        note.length === 0 ? { decision } : { decision, note },
      );
      setNotice(
        result.review_status === "approved" && result.caption_indexed === false
          ? `Aset ${asset.asset_id} disetujui. Caption tidak diindeks pada tinjauan ini.`
          : `Aset ${asset.asset_id} ditandai ${result.review_status}.`,
      );
      await refreshAfterDecision();
    } catch (caught) {
      const conflict = toFailure(caught);
      if (conflict.code === "REVIEW_CONFLICT") {
        setServerStatus((previous) => {
          const next = { ...previous };
          delete next[asset.asset_id];
          return next;
        });
        await refreshAfterDecision();
        setFailure({
          ...conflict,
          message: "Aset sudah ditinjau dengan keputusan berbeda. Daftar dimuat ulang.",
        });
      } else {
        setFailure(conflict);
      }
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
        title="Review Aset"
        description="Tinjau dan setujui atau tolak screenshot SOP agar caption yang valid masuk ke indeks pencarian."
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
          <label htmlFor="asset-status">Status review</label>
          <select
            id="asset-status"
            disabled={savingId !== null}
            className={styles.select}
            value={reviewStatus}
            onChange={(event) => setReviewStatus(event.target.value as ReviewFilter)}
          >
            {FILTER_OPTIONS.map((option) => (
              <option key={option.label} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </div>
        <div className={styles.field}>
          <label htmlFor="asset-sort">Urutkan</label>
          <select
            id="asset-sort"
            disabled={savingId !== null}
            className={styles.select}
            value={sortMode}
            onChange={(event) => setSortMode(event.target.value as AssetSort)}
          >
            <option value="default">Default (Terbaru)</option>
            <option value="priority">Prioritas SOP (Pending terbanyak)</option>
          </select>
        </div>
        <div className={styles.field}>
          <label htmlFor="asset-doc">Doc ID</label>
          <input
            id="asset-doc"
            className={styles.input}
            value={docIdInput}
            onChange={(event) => setDocIdInput(event.target.value)}
          />
        </div>
        <button
          type="button"
          className={styles.button}
          disabled={savingId !== null}
          onClick={() => setDocId(docIdInput)}
        >
          Terapkan filter
        </button>
        <label>
          <input
            type="checkbox"
            checked={includeArchived}
            disabled={savingId !== null}
            onChange={(event) => setIncludeArchived(event.target.checked)}
          />{" "}
          Sertakan dokumen arsip
        </label>
      </div>
      {sortMode === "priority" && docPrioritySummary.length > 0 ? (
        <div className={styles.priorityStrip} aria-label="Prioritas dokumen SOP">
          <span className={styles.muted}>Top SOP pending:</span>
          {docPrioritySummary.slice(0, 5).map((doc) => (
            <button
              key={doc.doc_id}
              type="button"
              className={styles.priorityChip}
              onClick={() => {
                setDocIdInput(doc.doc_id);
                setDocId(doc.doc_id);
              }}
            >
              {doc.source_filename} ({String(doc.pending_count)})
            </button>
          ))}
        </div>
      ) : null}
      {totalMatching === null ? null : (
        <p aria-live="polite">Menampilkan {items.length} dari {totalMatching} aset</p>
      )}
      <ul className={styles.cards}>
        {items.map((asset) => {
          const status = serverStatus[asset.asset_id] ?? asset.review_status;
          const previewSrc =
            "/api/v1/admin/assets/" + encodeURIComponent(asset.asset_id) + "/preview";
          return (
            <li key={asset.asset_id} className={styles.card}>
              <span className={styles.mono} title={asset.asset_id}>
                {asset.asset_id}
              </span>
              <span className={styles.muted}>
                {asset.doc_id + " · v" + String(asset.doc_version)}
              </span>
              {asset.doc_is_archived === true ? (
                <span className={styles.badge}>Dokumen Arsip</span>
              ) : null}
              <span>{asset.section_heading}</span>
              <span className={styles.muted}>{asset.caption}</span>
              <span className={styles.badge}>{status}</span>
              <span className={styles.mono} title={asset.content_sha256}>
                {"sha: " + asset.content_sha256.slice(0, 12) + "..."}
              </span>
              <button
                type="button"
                className={styles.previewButton}
                aria-label={
                  "Perbesar pratinjau " +
                  asset.asset_id +
                  " (" +
                  asset.section_heading +
                  ")" +
                  (previewState[asset.asset_id] === "error"
                    ? " — Gambar tidak tersedia."
                    : previewState[asset.asset_id] === "ready"
                      ? ""
                      : " — Memuat gambar...")
                }
                onClick={() =>
                  setLightbox({
                    src: previewSrc,
                    caption: asset.section_heading + " — " + asset.caption,
                  })
                }
              >
                <AuthenticatedImage
                  src={previewSrc}
                  alt={asset.section_heading?.trim() || asset.asset_id}
                  className={styles.previewImage}
                  onStateChange={(nextState) => {
                    setPreviewState((previous) =>
                      previous[asset.asset_id] === nextState
                        ? previous
                        : { ...previous, [asset.asset_id]: nextState },
                    );
                  }}
                  onReviewStatus={(headerStatus) => {
                    const parsed = ASSET_REVIEW_STATUSES.find((item) => item === headerStatus);
                    if (parsed === undefined) {
                      return;
                    }
                    setServerStatus((previous) => ({ ...previous, [asset.asset_id]: parsed }));
                  }}
                />
              </button>
              <div className={styles.field}>
                <label htmlFor={"note-" + asset.asset_id}>Catatan review</label>
                <input
                  id={"note-" + asset.asset_id}
                  className={styles.input}
                  value={notes[asset.asset_id] ?? ""}
                  onChange={(event) =>
                    setNotes((previous) => ({
                      ...previous,
                      [asset.asset_id]: event.target.value,
                    }))
                  }
                />
              </div>
              <div className={styles.actions}>
                <button
                  type="button"
                  className={styles.buttonPrimary}
                  aria-label={"Setujui " + asset.asset_id}
                  disabled={savingId !== null}
                  onClick={() => void decide(asset, "approved")}
                >
                  Setujui
                </button>
                <button
                  type="button"
                  className={styles.button}
                  aria-label={"Tolak " + asset.asset_id}
                  disabled={savingId !== null}
                  onClick={() => void decide(asset, "rejected")}
                >
                  Tolak
                </button>
              </div>
            </li>
          );
        })}
      </ul>
      {!loading && items.length === 0 ? (
        <p className={styles.muted}>Tidak ada aset pada filter ini.</p>
      ) : null}
      {nextCursor === null ? null : (
        <button
          type="button"
          className={styles.button}
          disabled={loading || savingId !== null}
          onClick={() => void load(nextCursor)}
        >
          Muat lebih banyak
        </button>
      )}
      {lightbox === null ? null : (
        <ScreenshotLightbox
          src={lightbox.src}
          alt={lightbox.caption}
          caption={lightbox.caption}
          onClose={() => setLightbox(null)}
        />
      )}
    </div>
  );
}
