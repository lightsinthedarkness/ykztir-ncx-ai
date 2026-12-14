import { describe, expect, it } from "vitest";
import {
  dateTimeLocalToIso,
  formatShortTimestamp,
  isCardOverdue,
  isoToDateTimeLocal,
  validateKanbanLabel,
} from "./KanbanCardUtils";

describe("KanbanCardUtils", () => {
  it("validates kanban labels against backend format, duplicates, and max 8 cap", () => {
    expect(validateKanbanLabel("  Auto-Triage ", [])).toEqual({
      ok: true,
      value: "auto-triage",
    });
    expect(validateKanbanLabel("   ", [])).toEqual({
      ok: false,
      error: "Label tidak boleh kosong.",
    });
    expect(validateKanbanLabel("-bad", [])).toMatchObject({ ok: false });
    expect(validateKanbanLabel("bad_label", [])).toMatchObject({ ok: false });
    expect(validateKanbanLabel("a".repeat(33), [])).toMatchObject({ ok: false });
    expect(validateKanbanLabel("auto-triage", ["auto-triage"])).toEqual({
      ok: false,
      error: "Label sudah ada di kartu ini.",
    });
    expect(
      validateKanbanLabel("label-9", ["l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8"]),
    ).toEqual({
      ok: false,
      error: "Maksimal 8 label per kartu.",
    });
  });

  it("computes overdue state accurately across active, done, archived, and invalid dates", () => {
    const now = Date.parse("2026-12-14T12:00:00Z");
    expect(
      isCardOverdue(
        { due_at: "2026-12-14T11:00:00Z", column_status: "in_progress", archived_at: null },
        now,
      ),
    ).toBe(true);
    expect(
      isCardOverdue(
        { due_at: "2026-12-14T13:00:00Z", column_status: "in_progress", archived_at: null },
        now,
      ),
    ).toBe(false);
    expect(
      isCardOverdue(
        { due_at: "2026-12-14T11:00:00Z", column_status: "done", archived_at: null },
        now,
      ),
    ).toBe(false);
    expect(
      isCardOverdue(
        {
          due_at: "2026-12-14T11:00:00Z",
          column_status: "backlog",
          archived_at: "2026-12-14T10:00:00Z",
        },
        now,
      ),
    ).toBe(false);
    expect(
      isCardOverdue({ due_at: null, column_status: "backlog", archived_at: null }, now),
    ).toBe(false);
    expect(
      isCardOverdue({ due_at: "not-a-date", column_status: "backlog", archived_at: null }, now),
    ).toBe(false);
  });

  it("converts RFC3339 and datetime-local values and formats timestamps safely", () => {
    expect(isoToDateTimeLocal(null)).toBe("");
    expect(isoToDateTimeLocal("invalid")).toBe("");
    const localStr = isoToDateTimeLocal("2026-12-15T10:30:00.000Z");
    expect(localStr).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/);
    const roundTrip = dateTimeLocalToIso(localStr);
    expect(roundTrip).toBe("2026-12-15T10:30:00.000Z");

    expect(dateTimeLocalToIso("")).toBeNull();
    expect(dateTimeLocalToIso("not-a-date")).toBeNull();

    expect(formatShortTimestamp("not-a-date")).toBe("not-a-date");
    expect(formatShortTimestamp("2026-12-15T10:30:00Z").length).toBeGreaterThan(4);
  });
});
