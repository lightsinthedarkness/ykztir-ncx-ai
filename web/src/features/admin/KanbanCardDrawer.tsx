import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { Link, useInRouterContext } from "react-router-dom";
import { SafeMarkdown } from "../../components/SafeMarkdown";
import { api } from "../../lib/api/client";
import { KANBAN_PRIORITIES } from "../../lib/api/wire";
import type {
  KanbanCardDto,
  KanbanChecklistItemDto,
  KanbanCommentAuthorKind,
  KanbanCommentDto,
  KanbanPriority,
} from "../../lib/api/types";
import { isTopModal, pushModal, trapTab } from "../../lib/modal-stack";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import {
  MAX_KANBAN_CHECKLIST_ITEMS,
  MAX_KANBAN_LABELS,
  dateTimeLocalToIso,
  formatShortTimestamp,
  isCardOverdue,
  isoToDateTimeLocal,
  validateKanbanLabel,
} from "./KanbanCardUtils";
import type { ChecklistProgress } from "./KanbanCardUtils";
import adminStyles from "./admin.module.css";
import styles from "./KanbanCardDrawer.module.css";

const PRIORITY_LABEL: Record<KanbanPriority, string> = {
  low: "Rendah",
  medium: "Sedang",
  high: "Tinggi",
  urgent: "Mendesak",
};

const AUTHOR_LABEL: Record<KanbanCommentAuthorKind, string> = {
  human: "Admin",
  ai: "AI",
  system: "Sistem",
};

function authorBadgeClass(kind: KanbanCommentAuthorKind): string {
  const base = styles.authorBadge ?? "";
  if (kind === "ai") {
    return base + " " + (styles.authorAi ?? "");
  }
  if (kind === "system") {
    return base + " " + (styles.authorSystem ?? "");
  }
  return base + " " + (styles.authorHuman ?? "");
}

function SafeNavLink({
  to,
  className,
  children,
}: {
  to: string;
  className: string | undefined;
  children: ReactNode;
}) {
  const inRouter = useInRouterContext();
  if (inRouter) {
    return (
      <Link to={to} className={className}>
        {children}
      </Link>
    );
  }
  return (
    <a href={"/app" + to} className={className}>
      {children}
    </a>
  );
}

export interface KanbanCardDrawerProps {
  card: KanbanCardDto;
  columnLabel: string;
  kindLabel: string;
  syncTick: number;
  mutating: boolean;
  onClose: () => void;
  onCardUpdated: (card: KanbanCardDto) => void;
  onInvestigate: (card: KanbanCardDto) => Promise<StreamFailure | null>;
  onOpenAssistant: (card: KanbanCardDto) => void;
  onChecklistProgress: (cardId: string, progress: ChecklistProgress) => void;
}

