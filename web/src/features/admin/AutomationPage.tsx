import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../lib/api/client";
import { APPROVAL_STATUSES } from "../../lib/api/wire";
import { ApiError } from "../../lib/api/types";
import type {
  ApprovalStatus,
  AssetReviewDecision,
  AutomationApprovalDto,
  AutomationRunDto,
  AutomationWorkflowKind,
  MemoryHealthReportDto,
  SkillProposalDto,
  TemporalEpisodeDto,
} from "../../lib/api/types";
import { AdminPageHeader } from "./AdminPageHeader";
import { SafeMarkdown } from "../../components/SafeMarkdown";
import type { StreamFailure } from "../triage/types";
import { toFailure } from "../triage/useTriageSession";
import adminStyles from "./admin.module.css";
import styles from "./AutomationPage.module.css";

const WORKFLOW_LABEL: Record<AutomationWorkflowKind, string> = {
  sop_freshness_audit: "Audit Kesegaran SOP",
  knowledge_consistency_sync: "Cek Konsistensi PG/Qdrant",
  periodic_triage_report_draft: "Draft Laporan Periodik",
};

const APPROVAL_LABEL: Record<ApprovalStatus, string> = {
  pending: "Menunggu Review",
  approved: "Disetujui",
  rejected: "Ditolak",
};

function failureText(failure: StreamFailure): string {
  const suffix =
    failure.requestId === undefined ? "" : " (ID permintaan: " + failure.requestId + ")";
  return failure.code + ": " + failure.message + suffix;
}

