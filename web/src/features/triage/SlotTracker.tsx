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

function formatValue(value: JsonValue | undefined): string {
  if (value === undefined || value === null || value === "") {
    return "—";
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

/** Filled slots plus the missing[] list straight from the slots SSE event. */
export function SlotTracker({ slots, missing }: SlotTrackerProps) {
  const values =
    slots !== null && typeof slots === "object" && !Array.isArray(slots)
      ? (slots as Record<string, JsonValue>)
      : {};
  const rows: Array<[string, JsonValue | undefined]> = [
    ["Segment", values["segment"]],
    ["Environment", values["environment"]],
    ["Gejala", values["symptom"]],
    ["Komponen", values["component"]],
    ["Paste log", values["has_log_paste"] === true ? "ada" : "tidak"],
  ];
  return (
    <div>
      <ul className={styles.slots} aria-label="Slot terisi">
        {rows.map(([label, value]) => (
          <li key={label} className={styles.chip}>
            {label}: {formatValue(value)}
          </li>
        ))}
      </ul>
      {missing.length === 0 ? null : (
        <ul className={styles.slots} aria-label="Slot kurang">
          {missing.map((name) => (
            <li key={name} className={styles.chip + " " + styles.chipMissing}>
              {"Belum diisi: " + labelForMissing(name)}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
