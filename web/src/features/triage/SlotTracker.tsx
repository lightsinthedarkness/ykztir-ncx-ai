import { useState } from "react";
import type { JsonValue } from "../../lib/api/types";
import styles from "./triage.module.css";

const MISSING_LABEL: Record<string, string> = {
  segment: "Segmen",
  environment: "Environment",
  symptom: "Gejala",
  component: "Komponen",
};

function labelForMissing(name: string): string {
  return MISSING_LABEL[name] ?? name;
}

function formatFilledValue(value: JsonValue | undefined): string | null {
  if (value === undefined || value === null || value === "") {
    return null;
  }
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  return "…";
}

interface SlotTrackerProps {
  slots: JsonValue;
  missing: string[];
}

/**
 * Compact collapsible slot summary (F7.4 Item 3): by default shows only filled slots
 * plus the missing[] indicator, eliminating `Paste log: tidak` and `Komponen: —` noise.
 */
export function SlotTracker({ slots, missing }: SlotTrackerProps) {
  const [expanded, setExpanded] = useState(false);
  const values =
    slots !== null && typeof slots === "object" && !Array.isArray(slots)
      ? (slots as Record<string, JsonValue>)
      : {};

  const candidateRows: Array<[string, JsonValue | undefined]> = [
    ["Segment", values["segment"]],
    ["Environment", values["environment"]],
    ["Gejala", values["symptom"]],
    ["Komponen", values["component"]],
  ];
  const filledRows: Array<[string, string]> = [];
  for (const [label, raw] of candidateRows) {
    const formatted = formatFilledValue(raw);
    if (formatted !== null) {
      filledRows.push([label, formatted]);
    }
  }
  const hasLog = values["has_log_paste"] === true;

  return (
    <div className={styles.slotTracker}>
      <div className={styles.slotTrackerRow}>
        <ul className={styles.slots} aria-label="Slot terisi">
          {filledRows.map(([label, text]) => (
            <li key={label} className={styles.chip}>
              {label}: {text}
            </li>
          ))}
          {hasLog ? (
            <li className={styles.chip}>Paste log: ada</li>
          ) : null}
        </ul>
        <button
          type="button"
          className={styles.slotToggleButton}
          aria-expanded={expanded}
          aria-controls="slot-tracker-details"
          onClick={() => setExpanded((previous) => !previous)}
        >
          {expanded ? "Ringkas slot" : "Rincian slot"}
        </button>
      </div>
      {missing.length === 0 ? null : (
        <ul className={styles.slots} aria-label="Slot kurang">
          {missing.map((name) => (
            <li key={name} className={styles.chip + " " + styles.chipMissing}>
              {"Belum diisi: " + labelForMissing(name)}
            </li>
          ))}
        </ul>
      )}
      {expanded ? (
        <div id="slot-tracker-details" className={styles.slotDetails}>
          {candidateRows.map(([label, raw]) => (
            <span key={label} className={styles.sessionMeta}>
              {label}: {formatFilledValue(raw) ?? "belum diisi"}
            </span>
          ))}
          <span className={styles.sessionMeta}>
            Lampiran log: {hasLog ? "ada" : "belum ada"}
          </span>
        </div>
      ) : null}
    </div>
  );
}
