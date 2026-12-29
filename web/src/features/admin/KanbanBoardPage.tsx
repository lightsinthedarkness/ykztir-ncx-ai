import { useCallback, useEffect, useRef, useState } from "react";
import type { DragEvent, FormEvent } from "react";
import { AdminPageHeader } from "./AdminPageHeader";
import { api } from "../../lib/api/client";
import {
  KANBAN_CARD_KINDS,
  KANBAN_COLUMNS,
  KANBAN_PRIORITIES,
} from "../../lib/api/wire";
import { ApiError } from "../../lib/api/types";
import type {
  AutomationWorkflowKind,
  KanbanCardDto,
  KanbanCardKind,
  KanbanColumn,
  KanbanPriority,
  KanbanUpdateEvent,
} from "../../lib/api/types";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import { BoardAssistantPane } from "./BoardAssistantPane";
import { KanbanCardDrawer } from "./KanbanCardDrawer";
import {
  IN_PROGRESS_WIP_LIMIT,
  formatShortTimestamp,
  isCardOverdue,
} from "./KanbanCardUtils";
import type { ChecklistProgress } from "./KanbanCardUtils";
import adminStyles from "./admin.module.css";
import styles from "./KanbanBoardPage.module.css";

const BASE_SSE_RECONNECT_MS = 1_500;
const MAX_SSE_RECONNECT_MS = 30_000;
const SSE_REFRESH_DEBOUNCE_MS = 150;

type LiveState = "connecting" | "live" | "reconnecting" | "offline";

const LIVE_LABEL: Record<LiveState, string> = {
  connecting: "Menghubungkan...",
  live: "Live",
  reconnecting: "Menyambung ulang...",
  offline: "Offline",
};

const AUTOMATION_TRIGGERS: ReadonlyArray<{ kind: AutomationWorkflowKind; label: string }> = [
  { kind: "sop_freshness_audit", label: "Audit SOP" },
  { kind: "knowledge_consistency_sync", label: "Cek Konsistensi" },
  { kind: "periodic_triage_report_draft", label: "Draft Laporan" },
];

const COLUMN_LABEL: Record<KanbanColumn, string> = {
  backlog: "Backlog",
  in_progress: "In Progress",
  awaiting_approval: "Awaiting Approval",
  blocked_failed: "Blocked / Failed",
  done: "Done",
};

const KIND_LABEL: Record<KanbanCardKind, string> = {
  workflow_task: "Workflow",
  sop_gap: "SOP-Gap",
  approval: "Approval",
  dead_letter: "Dead-Letter",
  manual: "Manual",
};

const PRIORITY_LABEL: Record<KanbanPriority, string> = {
  low: "Rendah",
  medium: "Sedang",
  high: "Tinggi",
  urgent: "Mendesak",
};

function failureText(failure: StreamFailure): string {
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return failure.code + ": " + failure.message + suffix;
}

function priorityBadgeClass(priority: KanbanPriority): string {
  const base = adminStyles.badge ?? "";
  if (priority === "urgent") {
    return base + " " + (styles.prioUrgent ?? "");
  }
  if (priority === "high") {
    return base + " " + (styles.prioHigh ?? "");
  }
  return base;
}

function cardPriorityClass(priority: KanbanPriority): string {
  if (priority === "urgent") return styles.cardPrioUrgent ?? "";
  if (priority === "high") return styles.cardPrioHigh ?? "";
  if (priority === "medium") return styles.cardPrioMedium ?? "";
  return styles.cardPrioLow ?? "";
}

function liveBadgeClass(liveState: LiveState): string {
  const base = styles.liveBadge ?? "";
  if (liveState === "live") {
    return base + " " + (styles.liveBadgeLive ?? "");
  }
  if (liveState === "reconnecting") {
    return base + " " + (styles.liveBadgeWarn ?? "");
  }
  if (liveState === "offline") {
    return base + " " + (styles.liveBadgeOffline ?? "");
  }
  return base;
}

function columnDotClass(column: KanbanColumn): string {
  const base = styles.colDot ?? "";
  switch (column) {
    case "in_progress":
      return base + " " + (styles.colDotInProgress ?? "");
    case "awaiting_approval":
      return base + " " + (styles.colDotApproval ?? "");
    case "blocked_failed":
      return base + " " + (styles.colDotBlocked ?? "");
    case "done":
      return base + " " + (styles.colDotDone ?? "");
    default:
      return base + " " + (styles.colDotBacklog ?? "");
  }
}

function adjacentColumns(column: KanbanColumn): {
  prev: KanbanColumn | null;
  next: KanbanColumn | null;
} {
  const idx = KANBAN_COLUMNS.indexOf(column);
  return {
    prev: idx > 0 ? (KANBAN_COLUMNS[idx - 1] ?? null) : null,
    next: idx >= 0 && idx + 1 < KANBAN_COLUMNS.length ? (KANBAN_COLUMNS[idx + 1] ?? null) : null,
  };
}

