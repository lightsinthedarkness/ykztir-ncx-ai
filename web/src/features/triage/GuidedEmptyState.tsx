import { useState } from "react";
import { SOP_SEGMENTS } from "../../lib/api/wire";
import type { SopSegment } from "../../lib/api/wire";
import styles from "./triage.module.css";

const SEGMENT_LABEL: Record<SopSegment, string> = {
  EBIS: "EBIS",
  RETAIL: "RETAIL",
  WIBS: "WIBS",
  GENERAL: "GENERAL",
};

const EXAMPLES: Record<SopSegment, string[]> = {
  EBIS: [
    "Error ORA-00942 saat membuka form EBIS di prod",
    "Workflow EBIS gagal dengan SBL-DAT-00225",
    "Halaman EBIS menampilkan error setelah login",
  ],
  RETAIL: [
    "Transaksi retail gagal simpan dengan ORA-00001",
    "Sinkronisasi retail berhenti di tengah antrean",
    "Laporan retail kosong padahal transaksi ada",
  ],
  WIBS: [
    "WIBS menolak login engineer dengan SBL-GEN-03006",
    "Workflow WIBS tidak berpindah status",
    "Error ORA-12154 saat WIBS memanggil database",
  ],
  GENERAL: [
    "Aplikasi Siebel tidak bisa dibuka sejak pagi",
    "Error SBL-DAT-00225 muncul di semua segmen",
    "Performa aplikasi melambat setelah update",
  ],
};

interface GuidedEmptyStateProps {
  busy: boolean;
  limitNotice: string | null;
  onCreate: (segment: SopSegment, firstMessage?: string) => void;
}

/** Guided start: Claude/ChatGPT-style SOP handbook hero with direct prompt box & segment pills. */
export function GuidedEmptyState({ busy, limitNotice, onCreate }: GuidedEmptyStateProps) {
  const [segment, setSegment] = useState<SopSegment | null>(null);
  const [draft, setDraft] = useState("");
  const trimmedDraft = draft.trim();
  const canQuickSend = !busy && trimmedDraft.length > 0;

  const submitQuickPrompt = () => {
    if (!canQuickSend) {
      return;
    }
    onCreate(segment ?? "GENERAL", trimmedDraft);
    setDraft("");
  };

  return (
    <section className={styles.empty} aria-label="Mulai triage">
      <div className={styles.heroHeader}>
        <span className={styles.heroEyebrow}>Buku Panduan SOP AI · Advisory-Only</span>
        <h2 className={styles.heroTitle}>Mulai Triage SOP</h2>
        <p className={styles.heroSubtitle}>
          Tanyakan prosedur NCX, kode error ORA-/SBL-, atau gejala kendala — AI membantu belajar
          dan menelusuri SOP resmi yang disetujui.
        </p>
      </div>
      {limitNotice === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerWarn}>
          {limitNotice}
        </p>
      )}
      <div className={styles.heroComposer}>
        <label className="sr-only" htmlFor="welcome-sop-prompt">
          Tanya SOP atau tulis gejala
        </label>
        <textarea
          id="welcome-sop-prompt"
          className={styles.heroTextarea}
          value={draft}
          disabled={busy}
          placeholder="Tanyakan SOP atau tulis gejala error (misal: cannot update sblprd.s_inv_prof di prod)..."
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              submitQuickPrompt();
            }
          }}
        />
        <div className={styles.heroComposerFooter}>
          <div className={styles.segmentRow} role="group" aria-label="Pilih segmen SOP">
            {SOP_SEGMENTS.map((item) => {
              const active = item === segment;
              return (
                <button
                  key={item}
                  type="button"
                  className={active ? styles.segmentPillActive : styles.segmentPill}
                  aria-pressed={active}
                  disabled={busy}
                  onClick={() => setSegment(item)}
                >
                  {SEGMENT_LABEL[item]}
                </button>
              );
            })}
          </div>
          <div className={styles.heroActions}>
            <button
              type="button"
              className={styles.ghostButton}
              disabled={busy || segment === null}
              onClick={() => {
                if (segment !== null) {
                  onCreate(segment);
                }
              }}
            >
              Mulai sesi
            </button>
            <button
              type="button"
              className={styles.primaryButton}
              disabled={!canQuickSend}
              onClick={submitQuickPrompt}
            >
              Tanya AI
            </button>
          </div>
        </div>
      </div>
      {segment === null ? null : (
        <div className={styles.examplesSection}>
          <p className={styles.examplesHeading}>Contoh pertanyaan cepat ({SEGMENT_LABEL[segment]})</p>
          <ul className={styles.examplesGrid} aria-label="Contoh gejala">
            {EXAMPLES[segment].map((example) => (
              <li key={example}>
                <button
                  type="button"
                  className={styles.exampleCard}
                  disabled={busy}
                  onClick={() => onCreate(segment, example)}
                >
                  {example}
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
