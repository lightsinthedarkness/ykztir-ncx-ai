import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";
import { api } from "../../lib/api/client";
import { SOP_SEGMENTS, SOURCE_TYPES } from "../../lib/api/wire";
import type {
  ConsistencyResponse,
  DocumentListResponse,
  DocumentSummaryDto,
  SimilarDocumentDto,
  SopSegment,
  SourceType,
} from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import styles from "./admin.module.css";

function mergeDocuments(
  existing: DocumentSummaryDto[],
  incoming: DocumentSummaryDto[],
): DocumentSummaryDto[] {
  const seen = new Set(existing.map((item) => item.doc_id));
  const merged = [...existing];
  for (const item of incoming) {
    if (!seen.has(item.doc_id)) {
      seen.add(item.doc_id);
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

export function DocumentsPage() {
  const [segment, setSegment] = useState<SopSegment | "">("");
  const [sourceType, setSourceType] = useState<SourceType | "">("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const [items, setItems] = useState<DocumentSummaryDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [similarTitle, setSimilarTitle] = useState("");
  const [similarSegment, setSimilarSegment] = useState<SopSegment | "">("");
  const [similar, setSimilar] = useState<SimilarDocumentDto[] | null>(null);
  const [similarFailure, setSimilarFailure] = useState<StreamFailure | null>(null);
  const [consistency, setConsistency] = useState<{
    docId: string;
    data: ConsistencyResponse;
  } | null>(null);
  const [consistencyLoading, setConsistencyLoading] = useState<string | null>(null);
  const [archiveTarget, setArchiveTarget] = useState<DocumentSummaryDto | null>(null);
  const generation = useRef(0);
  const archiveButtonRef = useRef<HTMLButtonElement>(null);

  const load = useCallback(
    async (cursor: string | null) => {
      const requestGeneration = ++generation.current;
      setLoading(true);
      try {
        const params: {
          segment?: SopSegment;
          sourceType?: SourceType;
          includeArchived: boolean;
          limit: number;
          cursor?: string;
        } = { includeArchived, limit: 25 };
        if (segment !== "") {
          params.segment = segment;
        }
        if (sourceType !== "") {
          params.sourceType = sourceType;
        }
        if (cursor !== null) {
          params.cursor = cursor;
        }
        const page: DocumentListResponse = await api.listDocuments(params);
        if (generation.current !== requestGeneration) {
          return;
        }
        setItems((previous) => (cursor === null ? page.items : mergeDocuments(previous, page.items)));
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
    [includeArchived, segment, sourceType],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  useEffect(() => {
    if (archiveTarget === null) {
      return;
    }
    archiveButtonRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setArchiveTarget(null);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [archiveTarget]);

  const searchSimilar = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const title = similarTitle.trim();
    if (title.length === 0) {
      return;
    }
    setSimilarFailure(null);
    try {
      const params: { title: string; segment?: SopSegment; limit: number } = {
        title,
        limit: 5,
      };
      if (similarSegment !== "") {
        params.segment = similarSegment;
      }
      const response = await api.similarDocuments(params);
      setSimilar(response.items);
    } catch (caught) {
      setSimilarFailure(toFailure(caught));
    }
  };

  const checkConsistency = async (docId: string) => {
    setConsistencyLoading(docId);
    setConsistency(null);
    try {
      const data = await api.documentConsistency(docId);
      setConsistency({ docId, data });
    } catch (caught) {
      setFailure(toFailure(caught));
    } finally {
      setConsistencyLoading(null);
    }
  };

  const confirmArchive = async () => {
    if (archiveTarget === null) {
      return;
    }
    const target = archiveTarget;
    setArchiveTarget(null);
    try {
      const result = await api.archiveDocument(target.doc_id);
      setItems((previous) =>
        previous.map((item) =>
          item.doc_id === target.doc_id ? { ...item, is_archived: true } : item,
        ),
      );
      setNotice(
        "Dokumen " +
          target.source_filename +
          " diarsipkan. " +
          String(result.points_deactivated) +
          " point dinonaktifkan.",
      );
    } catch (caught) {
      setFailure(toFailure(caught));
    }
  };

  return (
    <div className={styles.page}>
      <h1>Dokumen SOP</h1>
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
          <label htmlFor="doc-segment">Segmen</label>
          <select
            id="doc-segment"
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
        <div className={styles.field}>
          <label htmlFor="doc-source">Tipe sumber</label>
          <select
            id="doc-source"
            className={styles.select}
            value={sourceType}
            onChange={(event) => setSourceType(event.target.value as SourceType | "")}
          >
            <option value="">Semua</option>
            {SOURCE_TYPES.map((item) => (
              <option key={item} value={item}>
                {item}
              </option>
            ))}
          </select>
        </div>
        <label className={styles.checkbox} htmlFor="doc-archived">
          <input
            id="doc-archived"
            type="checkbox"
            checked={includeArchived}
            onChange={(event) => setIncludeArchived(event.target.checked)}
          />
          Termasuk arsip
        </label>
      </div>
      <div className={styles.tableWrap}>
        <table className={styles.table}>
          <thead>
            <tr>
              <th>Doc ID</th>
              <th>Berkas</th>
              <th>Segmen</th>
              <th>Sumber</th>
              <th>Versi</th>
              <th>Chunk</th>
              <th>Status</th>
              <th>Diperbarui</th>
              <th>Aksi</th>
            </tr>
          </thead>
          <tbody>
            {items.map((doc) => (
              <tr key={doc.doc_id}>
                <td className={styles.mono} title={doc.doc_id}>
                  {doc.doc_id}
                </td>
                <td>{doc.source_filename}</td>
                <td>
                  <span className={styles.badge}>{doc.segment}</span>
                </td>
                <td>{doc.source_type}</td>
                <td>{"v" + String(doc.active_version)}</td>
                <td>{String(doc.chunk_count)}</td>
                <td>
                  <span className={doc.is_archived ? styles.badge + " " + styles.badgeWarn : styles.badge}>
                    {doc.is_archived ? "arsip" : "aktif"}
                  </span>
                </td>
                <td className={styles.muted}>{doc.updated_at}</td>
                <td>
                  <div className={styles.actions}>
                    <button
                      type="button"
                      className={styles.button}
                      disabled={consistencyLoading !== null}
                      onClick={() => void checkConsistency(doc.doc_id)}
                    >
                      {consistencyLoading === doc.doc_id ? "Memeriksa..." : "Cek Konsistensi"}
                    </button>
                    <button
                      type="button"
                      className={styles.button}
                      disabled={doc.is_archived}
                      onClick={() => setArchiveTarget(doc)}
                    >
                      Arsipkan
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {consistency === null ? null : (
        <p role="status" className={styles.banner + " " + (consistency.data.consistent ? styles.bannerOk : styles.bannerError)}>
          {consistency.data.consistent
            ? "Konsisten: registry v" + String(consistency.data.registry_version) + " = vektor v" + String(consistency.data.vector_version ?? 0) + "."
            : "Drift Terdeteksi: registry v" + String(consistency.data.registry_version) + " vs vektor v" + String(consistency.data.vector_version ?? 0) + "."}
        </p>
      )}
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
      <section aria-label="Cek dokumen mirip">
        <h2>Cek Dokumen Mirip</h2>
        <form className={styles.filters} onSubmit={(event) => void searchSimilar(event)}>
          <div className={styles.field}>
            <label htmlFor="similar-title">Judul</label>
            <input
              id="similar-title"
              className={styles.input}
              value={similarTitle}
              onChange={(event) => setSimilarTitle(event.target.value)}
            />
          </div>
          <div className={styles.field}>
            <label htmlFor="similar-segment">Segmen</label>
            <select
              id="similar-segment"
              className={styles.select}
              value={similarSegment}
              onChange={(event) => setSimilarSegment(event.target.value as SopSegment | "")}
            >
              <option value="">Semua</option>
              {SOP_SEGMENTS.map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </div>
          <button type="submit" className={styles.buttonPrimary}>
            Cari dokumen mirip
          </button>
        </form>
        {similarFailure === null ? null : (
          <p role="alert" className={styles.banner + " " + styles.bannerError}>
            {failureText(similarFailure)}
          </p>
        )}
        {similar !== null && similar.length === 0 ? (
          <p className={styles.muted}>Tidak ada dokumen serupa.</p>
        ) : null}
        {similar === null || similar.length === 0 ? null : (
          <ul className={styles.cards}>
            {similar.map((item) => (
              <li key={item.doc_id} className={styles.card}>
                <span className={styles.mono} title={item.doc_id}>
                  {item.doc_id}
                </span>
                <strong>{item.source_filename}</strong>
                <span className={styles.muted}>
                  {"v" + String(item.doc_version) + " · skor " + item.score.toFixed(3)}
                </span>
              </li>
            ))}
          </ul>
        )}
      </section>
      {archiveTarget === null ? null : (
        <div className={styles.dialogBackdrop} role="presentation">
          <div
            role="dialog"
            aria-modal="true"
            aria-label="Konfirmasi arsip dokumen"
            className={styles.dialog}
          >
            <h3>Arsipkan dokumen?</h3>
            <p>
              {archiveTarget.source_filename}
              {" (v" + String(archiveTarget.active_version) + ") akan diarsipkan."}
            </p>
            <div className={styles.actions}>
              <button
                type="button"
                className={styles.button}
                onClick={() => setArchiveTarget(null)}
              >
                Batal
              </button>
              <button
                ref={archiveButtonRef}
                type="button"
                className={styles.buttonPrimary}
                onClick={() => void confirmArchive()}
              >
                Arsipkan sekarang
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
