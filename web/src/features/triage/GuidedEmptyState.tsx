import { useState } from "react";
import type { RefObject } from "react";
import { SOP_SEGMENTS } from "../../lib/api/wire";
import type { SopSegment } from "../../lib/api/wire";
import styles from "./triage.module.css";

const SEGMENT_LABEL: Record<SopSegment, string> = {
  EBIS: "EBIS",
  RETAIL: "RETAIL",
  WIBS: "WIBS",
  GENERAL: "GENERAL",
};

const SEGMENT_DESCRIPTION: Record<SopSegment, string> = {
  EBIS: "Enterprise & Korporasi — Order AO, Quote, Billing & form EBIS",
  RETAIL: "Layanan Ritel — transaksi consumer, sinkronisasi & laporan retail",
  WIBS: "Wholesale & Carrier — interkoneksi, login WIBS & workflow wholesale",
  GENERAL: "Lintas Segmen — akses Siebel umum, login & performa aplikasi",
};

type StarterCategory = "error" | "workflow" | "access";
type CategoryFilter = "all" | StarterCategory;

interface StarterPrompt {
  readonly category: StarterCategory;
  readonly segment: SopSegment;
  readonly prompt: string;
}

const CATEGORY_LABEL: Record<StarterCategory, string> = {
  error: "Kode Error",
  workflow: "Order & Workflow",
  access: "Akses & Performa",
};

const CATEGORY_FILTERS: ReadonlyArray<{ readonly id: CategoryFilter; readonly label: string }> = [
  { id: "all", label: "Semua Topik" },
  { id: "error", label: CATEGORY_LABEL.error },
  { id: "workflow", label: CATEGORY_LABEL.workflow },
  { id: "access", label: CATEGORY_LABEL.access },
];

const EXAMPLES: Record<SopSegment, readonly StarterPrompt[]> = {
  EBIS: [
    {
      category: "error",
      segment: "EBIS",
      prompt: "Error ORA-00942 saat membuka form EBIS di prod",
    },
    {
      category: "workflow",
      segment: "EBIS",
      prompt: "Workflow EBIS gagal dengan SBL-DAT-00225",
    },
    {
      category: "access",
      segment: "EBIS",
      prompt: "Halaman EBIS menampilkan error setelah login",
    },
  ],
  RETAIL: [
    {
      category: "error",
      segment: "RETAIL",
      prompt: "Transaksi retail gagal simpan dengan ORA-00001",
    },
    {
      category: "workflow",
      segment: "RETAIL",
      prompt: "Sinkronisasi retail berhenti di tengah antrean",
    },
    {
      category: "access",
      segment: "RETAIL",
      prompt: "Laporan retail kosong padahal transaksi ada",
    },
  ],
  WIBS: [
    {
      category: "access",
      segment: "WIBS",
      prompt: "WIBS menolak login engineer dengan SBL-GEN-03006",
    },
    {
      category: "workflow",
      segment: "WIBS",
      prompt: "Workflow WIBS tidak berpindah status",
    },
    {
      category: "error",
      segment: "WIBS",
      prompt: "Error ORA-12154 saat WIBS memanggil database",
    },
  ],
  GENERAL: [
    {
      category: "access",
      segment: "GENERAL",
      prompt: "Aplikasi Siebel tidak bisa dibuka sejak pagi",
    },
    {
      category: "error",
      segment: "GENERAL",
      prompt: "Error SBL-DAT-00225 muncul di semua segmen",
    },
    {
      category: "workflow",
      segment: "GENERAL",
      prompt: "Performa aplikasi melambat setelah update",
    },
  ],
};

const QUICK_STARTERS: readonly StarterPrompt[] = [
  EXAMPLES.EBIS[0]!,
  EXAMPLES.RETAIL[1]!,
  EXAMPLES.WIBS[0]!,
  EXAMPLES.GENERAL[1]!,
];

interface GuidedEmptyStateProps {
  busy: boolean;
  limitNotice: string | null;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  onCreate: (segment: SopSegment, firstMessage?: string) => void;
}

/** Guided start: SOP handbook hero with quick segment pills & categorized starter prompts. */
export function GuidedEmptyState({
  busy,
  limitNotice,
  textareaRef,
  onCreate,
}: GuidedEmptyStateProps) {
  const [segment, setSegment] = useState<SopSegment | null>(null);
  const [category, setCategory] = useState<CategoryFilter>("all");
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

  const basePrompts = segment === null ? QUICK_STARTERS : EXAMPLES[segment];
  const visiblePrompts =
    category === "all"
      ? basePrompts
      : basePrompts.filter((item) => item.category === category);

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
          ref={textareaRef}
          id="welcome-sop-prompt"
          className={styles.heroTextarea}
          value={draft}
          disabled={busy}
          placeholder="Tanyakan SOP atau tulis gejala error (misal: cannot update sblprd.s_inv_prof di prod)..."
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.ctrlKey || event.metaKey || !event.shiftKey)) {
              event.preventDefault();
              submitQuickPrompt();
            }
          }}
        />
        <div className={styles.heroComposerFooter}>
          <div className={styles.segmentBlock}>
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
                    onClick={() => {
                      setSegment(item);
                      setCategory("all");
                    }}
                  >
                    {SEGMENT_LABEL[item]}
                  </button>
                );
              })}
            </div>
            <p className={styles.segmentHint}>
              {segment === null
                ? "Pilih segmen cepat agar AI langsung menyaring SOP yang sesuai, atau ketik langsung (default GENERAL)."
                : SEGMENT_LABEL[segment] + " — " + SEGMENT_DESCRIPTION[segment]}
            </p>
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
      <div className={styles.examplesSection}>
        <div className={styles.examplesHeaderRow}>
          <p className={styles.examplesHeading}>
            {segment === null
              ? "Contoh pertanyaan cepat (lintas segmen)"
              : "Contoh pertanyaan cepat (" + SEGMENT_LABEL[segment] + ")"}
          </p>
          <div className={styles.categoryFilterRow} role="group" aria-label="Filter kategori contoh">
            {CATEGORY_FILTERS.map((filter) => {
              const active = category === filter.id;
              return (
                <button
                  key={filter.id}
                  type="button"
                  className={active ? styles.categoryPillActive : styles.categoryPill}
                  aria-pressed={active}
                  disabled={busy}
                  onClick={() => setCategory(filter.id)}
                >
                  {filter.label}
                </button>
              );
            })}
          </div>
        </div>
        <ul className={styles.examplesGrid} aria-label="Contoh gejala">
          {visiblePrompts.map((item) => (
            <li key={item.segment + ":" + item.prompt} className={styles.exampleCardItem}>
              <div className={styles.exampleCardMeta}>
                <span className={styles.exampleCategoryBadge}>{CATEGORY_LABEL[item.category]}</span>
                {segment === null ? (
                  <span className={styles.exampleSegmentBadge}>{SEGMENT_LABEL[item.segment]}</span>
                ) : null}
              </div>
              <button
                type="button"
                className={styles.exampleCard}
                disabled={busy}
                onClick={() => onCreate(segment ?? item.segment, item.prompt)}
              >
                {item.prompt}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}
