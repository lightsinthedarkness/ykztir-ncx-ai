import type { KanbanCardDto } from "../../lib/api/types";

export const KANBAN_LABEL_REGEX = /^[a-z0-9][a-z0-9-]{0,31}$/;
export const MAX_KANBAN_LABELS = 8;
export const MAX_KANBAN_CHECKLIST_ITEMS = 50;
export const IN_PROGRESS_WIP_LIMIT = 5;

export interface ChecklistProgress {
  done: number;
  total: number;
}

export type LabelValidationResult =
  | { ok: true; value: string }
  | { ok: false; error: string };

export function validateKanbanLabel(
  raw: string,
  existing: readonly string[],
): LabelValidationResult {
  const normalized = raw.trim().toLowerCase();
  if (normalized.length === 0) {
    return { ok: false, error: "Label tidak boleh kosong." };
  }
  if (!KANBAN_LABEL_REGEX.test(normalized)) {
    return {
      ok: false,
      error: "Gunakan huruf kecil, angka, atau tanda hubung (maks 32 karakter, diawali huruf/angka).",
    };
  }
  if (existing.includes(normalized)) {
    return { ok: false, error: "Label sudah ada di kartu ini." };
  }
  if (existing.length >= MAX_KANBAN_LABELS) {
    return { ok: false, error: "Maksimal 8 label per kartu." };
  }
  return { ok: true, value: normalized };
}

export function isCardOverdue(
  card: Pick<KanbanCardDto, "due_at" | "column_status" | "archived_at">,
  nowMs: number = Date.now(),
): boolean {
  if (card.due_at === null || card.column_status === "done" || card.archived_at !== null) {
    return false;
  }
  const dueMs = Date.parse(card.due_at);
  return !Number.isNaN(dueMs) && dueMs < nowMs;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

export function isoToDateTimeLocal(iso: string | null): string {
  if (iso === null) {
    return "";
  }
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return "";
  }
  return (
    String(date.getFullYear()) +
    "-" +
    pad2(date.getMonth() + 1) +
    "-" +
    pad2(date.getDate()) +
    "T" +
    pad2(date.getHours()) +
    ":" +
    pad2(date.getMinutes())
  );
}

export function dateTimeLocalToIso(value: string): string | null {
  const trimmed = value.trim();
  if (trimmed.length === 0) {
    return null;
  }
  const date = new Date(trimmed);
  if (Number.isNaN(date.getTime())) {
    return null;
  }
  return date.toISOString();
}

export function formatShortTimestamp(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return iso;
  }
  return new Intl.DateTimeFormat("id-ID", {
    day: "2-digit",
    month: "short",
    hour: "2-digit",
    minute: "2-digit",
  }).format(date);
}
