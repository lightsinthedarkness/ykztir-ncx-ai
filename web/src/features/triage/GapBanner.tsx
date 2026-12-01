import type { CitationGap } from "../../lib/api/types";
import styles from "./citation.module.css";

interface GapBannerProps {
  gap?: CitationGap | null;
}

/** Honest no-match state: no fabricated steps, the gap is recorded for the Admin queue. */
export function GapBanner({ gap = null }: GapBannerProps) {
  return (
    <section role="status" className={styles.gap} aria-label="SOP-Gap">
      <h3 className={styles.gapTitle}>Tidak ada SOP yang cocok</h3>
      <p>
        Belum ada SOP terverifikasi yang cocok, sehingga asisten tidak mengarang langkah atau
        query. Pertanyaan ini dicatat sebagai SOP-Gap untuk ditinjau Admin.
      </p>
      {gap === null ? null : (
        <p className={styles.gapMeta}>
          <span>
            {"Gap: "}
            <span className={styles.gapId}>{gap.gap_id}</span>
          </span>
          <span>{"Segmen: " + gap.segment}</span>
          <span>{"Kemunculan: " + String(gap.occurrence_count)}</span>
        </p>
      )}
    </section>
  );
}
