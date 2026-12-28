import { TRIAGE_STAGES } from "../../lib/api/wire";
import type { TriageStage, VerdictKind } from "../../lib/api/wire";
import styles from "./triage.module.css";

interface StageClasses {
  stageInterview: string;
  stageAnalyze: string;
  stageConfirm: string;
  stageVerdict: string;
  stageInterviewActive: string;
  stageAnalyzeActive: string;
  stageConfirmActive: string;
  stageVerdictActive: string;
}

/** The module really declares these classes; the cast avoids a pointless ?? per key. */
const classes = styles as unknown as StageClasses;

const STAGE_CLASS: Record<TriageStage, string> = {
  INTERVIEW: classes.stageInterview,
  ANALYZE: classes.stageAnalyze,
  CONFIRM: classes.stageConfirm,
  VERDICT: classes.stageVerdict,
};

const STAGE_ACTIVE_CLASS: Record<TriageStage, string> = {
  INTERVIEW: classes.stageInterviewActive,
  ANALYZE: classes.stageAnalyzeActive,
  CONFIRM: classes.stageConfirmActive,
  VERDICT: classes.stageVerdictActive,
};

const STAGE_LABEL: Record<TriageStage, string> = {
  INTERVIEW: "Info Kendala",
  ANALYZE: "Cari SOP",
  CONFIRM: "Konfirmasi",
  VERDICT: "Solusi Final",
};

const STAGE_HINT: Record<TriageStage, string> = {
  INTERVIEW: "Kumpulkan segmen, environment, dan gejala utama.",
  ANALYZE: "Mencocokkan gejala dengan dokumen SOP terverifikasi.",
  CONFIRM: "Konfirmasi kecocokan langkah SOP sebelum solusi final.",
  VERDICT: "Solusi final selesai — Handover Note siap dibuat.",
};

const VERDICT_LABEL: Record<VerdictKind, string> = {
  grounded: "Bersitasi SOP",
  no_sop_match: "Tanpa SOP (Gap)",
};

interface StageProgressBarProps {
  stage: TriageStage;
  fastPath: boolean;
  verdictKind: VerdictKind | null;
}

/** Four-stage indicator driven only by server state (spec §3.3.3 / F7.4 Item 3). */
export function StageProgressBar({ stage, fastPath, verdictKind }: StageProgressBarProps) {
  const currentIndex = TRIAGE_STAGES.indexOf(stage);
  return (
    <div className={styles.stageCluster}>
      <div className={styles.toolbar}>
        <ol className={styles.stageBar} aria-label="Progres triage">
          {TRIAGE_STAGES.map((item, index) => {
            const current = item === stage;
            const completed = index < currentIndex;
            const className = [
              styles.stageStep,
              STAGE_CLASS[item],
              current ? styles.stageCurrent + " " + STAGE_ACTIVE_CLASS[item] : "",
              completed ? styles.stageDone : "",
            ]
              .filter(Boolean)
              .join(" ");
            return (
              <li key={item} aria-current={current ? "step" : undefined} className={className}>
                <span className={styles.stageIndex} aria-hidden="true">
                  {completed ? "✓" : index + 1}
                </span>
                <span>{STAGE_LABEL[item]}</span>
              </li>
            );
          })}
        </ol>
        <div className={styles.sessionMeta}>
          {fastPath ? <span className={styles.badge}>Fast Path</span> : null}
          {verdictKind === null ? null : (
            <span
              className={
                verdictKind === "grounded"
                  ? styles.badge + " " + styles.badgeOk
                  : styles.badge + " " + styles.badgeWarn
              }
            >
              {VERDICT_LABEL[verdictKind]}
            </span>
          )}
        </div>
      </div>
      <p className={styles.stageHint + " " + STAGE_CLASS[stage]}>{STAGE_HINT[stage]}</p>
    </div>
  );
}