export function KanbanBoardPage() {
  const [viewMode, setViewMode] = useState<"board" | "table">("board");
  const [kindFilter, setKindFilter] = useState<KanbanCardKind | "">("");
  const [priorityFilter, setPriorityFilter] = useState<KanbanPriority | "">("");
  const [searchQuery, setSearchQuery] = useState("");
  const [includeArchived, setIncludeArchived] = useState(false);
  const [cards, setCards] = useState<KanbanCardDto[]>([]);
  const [nextCursor, setNextCursor] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [mutatingId, setMutatingId] = useState<string | null>(null);
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [dragCardId, setDragCardId] = useState<string | null>(null);
  const [dropColumn, setDropColumn] = useState<KanbanColumn | null>(null);
  const [reviewNotes, setReviewNotes] = useState<Record<string, string>>({});
  const [showCreate, setShowCreate] = useState(false);
  const [newColumn, setNewColumn] = useState<KanbanColumn>("backlog");
  const [newTitle, setNewTitle] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newPriority, setNewPriority] = useState<KanbanPriority>("medium");
  const [newKind, setNewKind] = useState<KanbanCardKind>("manual");
  const [assistantOpen, setAssistantOpen] = useState(false);
  const [selectedCardId, setSelectedCardId] = useState<string | null>(null);
  const [drawerCardId, setDrawerCardId] = useState<string | null>(null);
  const [drawerSyncTick, setDrawerSyncTick] = useState(0);
  const [checklistProgressByCard, setChecklistProgressByCard] = useState<
    Record<string, ChecklistProgress>
  >({});
  const [runningAuto, setRunningAuto] = useState<AutomationWorkflowKind | null>(null);
  const [liveState, setLiveState] = useState<LiveState>("connecting");

  const generation = useRef(0);
  const mutatingRef = useRef<string | null>(null);
  const drawerCardIdRef = useRef<string | null>(null);

  useEffect(() => {
    drawerCardIdRef.current = drawerCardId;
  }, [drawerCardId]);

  const load = useCallback(
    async (options?: { silent?: boolean }) => {
      const silent = options?.silent === true;
      const reqGen = ++generation.current;
      if (!silent) {
        setLoading(true);
        setFailure(null);
      }
      try {
        const params: {
          cardKind?: KanbanCardKind;
          priority?: KanbanPriority;
          includeArchived?: boolean;
          limit: number;
        } = { limit: 150 };
        if (kindFilter !== "") {
          params.cardKind = kindFilter;
        }
        if (priorityFilter !== "") {
          params.priority = priorityFilter;
        }
        if (includeArchived) {
          params.includeArchived = true;
        }
        const page = await api.listKanbanCards(params);
        if (generation.current !== reqGen) {
          return;
        }
        setCards(page.items);
        setNextCursor(page.next_cursor);
      } catch (caught) {
        if (!silent && generation.current === reqGen) {
          setFailure(toFailure(caught));
        }
      } finally {
        if (!silent && generation.current === reqGen) {
          setLoading(false);
        }
      }
    },
    [kindFilter, priorityFilter, includeArchived],
  );

  const loadRef = useRef(load);
  useEffect(() => {
    loadRef.current = load;
  }, [load]);

  const loadMore = async () => {
    if (nextCursor === null || loading) {
      return;
    }
    const reqGen = ++generation.current;
    setLoading(true);
    setFailure(null);
    try {
      const params: {
        cardKind?: KanbanCardKind;
        priority?: KanbanPriority;
        includeArchived?: boolean;
        limit: number;
        cursor: string;
      } = { limit: 150, cursor: nextCursor };
      if (kindFilter !== "") {
        params.cardKind = kindFilter;
      }
      if (priorityFilter !== "") {
        params.priority = priorityFilter;
      }
      if (includeArchived) {
        params.includeArchived = true;
      }
      const page = await api.listKanbanCards(params);
      if (generation.current !== reqGen) {
        return;
      }
      setCards((prev) => {
        const seen = new Set(prev.map((c) => c.card_id));
        return [...prev, ...page.items.filter((c) => !seen.has(c.card_id))];
      });
      setNextCursor(page.next_cursor);
    } catch (caught) {
      if (generation.current === reqGen) {
        setFailure(toFailure(caught));
      }
    } finally {
      if (generation.current === reqGen) {
        setLoading(false);
      }
    }
  };

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    let disposed = false;
    let activeController: AbortController | null = null;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    let refreshTimer: ReturnType<typeof setTimeout> | null = null;
    let attempt = 0;

    const handleSseUpdate = (event: KanbanUpdateEvent) => {
      if (
        drawerCardIdRef.current === event.card_id &&
        (event.event_kind === "comment_added" ||
          event.event_kind === "checklist_updated" ||
          event.event_kind === "card_investigated")
      ) {
        setDrawerSyncTick((prev) => prev + 1);
      }
      if (refreshTimer !== null) {
        clearTimeout(refreshTimer);
      }
      refreshTimer = setTimeout(() => {
        refreshTimer = null;
        if (!disposed) {
          void loadRef.current({ silent: true });
        }
      }, SSE_REFRESH_DEBOUNCE_MS);
    };

    const connect = async () => {
      if (disposed) {
        return;
      }
      setLiveState(attempt === 0 ? "connecting" : "reconnecting");
      const controller = new AbortController();
      activeController = controller;
      try {
        await api.streamKanbanEvents(
          {
            onOpen: () => {
              if (disposed) {
                return;
              }
              attempt = 0;
              setLiveState("live");
            },
            onUpdate: (ev) => {
              if (!disposed) {
                handleSseUpdate(ev);
              }
            },
          },
          { signal: controller.signal },
        );
      } catch (caught) {
        if (disposed || controller.signal.aborted) {
          return;
        }
        if (caught instanceof ApiError && (caught.status === 401 || caught.status === 403)) {
          setLiveState("offline");
          return;
        }
      } finally {
        if (activeController === controller) {
          activeController = null;
        }
      }
      if (disposed) {
        return;
      }
      attempt += 1;
      const delay = Math.min(BASE_SSE_RECONNECT_MS * 2 ** (attempt - 1), MAX_SSE_RECONNECT_MS);
      setLiveState("reconnecting");
      retryTimer = setTimeout(() => {
        retryTimer = null;
        void connect();
      }, delay);
    };

    void connect();

    return () => {
      disposed = true;
      if (retryTimer !== null) {
        clearTimeout(retryTimer);
      }
      if (refreshTimer !== null) {
        clearTimeout(refreshTimer);
      }
      activeController?.abort();
      activeController = null;
    };
  }, []);

  const handleCardUpdated = useCallback((updated: KanbanCardDto) => {
    setCards((prev) => prev.map((c) => (c.card_id === updated.card_id ? updated : c)));
  }, []);

  const handleChecklistProgress = useCallback((cardId: string, progress: ChecklistProgress) => {
    setChecklistProgressByCard((prev) => ({ ...prev, [cardId]: progress }));
  }, []);

  const moveCard = async (card: KanbanCardDto, target: KanbanColumn) => {
    if (mutatingRef.current !== null || card.column_status === target) {
      return;
    }
    mutatingRef.current = card.card_id;
    setMutatingId(card.card_id);
    setFailure(null);
    setNotice(null);
    try {
      const note = reviewNotes[card.card_id]?.trim() ?? "";
      const updated = await api.moveKanbanCard(
        card.card_id,
        note.length > 0 ? { target_column: target, review_note: note } : { target_column: target },
      );
      setCards((prev) => prev.map((c) => (c.card_id === updated.card_id ? updated : c)));
      setNotice("Kartu dipindahkan ke " + COLUMN_LABEL[updated.column_status] + ".");
      if (card.card_kind === "approval" && card.workflow_run_id !== null) {
        await load();
      }
    } catch (caught) {
      if (
        caught instanceof ApiError &&
        (caught.code === "REVIEW_CONFLICT" || caught.code === "KANBAN_CARD_NOT_FOUND")
      ) {
        await load();
      }
      setFailure(toFailure(caught));
    } finally {
      mutatingRef.current = null;
      setMutatingId(null);
    }
  };

  const archiveCard = async (card: KanbanCardDto) => {
    if (mutatingRef.current !== null) {
      return;
    }
    mutatingRef.current = card.card_id;
    setMutatingId(card.card_id);
    setFailure(null);
    setNotice(null);
    try {
      await api.archiveKanbanCard(card.card_id);
      setCards((prev) => prev.filter((c) => c.card_id !== card.card_id));
      if (drawerCardId === card.card_id && !includeArchived) {
        setDrawerCardId(null);
      }
      setNotice("Kartu diarsipkan.");
    } catch (caught) {
      if (caught instanceof ApiError && caught.code === "KANBAN_CARD_NOT_FOUND") {
        await load();
      }
      setFailure(toFailure(caught));
    } finally {
      mutatingRef.current = null;
      setMutatingId(null);
    }
  };

  const handleCreate = async (event: FormEvent) => {
    event.preventDefault();
    if (mutatingRef.current !== null || newTitle.trim().length === 0) {
      return;
    }
    mutatingRef.current = "create";
    setMutatingId("create");
    setFailure(null);
    setNotice(null);
    try {
      const created = await api.createKanbanCard({
        title: newTitle.trim(),
        description: newDesc.trim(),
        priority: newPriority,
        card_kind: newKind,
        column_status: newColumn,
      });
      const matchesFilters =
        (kindFilter === "" || created.card_kind === kindFilter) &&
        (priorityFilter === "" || created.priority === priorityFilter);
      if (matchesFilters) {
        setCards((prev) => [created, ...prev]);
      }
      setNewTitle("");
      setNewDesc("");
      setShowCreate(false);
      setNotice(
        matchesFilters
          ? "Kartu Kanban berhasil dibuat."
          : "Kartu Kanban dibuat (tidak ditampilkan karena filter aktif).",
      );
    } catch (caught) {
      setFailure(toFailure(caught));
    } finally {
      mutatingRef.current = null;
      setMutatingId(null);
    }
  };

  const handleDrop = (column: KanbanColumn, event: DragEvent) => {
    event.preventDefault();
    setDropColumn(null);
    const id = event.dataTransfer.getData("text/plain") || dragCardId;
    setDragCardId(null);
    if (!id) {
      return;
    }
    const found = cards.find((c) => c.card_id === id);
    if (found) {
      void moveCard(found, column);
    }
  };

  const handleTriggerAutomation = async (kind: AutomationWorkflowKind, label: string) => {
    if (runningAuto !== null) {
      return;
    }
    setRunningAuto(kind);
    setFailure(null);
    setNotice(null);
    try {
      const result = await api.triggerAutomationRun(kind);
      setNotice("Otomasi " + label + " dipicu (status: " + result.run.status + ").");
      await load();
    } catch (caught) {
      setFailure(toFailure(caught));
    } finally {
      setRunningAuto(null);
    }
  };

  const handleInvestigateCard = async (card: KanbanCardDto): Promise<StreamFailure | null> => {
    if (mutatingRef.current !== null) {
      return null;
    }
    mutatingRef.current = card.card_id;
    setMutatingId(card.card_id);
    setFailure(null);
    setNotice(null);
    try {
      const res = await api.investigateKanbanCard(card.card_id);
      setCards((prev) => prev.map((c) => (c.card_id === res.card.card_id ? res.card : c)));
      setNotice(
        "Investigasi AI selesai (" +
          String(res.citation_count) +
          " sitasi SOP); kartu dipindahkan ke " +
          COLUMN_LABEL[res.card.column_status] +
          ".",
      );
      return null;
    } catch (caught) {
      const err = toFailure(caught);
      setFailure(err);
      return err;
    } finally {
      mutatingRef.current = null;
      setMutatingId(null);
    }
  };

  const normalizedQuery = searchQuery.trim().toLowerCase();
  const visibleCards =
    normalizedQuery.length === 0
      ? cards
      : cards.filter(
          (c) =>
            c.title.toLowerCase().includes(normalizedQuery) ||
            c.description.toLowerCase().includes(normalizedQuery) ||
            c.labels.some((lbl) => lbl.toLowerCase().includes(normalizedQuery)),
        );

  const openAssistantForCard = (card: KanbanCardDto) => {
    setSelectedCardId(card.card_id);
    setAssistantOpen(true);
  };

  const selectedCard =
    selectedCardId === null ? null : (cards.find((c) => c.card_id === selectedCardId) ?? null);
  const drawerCard =
    drawerCardId === null ? null : (cards.find((c) => c.card_id === drawerCardId) ?? null);

  return (
    <section className={adminStyles.page}>
      <div className={styles.headerRow}>
        <AdminPageHeader
          group="Automation"
          groupTo="/admin/board"
          title="Papan Kanban"
          description="Workspace operasi dan otomasi (advisory-only) untuk melacak tindak lanjut."
          titleBadge={
            <span
              className={liveBadgeClass(liveState)}
              role="status"
              aria-label={"Status sinkronisasi papan: " + LIVE_LABEL[liveState]}
            >
              <span className={styles.liveDot} aria-hidden="true" />
              {LIVE_LABEL[liveState]}
            </span>
          }
        />
        <div className={styles.viewToggle}>
          <button
            type="button"
            className={viewMode === "board" ? styles.viewTabActive : adminStyles.button}
            aria-pressed={viewMode === "board"}
            onClick={() => setViewMode("board")}
          >
            Papan Kanban
          </button>
          <button
            type="button"
            className={viewMode === "table" ? styles.viewTabActive : adminStyles.button}
            aria-pressed={viewMode === "table"}
            onClick={() => setViewMode("table")}
          >
            Tabel
          </button>
          <button
            type="button"
            className={adminStyles.buttonPrimary}
            onClick={() => {
              setNewColumn("backlog");
              setShowCreate((prev) => !prev);
            }}
          >
            {showCreate ? "Tutup Form" : "+ Kartu Baru"}
          </button>
          <button
            type="button"
            className={assistantOpen ? styles.viewTabActive : adminStyles.button}
            aria-pressed={assistantOpen}
            onClick={() => setAssistantOpen((prev) => !prev)}
          >
            {assistantOpen ? "Tutup Panel AI" : "Panel AI"}
          </button>
        </div>
      </div>

      <div className={styles.automationBar} role="region" aria-label="Pemicu Cepat Otomasi">
        <span className={styles.automationLabel}>Otomasi Cepat:</span>
        <div className={styles.automationActions}>
          {AUTOMATION_TRIGGERS.map((item) => (
            <button
              key={item.kind}
              type="button"
              className={styles.autoTriggerButton}
              disabled={runningAuto !== null}
              onClick={() => void handleTriggerAutomation(item.kind, item.label)}
            >
              {runningAuto === item.kind ? "Menjalankan..." : "▶ " + item.label}
            </button>
          ))}
        </div>
      </div>

      <div className={adminStyles.filters}>
        <div className={adminStyles.field}>
          <label htmlFor="kanban-kind-filter">Jenis Kartu</label>
          <select
            id="kanban-kind-filter"
            className={adminStyles.select}
            value={kindFilter}
            onChange={(e) => setKindFilter(e.target.value as KanbanCardKind | "")}
          >
            <option value="">Semua jenis</option>
            {KANBAN_CARD_KINDS.map((kind) => (
              <option key={kind} value={kind}>
                {KIND_LABEL[kind]}
              </option>
            ))}
          </select>
        </div>

        <div className={adminStyles.field}>
          <label htmlFor="kanban-priority-filter">Prioritas</label>
          <select
            id="kanban-priority-filter"
            className={adminStyles.select}
            value={priorityFilter}
            onChange={(e) => setPriorityFilter(e.target.value as KanbanPriority | "")}
          >
            <option value="">Semua prioritas</option>
            {KANBAN_PRIORITIES.map((prio) => (
              <option key={prio} value={prio}>
                {PRIORITY_LABEL[prio]}
              </option>
            ))}
          </select>
        </div>

        <div className={adminStyles.field}>
          <label htmlFor="kanban-search-filter">Cari Kartu</label>
          <input
            id="kanban-search-filter"
            type="search"
            className={adminStyles.input}
            placeholder="Judul, deskripsi, atau label..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
        </div>

        <label className={adminStyles.field} htmlFor="kanban-archived-filter">
          <span>Arsip</span>
          <input
            id="kanban-archived-filter"
            type="checkbox"
            checked={includeArchived}
            onChange={(e) => setIncludeArchived(e.target.checked)}
          />
        </label>

        <button
          type="button"
          className={adminStyles.button}
          disabled={loading}
          onClick={() => void load()}
        >
          {loading ? "Memuat..." : "Muat Ulang"}
        </button>
      </div>

      {showCreate ? (
        <form className={styles.createForm} onSubmit={(e) => void handleCreate(e)}>
          <div className={adminStyles.field}>
            <label htmlFor="kanban-new-title">Judul Kartu</label>
            <input
              id="kanban-new-title"
              type="text"
              required
              maxLength={200}
              className={adminStyles.input}
              value={newTitle}
              onChange={(e) => setNewTitle(e.target.value)}
            />
          </div>
          <div className={adminStyles.field}>
            <label htmlFor="kanban-new-desc">Deskripsi</label>
            <input
              id="kanban-new-desc"
              type="text"
              maxLength={4000}
              className={adminStyles.input}
              value={newDesc}
              onChange={(e) => setNewDesc(e.target.value)}
            />
          </div>
          <div className={adminStyles.field}>
            <label htmlFor="kanban-new-kind">Jenis</label>
            <select
              id="kanban-new-kind"
              className={adminStyles.select}
              value={newKind}
              onChange={(e) => setNewKind(e.target.value as KanbanCardKind)}
            >
              {KANBAN_CARD_KINDS.filter(
                (kind) => kind !== "approval" && kind !== "dead_letter",
              ).map((kind) => (
                <option key={kind} value={kind}>
                  {KIND_LABEL[kind]}
                </option>
              ))}
            </select>
          </div>
          <div className={adminStyles.field}>
            <label htmlFor="kanban-new-priority">Prioritas Kartu</label>
            <select
              id="kanban-new-priority"
              className={adminStyles.select}
              value={newPriority}
              onChange={(e) => setNewPriority(e.target.value as KanbanPriority)}
            >
              {KANBAN_PRIORITIES.map((prio) => (
                <option key={prio} value={prio}>
                  {PRIORITY_LABEL[prio]}
                </option>
              ))}
            </select>
          </div>
          <div className={adminStyles.actions}>
            <button
              type="submit"
              className={adminStyles.buttonPrimary}
              disabled={mutatingId !== null || newTitle.trim().length === 0}
            >
              Simpan Kartu
            </button>
          </div>
        </form>
      ) : null}

      {notice !== null ? (
        <div role="status" className={adminStyles.banner + " " + adminStyles.bannerOk}>
          {notice}
        </div>
      ) : null}
      {failure !== null ? (
        <div role="alert" className={adminStyles.banner + " " + adminStyles.bannerError}>
          {failureText(failure)}
        </div>
      ) : null}

      <div
        className={
          assistantOpen ? styles.splitWorkspace + " " + styles.splitWithAssistant : styles.splitWorkspace
        }
      >
        <div className={styles.boardPane}>
          {viewMode === "board" ? (
            <div className={styles.board} role="region" aria-label="Kolom Papan Kanban">
              {KANBAN_COLUMNS.map((column) => {
                const colCards = visibleCards
                  .filter((c) => c.column_status === column)
                  .sort((a, b) => a.position - b.position || b.updated_at.localeCompare(a.updated_at));
                const wipExceeded =
                  column === "in_progress" && colCards.length > IN_PROGRESS_WIP_LIMIT;
                const colClass = [
                  styles.column,
                  dropColumn === column ? styles.columnDropActive : "",
                  wipExceeded ? styles.columnWipWarn : "",
                ]
                  .filter(Boolean)
                  .join(" ");
                return (
                  <div
                    key={column}
                    className={colClass}
                    data-column={column}
                    onDragOver={(e) => {
                      e.preventDefault();
                      setDropColumn(column);
                    }}
                    onDragLeave={() => setDropColumn(null)}
                    onDrop={(e) => handleDrop(column, e)}
                  >
                    <div className={styles.columnHeader}>
                      <div className={styles.columnTitleRow}>
                        <span className={columnDotClass(column)} aria-hidden="true" />
                        <h2 className={styles.columnTitle}>{COLUMN_LABEL[column]}</h2>
                        <span className={styles.countBadge}>{colCards.length}</span>
                        {wipExceeded ? (
                          <span
                            className={styles.wipWarnBadge}
                            role="status"
                            aria-label={
                              "Peringatan batas WIP: " +
                              String(colCards.length) +
                              " kartu melebihi batas " +
                              String(IN_PROGRESS_WIP_LIMIT)
                            }
                          >
                            WIP &gt; {IN_PROGRESS_WIP_LIMIT}
                          </span>
                        ) : null}
                      </div>
                      <button
                        type="button"
                        className={styles.colQuickAdd}
                        aria-label={"Tambah kartu di " + COLUMN_LABEL[column]}
                        onClick={() => {
                          setNewColumn(column);
                          setShowCreate(true);
                        }}
                      >
                        +
                      </button>
                    </div>
                    {colCards.length === 0 ? (
                      <p className={styles.emptyCol}>Belum ada kartu.</p>
                    ) : (
                      colCards.map((card) => {
                        const isWorkflowApproval =
                          card.card_kind === "approval" &&
                          card.column_status === "awaiting_approval" &&
                          card.workflow_run_id !== null;
                        const { prev, next } = adjacentColumns(card.column_status);
                        const isSelected = selectedCardId === card.card_id && assistantOpen;
                        const overdue = isCardOverdue(card);
                        const clProgress = checklistProgressByCard[card.card_id];
                        const cardClassName = [
                          styles.card,
                          cardPriorityClass(card.priority),
                          isSelected ? styles.cardSelected : "",
                        ]
                          .filter(Boolean)
                          .join(" ");
                        return (
                          <article
                            key={card.card_id}
                            className={cardClassName}
                            draggable={mutatingId === null && card.archived_at === null}
                            onDragStart={(e) => {
                              e.dataTransfer.setData("text/plain", card.card_id);
                              setDragCardId(card.card_id);
                            }}
                            onDragEnd={() => {
                              setDragCardId(null);
                              setDropColumn(null);
                            }}
                          >
                            <div className={styles.cardTopRow}>
                              <h3 className={styles.cardTitle}>
                                <button
                                  type="button"
                                  className={styles.cardTitleButton}
                                  onClick={() => setDrawerCardId(card.card_id)}
                                >
                                  {card.title}
                                </button>
                              </h3>
                              <button
                                type="button"
                                className={
                                  card.chat_session_id !== null
                                    ? (styles.askAiButton ?? "") + " " + (styles.askAiActive ?? "")
                                    : styles.askAiButton
                                }
                                aria-label={"Tanya AI untuk " + card.title}
                                onClick={() => openAssistantForCard(card)}
                              >
                                Tanya AI
                              </button>
                            </div>
                            {card.description.length > 0 ? (
                              <p className={styles.cardDesc}>{card.description}</p>
                            ) : null}
                            <div className={styles.metaRow}>
                              <span className={adminStyles.badge}>{KIND_LABEL[card.card_kind]}</span>
                              <span className={priorityBadgeClass(card.priority)}>
                                {PRIORITY_LABEL[card.priority]}
                              </span>
                              {overdue && card.due_at !== null ? (
                                <span className={styles.dueOverdue}>
                                  Terlambat · {formatShortTimestamp(card.due_at)}
                                </span>
                              ) : card.due_at !== null ? (
                                <span className={styles.dueBadge}>
                                  Tenggat · {formatShortTimestamp(card.due_at)}
                                </span>
                              ) : null}
                              {clProgress !== undefined && clProgress.total > 0 ? (
                                <span
                                  className={
                                    clProgress.done === clProgress.total
                                      ? styles.checklistDoneBadge
                                      : styles.checklistBadge
                                  }
                                  aria-label={
                                    "Checklist " +
                                    String(clProgress.done) +
                                    " dari " +
                                    String(clProgress.total) +
                                    " selesai"
                                  }
                                >
                                  ✓ {clProgress.done}/{clProgress.total}
                                </span>
                              ) : null}
                            </div>
                            {card.labels.length > 0 ? (
                              <div className={styles.labelRow} aria-label="Label kartu">
                                {card.labels.map((label) => (
                                  <span key={label} className={styles.labelChip}>
                                    #{label}
                                  </span>
                                ))}
                              </div>
                            ) : null}
                            {isWorkflowApproval ? (
                              <input
                                type="text"
                                className={styles.reviewInput}
                                aria-label={"Catatan review untuk " + card.title}
                                placeholder="Catatan persetujuan (opsional)"
                                value={reviewNotes[card.card_id] ?? ""}
                                onChange={(e) =>
                                  setReviewNotes((m) => ({ ...m, [card.card_id]: e.target.value }))
                                }
                              />
                            ) : null}
                            <div className={styles.cardActions}>
                              {isWorkflowApproval ? (
                                <>
                                  <button
                                    type="button"
                                    className={adminStyles.buttonPrimary}
                                    disabled={mutatingId !== null}
                                    aria-label={"Setujui & Lanjutkan: " + card.title}
                                    onClick={() => void moveCard(card, "done")}
                                  >
                                    Setujui &amp; Lanjutkan
                                  </button>
                                  <button
                                    type="button"
                                    className={adminStyles.button}
                                    disabled={mutatingId !== null}
                                    aria-label={"Tolak " + card.title}
                                    onClick={() => void moveCard(card, "blocked_failed")}
                                  >
                                    Tolak
                                  </button>
                                </>
                              ) : card.archived_at === null ? (
                                <>
                                  {prev !== null ? (
                                    <button
                                      type="button"
                                      className={adminStyles.button}
                                      disabled={mutatingId !== null}
                                      aria-label={
                                        "Pindah ke " + COLUMN_LABEL[prev] + " untuk " + card.title
                                      }
                                      onClick={() => void moveCard(card, prev)}
                                    >
                                      ← {COLUMN_LABEL[prev]}
                                    </button>
                                  ) : null}
                                  {next !== null ? (
                                    <button
                                      type="button"
                                      className={adminStyles.button}
                                      disabled={mutatingId !== null}
                                      aria-label={
                                        "Pindah ke " + COLUMN_LABEL[next] + " untuk " + card.title
                                      }
                                      onClick={() => void moveCard(card, next)}
                                    >
                                      {COLUMN_LABEL[next]} →
                                    </button>
                                  ) : null}
                                </>
                              ) : null}
                              <button
                                type="button"
                                className={adminStyles.button}
                                aria-label={"Detail " + card.title}
                                onClick={() => setDrawerCardId(card.card_id)}
                              >
                                Detail
                              </button>
                              {!isWorkflowApproval && card.archived_at === null ? (
                                <button
                                  type="button"
                                  className={adminStyles.button}
                                  disabled={mutatingId !== null}
                                  aria-label={"Investigasi AI untuk " + card.title}
                                  onClick={() => void handleInvestigateCard(card)}
                                >
                                  Investigasi AI
                                </button>
                              ) : null}
                              {card.archived_at === null ? (
                                <button
                                  type="button"
                                  className={adminStyles.button}
                                  disabled={mutatingId !== null}
                                  aria-label={"Arsipkan " + card.title}
                                  onClick={() => void archiveCard(card)}
                                >
                                  Arsipkan
                                </button>
                              ) : (
                                <span className={adminStyles.badge}>Diarsipkan</span>
                              )}
                            </div>
                          </article>
                        );
                      })
                    )}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className={adminStyles.tableWrap}>
              <table className={adminStyles.table}>
                <thead>
                  <tr>
                    <th scope="col">Judul</th>
                    <th scope="col">Kolom</th>
                    <th scope="col">Jenis</th>
                    <th scope="col">Prioritas</th>
                    <th scope="col">Label &amp; Tenggat</th>
                    <th scope="col">Aksi</th>
                  </tr>
                </thead>
                <tbody>
                  {!loading && visibleCards.length === 0 ? (
                    <tr>
                      <td colSpan={6}>Belum ada kartu Kanban.</td>
                    </tr>
                  ) : (
                    visibleCards.map((card) => {
                      const isWorkflowApproval =
                        card.card_kind === "approval" &&
                        card.column_status === "awaiting_approval" &&
                        card.workflow_run_id !== null;
                      const { next } = adjacentColumns(card.column_status);
                      const overdue = isCardOverdue(card);
                      return (
                        <tr key={card.card_id}>
                          <td>
                            <button
                              type="button"
                              className={styles.cardTitleButton}
                              onClick={() => setDrawerCardId(card.card_id)}
                            >
                              {card.title}
                            </button>
                          </td>
                          <td>{COLUMN_LABEL[card.column_status]}</td>
                          <td>{KIND_LABEL[card.card_kind]}</td>
                          <td>{PRIORITY_LABEL[card.priority]}</td>
                          <td>
                            <div className={styles.metaRow}>
                              {card.labels.map((label) => (
                                <span key={label} className={styles.labelChip}>
                                  #{label}
                                </span>
                              ))}
                              {overdue && card.due_at !== null ? (
                                <span className={styles.dueOverdue}>
                                  Terlambat · {formatShortTimestamp(card.due_at)}
                                </span>
                              ) : card.due_at !== null ? (
                                <span className={styles.dueBadge}>
                                  {formatShortTimestamp(card.due_at)}
                                </span>
                              ) : null}
                            </div>
                          </td>
                          <td>
                            <div className={adminStyles.actions}>
                              {isWorkflowApproval ? (
                                <button
                                  type="button"
                                  className={adminStyles.buttonPrimary}
                                  disabled={mutatingId !== null}
                                  aria-label={"Setujui & Lanjutkan: " + card.title}
                                  onClick={() => void moveCard(card, "done")}
                                >
                                  Setujui &amp; Lanjutkan
                                </button>
                              ) : next !== null ? (
                                <button
                                  type="button"
                                  className={adminStyles.button}
                                  disabled={mutatingId !== null}
                                  aria-label={
                                    "Pindah ke " + COLUMN_LABEL[next] + " untuk " + card.title
                                  }
                                  onClick={() => void moveCard(card, next)}
                                >
                                  {COLUMN_LABEL[next]} →
                                </button>
                              ) : null}
                              <button
                                type="button"
                                className={adminStyles.button}
                                aria-label={"Detail " + card.title}
                                onClick={() => setDrawerCardId(card.card_id)}
                              >
                                Detail
                              </button>
                              {!isWorkflowApproval && card.archived_at === null ? (
                                <button
                                  type="button"
                                  className={adminStyles.button}
                                  disabled={mutatingId !== null}
                                  aria-label={"Investigasi AI untuk " + card.title}
                                  onClick={() => void handleInvestigateCard(card)}
                                >
                                  Investigasi AI
                                </button>
                              ) : null}
                              {card.archived_at === null ? (
                                <button
                                  type="button"
                                  className={adminStyles.button}
                                  disabled={mutatingId !== null}
                                  aria-label={"Arsipkan " + card.title}
                                  onClick={() => void archiveCard(card)}
                                >
                                  Arsipkan
                                </button>
                              ) : (
                                <span className={adminStyles.badge}>Diarsipkan</span>
                              )}
                            </div>
                          </td>
                        </tr>
                      );
                    })
                  )}
                </tbody>
              </table>
            </div>
          )}
          {nextCursor !== null ? (
            <div className={adminStyles.actions}>
              <button
                type="button"
                className={adminStyles.button}
                disabled={loading}
                onClick={() => void loadMore()}
              >
                Muat Lebih Banyak Kartu
              </button>
            </div>
          ) : null}
        </div>
        {assistantOpen ? (
          <BoardAssistantPane
            selectedCard={selectedCard}
            onCardCreated={() => {
              setNotice("Kartu dibuat di Backlog. Checklist tersimpan dalam deskripsi.");
              void load({ silent: true });
            }}
            onClearCard={() => setSelectedCardId(null)}
            onClose={() => setAssistantOpen(false)}
            onCardUpdated={handleCardUpdated}
          />
        ) : null}
      </div>

      {drawerCard !== null ? (
        <KanbanCardDrawer
          key={drawerCard.card_id}
          card={drawerCard}
          columnLabel={COLUMN_LABEL[drawerCard.column_status]}
          kindLabel={KIND_LABEL[drawerCard.card_kind]}
          syncTick={drawerSyncTick}
          mutating={mutatingId !== null}
          onClose={() => setDrawerCardId(null)}
          onCardUpdated={handleCardUpdated}
          onInvestigate={handleInvestigateCard}
          onOpenAssistant={openAssistantForCard}
          onChecklistProgress={handleChecklistProgress}
        />
      ) : null}
    </section>
  );
}
