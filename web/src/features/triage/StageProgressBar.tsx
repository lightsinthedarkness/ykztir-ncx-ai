import { TRIAGE_STAGES } from "../../lib/api/wire";
import type { TriageStage, VerdictKind } from "../../lib/api/wire";
import styles from "./triage.module.css";

interface StageClasses {
  stageInterview: string;
  stageAnalyze: string;
  stageConfirm: string;
  stageVerdict: string;
}

/** The module really declares these four classes; the cast avoids a pointless ?? per key. */
const classes = styles as unknown as StageClasses;

const STAGE_CLASS: Record<TriageStage, string> = {
  INTERVIEW: classes.stageInterview,
  ANALYZE: classes.stageAnalyze,
  CONFIRM: classes.stageConfirm,
  VERDICT: classes.stageVerdict,
};

const STAGE_LABEL: Record<TriageStage, string> = {
  INTERVIEW: "Interview",
  ANALYZE: "Analisa",
  CONFIRM: "Konfirmasi",
  VERDICT: "Vonis",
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

/** Four-stage indicator driven only by server state (spec §3.3.3). */
export function StageProgressBar({ stage, fastPath, verdictKind }: StageProgressBarProps) {
  return (
    <div className={styles.toolbar}>
      <ol className={styles.stageBar} aria-label="Progres triage">
        {TRIAGE_STAGES.map((item, index) => {
          const current = item === stage;
          const className = [
            styles.stageStep,
            STAGE_CLASS[item],
            current ? styles.stageCurrent : "",
          ]
            .join(" ")
            .trim();
          return (
            <li key={item} aria-current={current ? "step" : undefined} className={className}>
              <span>{index + 1}</span>
              <span>{STAGE_LABEL[item]}</span>
            </li>
          );
        })}
      </ol>
      <div className={styles.sessionMeta}>
        {fastPath ? <span className={styles.badge}>Fast Path</span> : null}
        {verdictKind === null ? null : (
          <span className={styles.badge}>{VERDICT_LABEL[verdictKind]}</span>
        )}
      </div>
    </div>
  );
}