export function KanbanCardDrawer({
  card,
  columnLabel,
  kindLabel,
  syncTick,
  mutating,
  onClose,
  onCardUpdated,
  onInvestigate,
  onOpenAssistant,
  onChecklistProgress,
}: KanbanCardDrawerProps) {
  const [title, setTitle] = useState(card.title);
  const [description, setDescription] = useState(card.description);
  const [priority, setPriority] = useState<KanbanPriority>(card.priority);
  const [labels, setLabels] = useState<string[]>(card.labels);
  const [labelDraft, setLabelDraft] = useState("");
  const [labelError, setLabelError] = useState<string | null>(null);
  const [dueLocal, setDueLocal] = useState(() => isoToDateTimeLocal(card.due_at));

  const [saving, setSaving] = useState(false);
  const [investigating, setInvestigating] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [failure, setFailure] = useState<StreamFailure | null>(null);

  const [checklist, setChecklist] = useState<KanbanChecklistItemDto[]>([]);
  const [checklistLoading, setChecklistLoading] = useState(false);
  const [checklistDraft, setChecklistDraft] = useState("");
  const [checklistBusy, setChecklistBusy] = useState(false);

  const [comments, setComments] = useState<KanbanCommentDto[]>([]);
  const [commentsLoading, setCommentsLoading] = useState(false);
  const [commentDraft, setCommentDraft] = useState("");
  const [commentBusy, setCommentBusy] = useState(false);

  const dialogRef = useRef<HTMLDivElement>(null);
  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const onCloseRef = useRef(onClose);
  const onChecklistProgressRef = useRef(onChecklistProgress);
  const loadGenRef = useRef(0);
  const loadedChecklistCardRef = useRef<string | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      loadGenRef.current += 1;
    };
  }, []);

  const runIfMounted = useCallback((fn: () => void) => {
    if (mountedRef.current) {
      fn();
    }
  }, []);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    onChecklistProgressRef.current = onChecklistProgress;
  }, [onChecklistProgress]);

  const cardSyncKey = card.card_id + ":" + card.updated_at;
  const lastSyncedKeyRef = useRef(cardSyncKey);

  useEffect(() => {
    if (lastSyncedKeyRef.current === cardSyncKey) {
      return;
    }
    lastSyncedKeyRef.current = cardSyncKey;
    setTitle(card.title);
    setDescription(card.description);
    setPriority(card.priority);
    setLabels(card.labels);
    setDueLocal(isoToDateTimeLocal(card.due_at));
    setLabelError(null);
  }, [cardSyncKey, card]);

  useEffect(() => {
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeBtnRef.current?.focus();
    const modal = pushModal();
    const onKey = (event: KeyboardEvent) => {
      if (!isTopModal(modal.id)) {
        return;
      }
      if (event.key === "Escape") {
        event.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (event.key === "Tab") {
        trapTab(event, dialogRef.current);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      modal.release();
      previouslyFocused?.focus();
    };
  }, []);

  useEffect(() => {
    if (loadedChecklistCardRef.current !== card.card_id) {
      return;
    }
    const done = checklist.filter((item) => item.done).length;
    onChecklistProgressRef.current(card.card_id, { done, total: checklist.length });
  }, [card.card_id, checklist]);

  const loadCollaboration = useCallback(async (cardId: string) => {
    const reqGen = ++loadGenRef.current;
    setChecklistLoading(true);
    setCommentsLoading(true);
    try {
      const [clRes, cmRes] = await Promise.all([
        api.listKanbanChecklist(cardId),
        api.listKanbanComments(cardId),
      ]);
      if (loadGenRef.current !== reqGen) {
        return;
      }
      loadedChecklistCardRef.current = cardId;
      setChecklist(clRes.items);
      setComments(cmRes.items);
    } catch (caught) {
      if (loadGenRef.current === reqGen) {
        setFailure(toFailure(caught));
      }
    } finally {
      if (loadGenRef.current === reqGen) {
        setChecklistLoading(false);
        setCommentsLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    void loadCollaboration(card.card_id);
  }, [card.card_id, syncTick, loadCollaboration]);

  const isArchived = card.archived_at !== null;
  const overdue = isCardOverdue(card);
  const doneCount = checklist.filter((item) => item.done).length;
  const hasResources =
    card.workflow_run_id !== null ||
    card.linked_gap_id !== null ||
    card.linked_job_id !== null ||
    card.chat_session_id !== null;

  const addLabel = () => {
    const result = validateKanbanLabel(labelDraft, labels);
    if (!result.ok) {
      setLabelError(result.error);
      return;
    }
    setLabels((prev) => [...prev, result.value]);
    setLabelDraft("");
    setLabelError(null);
  };

  const handleLabelKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      addLabel();
    }
  };

  const removeLabel = (target: string) => {
    setLabels((prev) => prev.filter((item) => item !== target));
    setLabelError(null);
  };

  const handleSaveDetails = async (event: FormEvent) => {
    event.preventDefault();
    if (isArchived || saving || title.trim().length === 0) {
      return;
    }
    setSaving(true);
    setFailure(null);
    setNotice(null);
    try {
      const updated = await api.updateKanbanCard(card.card_id, {
        title: title.trim(),
        description: description.trim(),
        priority,
        labels,
        due_at: dateTimeLocalToIso(dueLocal),
      });
      runIfMounted(() => {
        onCardUpdated(updated);
        setNotice("Detail kartu disimpan.");
      });
    } catch (caught) {
      runIfMounted(() => setFailure(toFailure(caught)));
    } finally {
      runIfMounted(() => setSaving(false));
    }
  };

  const handleAddChecklist = async (event: FormEvent) => {
    event.preventDefault();
    const text = checklistDraft.trim();
    if (
      isArchived ||
      checklistBusy ||
      text.length === 0 ||
      checklist.length >= MAX_KANBAN_CHECKLIST_ITEMS
    ) {
      return;
    }
    setChecklistBusy(true);
    setFailure(null);
    try {
      const created = await api.createKanbanChecklistItem(card.card_id, { text });
      runIfMounted(() => {
        loadedChecklistCardRef.current = card.card_id;
        setChecklist((prev) => [...prev, created]);
        setChecklistDraft("");
      });
    } catch (caught) {
      runIfMounted(() => setFailure(toFailure(caught)));
    } finally {
      runIfMounted(() => setChecklistBusy(false));
    }
  };

  const handleToggleChecklist = async (item: KanbanChecklistItemDto) => {
    if (isArchived || checklistBusy) {
      return;
    }
    setChecklistBusy(true);
    setFailure(null);
    try {
      const updated = await api.updateKanbanChecklistItem(card.card_id, item.item_id, {
        done: !item.done,
      });
      runIfMounted(() => {
        loadedChecklistCardRef.current = card.card_id;
        setChecklist((prev) =>
          prev.map((entry) => (entry.item_id === updated.item_id ? updated : entry)),
        );
      });
    } catch (caught) {
      runIfMounted(() => setFailure(toFailure(caught)));
    } finally {
      runIfMounted(() => setChecklistBusy(false));
    }
  };

  const handleDeleteChecklist = async (item: KanbanChecklistItemDto) => {
    if (isArchived || checklistBusy) {
      return;
    }
    setChecklistBusy(true);
    setFailure(null);
    try {
      await api.deleteKanbanChecklistItem(card.card_id, item.item_id);
      runIfMounted(() => {
        loadedChecklistCardRef.current = card.card_id;
        setChecklist((prev) => prev.filter((entry) => entry.item_id !== item.item_id));
      });
    } catch (caught) {
      runIfMounted(() => setFailure(toFailure(caught)));
    } finally {
      runIfMounted(() => setChecklistBusy(false));
    }
  };

  const handleAddComment = async (event: FormEvent) => {
    event.preventDefault();
    const body = commentDraft.trim();
    if (isArchived || commentBusy || body.length === 0) {
      return;
    }
    setCommentBusy(true);
    setFailure(null);
    try {
      const created = await api.createKanbanComment(card.card_id, { body });
      runIfMounted(() => {
        setComments((prev) => [...prev, created]);
        setCommentDraft("");
      });
    } catch (caught) {
      runIfMounted(() => setFailure(toFailure(caught)));
    } finally {
      runIfMounted(() => setCommentBusy(false));
    }
  };

  const handleDrawerInvestigate = async () => {
    if (isArchived || investigating || mutating) {
      return;
    }
    setInvestigating(true);
    setFailure(null);
    try {
      const err = await onInvestigate(card);
      if (!mountedRef.current) {
        return;
      }
      if (err !== null) {
        setFailure(err);
        return;
      }
      await loadCollaboration(card.card_id);
    } finally {
      runIfMounted(() => setInvestigating(false));
    }
  };

  const handleOpenAi = () => {
    onOpenAssistant(card);
    onClose();
  };

  return (
    <div
      className={styles.backdrop}
      role="presentation"
      onClick={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby="kanban-drawer-title"
        className={styles.drawer}
      >
        <div className={styles.header}>
          <div className={styles.headerMeta}>
            <div className={styles.badgeRow}>
              <span className={adminStyles.badge}>{columnLabel}</span>
              <span className={adminStyles.badge}>{kindLabel}</span>
              {overdue && card.due_at !== null ? (
                <span className={styles.overdueBadge}>
                  Terlambat · {formatShortTimestamp(card.due_at)}
                </span>
              ) : card.due_at !== null ? (
                <span className={styles.dueBadge}>
                  Tenggat · {formatShortTimestamp(card.due_at)}
                </span>
              ) : null}
              {isArchived ? <span className={adminStyles.badge}>Diarsipkan</span> : null}
            </div>
            <h2 id="kanban-drawer-title" className={styles.title}>
              {card.title}
            </h2>
          </div>
          <button
            ref={closeBtnRef}
            type="button"
            className={adminStyles.button}
            aria-label="Tutup detail kartu"
            onClick={onClose}
          >
            Tutup
          </button>
        </div>

        <div className={styles.body}>
          <div className={styles.quickActions}>
            <button
              type="button"
              className={adminStyles.buttonPrimary}
              disabled={isArchived || mutating || investigating}
              onClick={() => void handleDrawerInvestigate()}
            >
              {investigating ? "Menginvestigasi..." : "Investigasi AI"}
            </button>
            <button type="button" className={adminStyles.button} onClick={handleOpenAi}>
              Buka Asisten AI
            </button>
          </div>

          {notice !== null ? (
            <div role="status" className={adminStyles.banner + " " + adminStyles.bannerOk}>
              {notice}
            </div>
          ) : null}
          {failure !== null ? (
            <div role="alert" className={adminStyles.banner + " " + adminStyles.bannerError}>
              {failure.code}: {failure.message}
            </div>
          ) : null}

          {hasResources ? (
            <section className={styles.section} aria-label="Tautan Terkait">
              <h3 className={styles.sectionTitle}>Tautan Terkait</h3>
              <ul className={styles.resourceList}>
                {card.workflow_run_id !== null ? (
                  <li>
                    <SafeNavLink to="/admin/workflows" className={styles.resourceLink}>
                      <span>Workflow Run</span>
                      <code className={adminStyles.mono}>{card.workflow_run_id} →</code>
                    </SafeNavLink>
                  </li>
                ) : null}
                {card.linked_gap_id !== null ? (
                  <li>
                    <SafeNavLink to="/admin/gaps" className={styles.resourceLink}>
                      <span>SOP-Gap</span>
                      <code className={adminStyles.mono}>{card.linked_gap_id} →</code>
                    </SafeNavLink>
                  </li>
                ) : null}
                {card.linked_job_id !== null ? (
                  <li>
                    <SafeNavLink to="/admin/jobs" className={styles.resourceLink}>
                      <span>Durable Job</span>
                      <code className={adminStyles.mono}>{card.linked_job_id} →</code>
                    </SafeNavLink>
                  </li>
                ) : null}
                {card.chat_session_id !== null ? (
                  <li className={styles.resourceStatic}>
                    <span>Sesi Asisten AI Tersimpan</span>
                    <code className={adminStyles.mono}>{card.chat_session_id}</code>
                  </li>
                ) : null}
              </ul>
            </section>
          ) : null}

          <form
            className={styles.section}
            aria-label="Edit detail kartu"
            onSubmit={(event) => void handleSaveDetails(event)}
          >
            <h3 className={styles.sectionTitle}>Detail Kartu</h3>
            <div className={adminStyles.field}>
              <label htmlFor="kanban-drawer-title-input">Judul</label>
              <input
                id="kanban-drawer-title-input"
                type="text"
                required
                maxLength={200}
                disabled={isArchived || saving}
                className={adminStyles.input}
                value={title}
                onChange={(event) => setTitle(event.target.value)}
              />
            </div>

            <div className={adminStyles.field}>
              <label htmlFor="kanban-drawer-desc-input">Deskripsi</label>
              <textarea
                id="kanban-drawer-desc-input"
                rows={4}
                maxLength={4000}
                disabled={isArchived || saving}
                className={adminStyles.input}
                value={description}
                onChange={(event) => setDescription(event.target.value)}
              />
            </div>

            <div className={styles.gridTwo}>
              <div className={adminStyles.field}>
                <label htmlFor="kanban-drawer-priority-select">Prioritas</label>
                <select
                  id="kanban-drawer-priority-select"
                  disabled={isArchived || saving}
                  className={adminStyles.select}
                  value={priority}
                  onChange={(event) => setPriority(event.target.value as KanbanPriority)}
                >
                  {KANBAN_PRIORITIES.map((prio) => (
                    <option key={prio} value={prio}>
                      {PRIORITY_LABEL[prio]}
                    </option>
                  ))}
                </select>
              </div>

              <div className={adminStyles.field}>
                <label htmlFor="kanban-drawer-due-input">Tenggat Waktu</label>
                <div className={styles.dueRow}>
                  <input
                    id="kanban-drawer-due-input"
                    type="datetime-local"
                    disabled={isArchived || saving}
                    className={adminStyles.input + " " + (styles.dueInput ?? "")}
                    value={dueLocal}
                    onChange={(event) => setDueLocal(event.target.value)}
                  />
                  {dueLocal.length > 0 && !isArchived ? (
                    <button
                      type="button"
                      className={adminStyles.button}
                      disabled={saving}
                      onClick={() => setDueLocal("")}
                    >
                      Hapus Tenggat
                    </button>
                  ) : null}
                </div>
              </div>
            </div>

            <div className={adminStyles.field}>
              <label htmlFor="kanban-drawer-label-input">
                Label ({labels.length}/{MAX_KANBAN_LABELS})
              </label>
              {labels.length > 0 ? (
                <ul className={styles.chipList} aria-label="Label kartu">
                  {labels.map((label) => (
                    <li key={label} className={styles.chip}>
                      <span>#{label}</span>
                      {!isArchived ? (
                        <button
                          type="button"
                          className={styles.chipRemove}
                          disabled={saving}
                          aria-label={"Hapus label " + label}
                          onClick={() => removeLabel(label)}
                        >
                          ×
                        </button>
                      ) : null}
                    </li>
                  ))}
                </ul>
              ) : null}
              <div className={styles.labelAddRow}>
                <input
                  id="kanban-drawer-label-input"
                  type="text"
                  maxLength={32}
                  disabled={isArchived || saving || labels.length >= MAX_KANBAN_LABELS}
                  className={adminStyles.input + " " + (styles.labelInput ?? "")}
                  placeholder="mis. auto-triage, ebis-vip"
                  value={labelDraft}
                  onChange={(event) => {
                    setLabelDraft(event.target.value);
                    if (labelError !== null) {
                      setLabelError(null);
                    }
                  }}
                  onKeyDown={handleLabelKeyDown}
                />
                <button
                  type="button"
                  className={adminStyles.button}
                  disabled={isArchived || saving || labels.length >= MAX_KANBAN_LABELS}
                  onClick={addLabel}
                >
                  Tambah Label
                </button>
              </div>
              {labelError !== null ? (
                <p role="alert" className={styles.validationError}>
                  {labelError}
                </p>
              ) : null}
            </div>

            <div className={adminStyles.actions}>
              <button
                type="submit"
                className={adminStyles.buttonPrimary}
                disabled={isArchived || saving || title.trim().length === 0}
              >
                {saving ? "Menyimpan..." : "Simpan Perubahan"}
              </button>
            </div>
          </form>

          <section className={styles.section} aria-label="Checklist Kartu">
            <div className={styles.sectionHeader}>
              <h3 className={styles.sectionTitle}>Checklist</h3>
              <span className={adminStyles.badge}>
                {doneCount}/{checklist.length} selesai
              </span>
            </div>
            {checklist.length > 0 ? (
              <progress
                className={styles.progressBar}
                value={doneCount}
                max={checklist.length}
                aria-label={"Progres checklist " + String(doneCount) + " dari " + String(checklist.length)}
              />
            ) : null}
            {checklistLoading ? (
              <p className={styles.emptyText}>Memuat checklist...</p>
            ) : checklist.length === 0 ? (
              <p className={styles.emptyText}>Belum ada item checklist.</p>
            ) : (
              <ul className={styles.checklist}>
                {checklist.map((item) => (
                  <li key={item.item_id} className={styles.checkItem}>
                    <label className={styles.checkLabel}>
                      <input
                        type="checkbox"
                        className={styles.checkBox}
                        checked={item.done}
                        disabled={isArchived || checklistBusy}
                        onChange={() => void handleToggleChecklist(item)}
                      />
                      <span className={item.done ? styles.checkTextDone : styles.checkText}>
                        {item.text}
                      </span>
                    </label>
                    {!isArchived ? (
                      <button
                        type="button"
                        className={styles.deleteButton}
                        disabled={checklistBusy}
                        aria-label={"Hapus item checklist " + item.text}
                        onClick={() => void handleDeleteChecklist(item)}
                      >
                        Hapus
                      </button>
                    ) : null}
                  </li>
                ))}
              </ul>
            )}

            {!isArchived ? (
              <form
                className={styles.inlineForm}
                onSubmit={(event) => void handleAddChecklist(event)}
              >
                <label htmlFor="kanban-checklist-input" className="sr-only">
                  Item checklist baru
                </label>
                <input
                  id="kanban-checklist-input"
                  type="text"
                  maxLength={300}
                  disabled={checklistBusy || checklist.length >= MAX_KANBAN_CHECKLIST_ITEMS}
                  className={adminStyles.input + " " + (styles.inlineInput ?? "")}
                  placeholder="Tambah item checklist..."
                  value={checklistDraft}
                  onChange={(event) => setChecklistDraft(event.target.value)}
                />
                <button
                  type="submit"
                  className={adminStyles.button}
                  disabled={
                    checklistBusy ||
                    checklistDraft.trim().length === 0 ||
                    checklist.length >= MAX_KANBAN_CHECKLIST_ITEMS
                  }
                >
                  Tambah Item
                </button>
              </form>
            ) : null}
          </section>

          <section className={styles.section} aria-label="Komentar dan Aktivitas">
            <div className={styles.sectionHeader}>
              <h3 className={styles.sectionTitle}>Komentar &amp; Aktivitas</h3>
              <span className={adminStyles.badge}>{comments.length}</span>
            </div>
            {commentsLoading ? (
              <p className={styles.emptyText}>Memuat komentar...</p>
            ) : comments.length === 0 ? (
              <p className={styles.emptyText}>Belum ada komentar atau catatan aktivitas.</p>
            ) : (
              <ol className={styles.timeline} aria-label="Linimasa komentar dan aktivitas">
                {comments.map((comment) => (
                  <li key={comment.comment_id} className={styles.commentCard}>
                    <div className={styles.commentMeta}>
                      <span className={authorBadgeClass(comment.author_kind)}>
                        {AUTHOR_LABEL[comment.author_kind]}
                      </span>
                      <time className={styles.commentTime} dateTime={comment.created_at}>
                        {formatShortTimestamp(comment.created_at)}
                      </time>
                    </div>
                    {comment.author_kind === "ai" ? (
                      <SafeMarkdown markdown={comment.body} />
                    ) : (
                      <p className={styles.commentBody}>{comment.body}</p>
                    )}
                  </li>
                ))}
              </ol>
            )}

            {!isArchived ? (
              <form
                className={styles.commentForm}
                onSubmit={(event) => void handleAddComment(event)}
              >
                <label htmlFor="kanban-comment-input">Tambah Komentar</label>
                <textarea
                  id="kanban-comment-input"
                  rows={3}
                  maxLength={2000}
                  disabled={commentBusy}
                  className={adminStyles.input}
                  placeholder="Tulis catatan verifikasi atau tindak lanjut..."
                  value={commentDraft}
                  onChange={(event) => setCommentDraft(event.target.value)}
                />
                <div className={adminStyles.actions}>
                  <button
                    type="submit"
                    className={adminStyles.buttonPrimary}
                    disabled={commentBusy || commentDraft.trim().length === 0}
                  >
                    {commentBusy ? "Mengirim..." : "Kirim Komentar"}
                  </button>
                </div>
              </form>
            ) : null}
          </section>
        </div>
      </div>
    </div>
  );
}
