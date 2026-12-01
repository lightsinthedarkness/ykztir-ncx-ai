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

/** Guided start: pick a segment, or start from a sample symptom. */
export function GuidedEmptyState({ busy, limitNotice, onCreate }: GuidedEmptyStateProps) {
  const [segment, setSegment] = useState<SopSegment | null>(null);
  return (
    <section className={styles.empty} aria-label="Mulai triage">
      <h2>Mulai Triage SOP</h2>
      <p className={styles.counter}>
        Pilih segmen, lalu tulis gejala atau pakai contoh cepat di bawah.
      </p>
      {limitNotice === null ? null : (
        <p role="alert" className={styles.banner + " " + styles.bannerWarn}>
          {limitNotice}
        </p>
      )}
      <div className={styles.segmentGrid}>
        {SOP_SEGMENTS.map((item) => {
          const active = item === segment;
          return (
            <button
              key={item}
              type="button"
              className={
                active
                  ? styles.primaryButton + " " + styles.filterActive
                  : styles.primaryButton
              }
              aria-pressed={active}
              disabled={busy}
              onClick={() => setSegment(item)}
            >
              {SEGMENT_LABEL[item]}
            </button>
          );
        })}
      </div>
      {segment === null ? null : (
        <ul className={styles.examples} aria-label="Contoh gejala">
          {EXAMPLES[segment].map((example) => (
            <li key={example}>
              <button
                type="button"
                className={styles.exampleButton}
                disabled={busy}
                onClick={() => onCreate(segment, example)}
              >
                {example}
              </button>
            </li>
          ))}
        </ul>
      )}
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
    </section>
  );
}