export function AutomationPage() {
  const [approvalFilter, setApprovalFilter] = useState<ApprovalStatus>("pending");
  const [runs, setRuns] = useState<AutomationRunDto[]>([]);
  const [approvals, setApprovals] = useState<AutomationApprovalDto[]>([]);
  const [proposals, setProposals] = useState<SkillProposalDto[]>([]);
  const [memoryHealth, setMemoryHealth] = useState<MemoryHealthReportDto | null>(null);
  const [episodes, setEpisodes] = useState<TemporalEpisodeDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [runningWorkflow, setRunningWorkflow] = useState<AutomationWorkflowKind | null>(null);
  const [reviewingId, setReviewingId] = useState<string | null>(null);
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [failure, setFailure] = useState<StreamFailure | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const generation = useRef(0);
  const inFlightAction = useRef(false);

  const loadAll = useCallback(async () => {
    const reqGen = ++generation.current;
    setLoading(true);
    setFailure(null);
    try {
      const [runsRes, approvalsRes, proposalsRes, healthRes, episodesRes] = await Promise.all([
        api.listAutomationRuns({ limit: 10 }),
        api.listAutomationApprovals({ status: approvalFilter, limit: 15 }),
        api.listSkillProposals({ limit: 15 }),
        api.getMemoryHealth(),
        api.listMemoryEpisodes({ limit: 10 }),
      ]);
      if (generation.current !== reqGen) {
        return;
      }
      setRuns(runsRes.items);
      setApprovals(approvalsRes.items);
      setProposals(proposalsRes.items);
      setMemoryHealth(healthRes);
      setEpisodes(episodesRes.items);
    } catch (error) {
      if (generation.current === reqGen) {
        setFailure(toFailure(error));
      }
    } finally {
      if (generation.current === reqGen) {
        setLoading(false);
      }
    }
  }, [approvalFilter]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  const triggerWorkflow = async (kind: AutomationWorkflowKind) => {
    if (runningWorkflow !== null) {
      return;
    }
    setRunningWorkflow(kind);
    setFailure(null);
    setNotice(null);
    try {
      const result = await api.triggerAutomationRun(kind);
      setNotice(
        WORKFLOW_LABEL[kind] +
          " selesai (" +
          String(result.run.findings_count) +
          " temuan)." +
          (result.approval === null ? "" : " Draft masuk antrean persetujuan."),
      );
      await loadAll();
    } catch (error) {
      setFailure(toFailure(error));
    } finally {
      setRunningWorkflow(null);
    }
  };

  const decideApproval = async (approvalId: string, decision: AssetReviewDecision) => {
    if (inFlightAction.current || reviewingId !== null) {
      return;
    }
    inFlightAction.current = true;
    const reqGen = generation.current;
    setReviewingId(approvalId);
    setFailure(null);
    setNotice(null);
    try {
      const updated = await api.reviewAutomationApproval(approvalId, decision, notes[approvalId]);
      if (generation.current !== reqGen) {
        return;
      }
      setApprovals((prev) =>
        approvalFilter === "pending"
          ? prev.filter((item) => item.approval_id !== approvalId)
          : prev.map((item) => (item.approval_id === approvalId ? updated : item)),
      );
      setNotice("Draft otomasi " + APPROVAL_LABEL[updated.status].toLowerCase() + ".");
    } catch (error) {
      if (generation.current !== reqGen) {
        return;
      }
      if (error instanceof ApiError && error.code === "REVIEW_CONFLICT") {
        await loadAll();
        setFailure(toFailure(error));
      } else {
        setFailure(toFailure(error));
      }
    } finally {
      inFlightAction.current = false;
      setReviewingId(null);
    }
  };

  const decideProposal = async (proposalId: string, decision: AssetReviewDecision) => {
    if (inFlightAction.current || reviewingId !== null) {
      return;
    }
    inFlightAction.current = true;
    const reqGen = generation.current;
    setReviewingId(proposalId);
    setFailure(null);
    setNotice(null);
    try {
      const updated = await api.reviewSkillProposal(proposalId, decision, notes[proposalId]);
      if (generation.current !== reqGen) {
        return;
      }
      setProposals((prev) =>
        prev.map((item) => (item.proposal_id === proposalId ? updated : item)),
      );
      setNotice("Usulan skill " + updated.target_path + " berstatus " + updated.status + ".");
    } catch (error) {
      if (generation.current !== reqGen) {
        return;
      }
      if (error instanceof ApiError && error.code === "PROPOSAL_REVIEW_CONFLICT") {
        await loadAll();
        setFailure(toFailure(error));
      } else {
        setFailure(toFailure(error));
      }
    } finally {
      inFlightAction.current = false;
      setReviewingId(null);
    }
  };

  return (
    <div className={adminStyles.page}>
      <AdminPageHeader
        group="Automation"
        groupTo="/admin/board"
        title="Otomasi Pengetahuan, Approval Queue & Memori Bi-Temporal"
        description="Jalankan audit otomasi non-DB, tinjau draft persetujuan dan proposal skill, serta pantau memori temporal."
      />

      {failure !== null ? (
        <div role="alert" className={`${adminStyles.banner} ${adminStyles.bannerError}`}>
          {failureText(failure)}
        </div>
      ) : null}
      {notice !== null ? (
        <div role="status" className={`${adminStyles.banner} ${adminStyles.bannerOk}`}>
          {notice}
        </div>
      ) : null}

      <section className={styles.section} aria-label="Status Memori Bi-Temporal">
        <h2 className={styles.sectionTitle}>Memori Bi-Temporal &amp; Provenance</h2>
        {memoryHealth !== null ? (
          <div className={styles.kpiGrid}>
            <div className={styles.kpiCard}>
              <span className={styles.kpiLabel}>Backend</span>
              <span className={styles.kpiValueText}>{memoryHealth.backend}</span>
            </div>
            <div className={styles.kpiCard}>
              <span className={styles.kpiLabel}>Edge Aktif</span>
              <span className={styles.kpiValue}>
                {new Intl.NumberFormat("id-ID").format(memoryHealth.active_edges)}
              </span>
            </div>
            <div className={styles.kpiCard}>
              <span className={styles.kpiLabel}>Edge Terinvalidasi</span>
              <span className={styles.kpiValue}>
                {new Intl.NumberFormat("id-ID").format(memoryHealth.invalidated_edges)}
              </span>
            </div>
            <div className={styles.kpiCard}>
              <span className={styles.kpiLabel}>Total Episode</span>
              <span className={styles.kpiValue}>
                {new Intl.NumberFormat("id-ID").format(memoryHealth.total_episodes)}
              </span>
            </div>
            <div className={styles.kpiCard}>
              <span className={styles.kpiLabel}>Graphiti Sidecar</span>
              <span className={styles.kpiValueText}>
                {memoryHealth.sidecar_configured
                  ? memoryHealth.sidecar_reachable
                    ? "Aktif"
                    : "Fallback PG"
                  : "Offline PG"}
              </span>
            </div>
          </div>
        ) : null}
      </section>

      <section className={styles.section} aria-label="Otomasi Pengetahuan Non-DB">
        <h2 className={styles.sectionTitle}>Otomasi Pengetahuan Non-DB</h2>
        <div className={styles.actionRow}>
          {(Object.keys(WORKFLOW_LABEL) as AutomationWorkflowKind[]).map((kind) => (
            <button
              key={kind}
              type="button"
              className={adminStyles.button}
              disabled={runningWorkflow !== null}
              onClick={() => void triggerWorkflow(kind)}
            >
              {runningWorkflow === kind ? "Menjalankan..." : "Jalankan " + WORKFLOW_LABEL[kind]}
            </button>
          ))}
          <button
            type="button"
            className={adminStyles.button}
            disabled={loading}
            onClick={() => void loadAll()}
          >
            {loading ? "Memuat..." : "Muat Ulang"}
          </button>
        </div>

        {/* eslint-disable jsx-a11y/no-noninteractive-tabindex -- scrollable table wrapper must be keyboard-reachable (axe scrollable-region-focusable) */}
        <div
          className={adminStyles.tableWrap}
          tabIndex={0}
          role="region"
          aria-label="Tabel riwayat otomasi non-DB (dapat digulir)"
        >
          <table className={adminStyles.table}>
            <thead>
              <tr>
                <th scope="col">Workflow</th>
                <th scope="col">Pemicu</th>
                <th scope="col">Status</th>
                <th scope="col">Dipindai / Temuan</th>
                <th scope="col">Ringkasan</th>
              </tr>
            </thead>
            <tbody>
              {runs.length === 0 ? (
                <tr>
                  <td colSpan={5}>Belum ada riwayat otomasi.</td>
                </tr>
              ) : (
                runs.map((run) => (
                  <tr key={run.run_id}>
                    <td>{WORKFLOW_LABEL[run.workflow_kind]}</td>
                    <td className={adminStyles.mono}>{run.trigger_source}</td>
                    <td>{run.status}</td>
                    <td>
                      {run.items_scanned} / {run.findings_count}
                    </td>
                    <td>{run.summary}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
        {/* eslint-enable jsx-a11y/no-noninteractive-tabindex */}
      </section>

      <section className={styles.section} aria-label="Antrean Persetujuan Otomasi">
        <div className={styles.cardHeader}>
          <h2 className={styles.sectionTitle}>Antrean Persetujuan Draft Otomasi</h2>
          <div className={adminStyles.field}>
            <label htmlFor="approval-status-filter">Filter status</label>
            <select
              id="approval-status-filter"
              className={adminStyles.select}
              value={approvalFilter}
              onChange={(event) => setApprovalFilter(event.target.value as ApprovalStatus)}
            >
              {APPROVAL_STATUSES.map((st) => (
                <option key={st} value={st}>
                  {APPROVAL_LABEL[st]}
                </option>
              ))}
            </select>
          </div>
        </div>

        {approvals.length === 0 ? (
          <p>Tidak ada draft otomasi pada status ini.</p>
        ) : (
          <div className={styles.cardList}>
            {approvals.map((item) => (
              <article key={item.approval_id} className={styles.card}>
                <div className={styles.cardHeader}>
                  <strong>{item.title}</strong>
                  <span className={adminStyles.mono}>
                    {WORKFLOW_LABEL[item.workflow_kind]} · {APPROVAL_LABEL[item.status]}
                  </span>
                </div>
                <div className={styles.draftBox}>
                  <SafeMarkdown markdown={item.draft_markdown} />
                </div>
                {item.status === "pending" ? (
                  <div className={styles.reviewRow}>
                    <input
                      type="text"
                      aria-label={"Catatan review " + item.title}
                      placeholder="Catatan review (opsional)"
                      className={styles.noteInput}
                      value={notes[item.approval_id] ?? ""}
                      onChange={(event) =>
                        setNotes((prev) => ({
                          ...prev,
                          [item.approval_id]: event.target.value,
                        }))
                      }
                    />
                    <button
                      type="button"
                      className={adminStyles.buttonPrimary}
                      disabled={reviewingId !== null}
                      onClick={() => void decideApproval(item.approval_id, "approved")}
                    >
                      Setujui Draft
                    </button>
                    <button
                      type="button"
                      className={adminStyles.button}
                      disabled={reviewingId !== null}
                      onClick={() => void decideApproval(item.approval_id, "rejected")}
                    >
                      Tolak Draft
                    </button>
                  </div>
                ) : item.review_note !== null ? (
                  <p>Catatan review: {item.review_note}</p>
                ) : null}
              </article>
            ))}
          </div>
        )}
      </section>

      <section className={styles.section} aria-label="Usulan Perbaikan Skill Hermes">
        <h2 className={styles.sectionTitle}>Usulan Perbaikan Skill</h2>
        {proposals.length === 0 ? (
          <p>Belum ada usulan perbaikan skill.</p>
        ) : (
          <div className={styles.cardList}>
            {proposals.map((prop) => {
              const canApprove = prop.status === "pending_approval" && prop.benchmark_passed;
              const canReject =
                prop.status === "pending_benchmark" || prop.status === "pending_approval";
              return (
                <article key={prop.proposal_id} className={styles.card}>
                  <div className={styles.cardHeader}>
                    <strong>
                      {prop.target_path} ({prop.segment})
                    </strong>
                    <span className={adminStyles.mono}>
                      {prop.branch_name} · {prop.status} · benchmark:{" "}
                      {prop.benchmark_passed ? "PASS" : "PENDING"}
                    </span>
                  </div>
                  <p>{prop.diff_summary}</p>
                  {canReject ? (
                    <div className={styles.reviewRow}>
                      <input
                        type="text"
                        aria-label={"Catatan proposal " + prop.branch_name}
                        placeholder="Catatan review skill (opsional)"
                        className={styles.noteInput}
                        value={notes[prop.proposal_id] ?? ""}
                        onChange={(event) =>
                          setNotes((prev) => ({
                            ...prev,
                            [prop.proposal_id]: event.target.value,
                          }))
                        }
                      />
                      <button
                        type="button"
                        className={adminStyles.buttonPrimary}
                        disabled={!canApprove || reviewingId !== null}
                        onClick={() => void decideProposal(prop.proposal_id, "approved")}
                      >
                        Setujui Skill
                      </button>
                      <button
                        type="button"
                        className={adminStyles.button}
                        disabled={reviewingId !== null}
                        onClick={() => void decideProposal(prop.proposal_id, "rejected")}
                      >
                        Tolak Skill
                      </button>
                    </div>
                  ) : null}
                </article>
              );
            })}
          </div>
        )}
      </section>

      <section className={styles.section} aria-label="Episode Memori Bi-Temporal Terbaru">
        <h2 className={styles.sectionTitle}>Episode Provenance Terbaru</h2>
        {/* eslint-disable jsx-a11y/no-noninteractive-tabindex -- scrollable table wrapper must be keyboard-reachable (axe scrollable-region-focusable) */}
        <div
          className={adminStyles.tableWrap}
          tabIndex={0}
          role="region"
          aria-label="Tabel episode provenance bi-temporal (dapat digulir)"
        >
          <table className={adminStyles.table}>
            <thead>
              <tr>
                <th scope="col">Jenis</th>
                <th scope="col">Segmen</th>
                <th scope="col">ACL</th>
                <th scope="col">Sumber</th>
                <th scope="col">Ringkasan</th>
              </tr>
            </thead>
            <tbody>
              {episodes.length === 0 ? (
                <tr>
                  <td colSpan={5}>Belum ada episode provenance tercatat.</td>
                </tr>
              ) : (
                episodes.map((ep) => (
                  <tr key={ep.episode_id}>
                    <td className={adminStyles.mono}>{ep.episode_kind}</td>
                    <td>{ep.segment}</td>
                    <td className={adminStyles.mono}>{ep.role_acl}</td>
                    <td className={adminStyles.mono}>{ep.source_ref}</td>
                    <td>{ep.summary}</td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
        {/* eslint-enable jsx-a11y/no-noninteractive-tabindex */}
      </section>
    </div>
  );
}
