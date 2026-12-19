//! F3.3 and F6.2 consistency scans against isolated PostgreSQL schemas.
#[path = "support/outbox_fixture.rs"]
pub mod outbox_fixture;

use chrono::Utc;
use outbox_fixture::Fixture;
use sop_memory_rag::{store::inspect_payloads, SopVectorStore};
use std::{num::NonZeroU32, sync::atomic::Ordering, time::Duration};
use triage_engine::{
    automation::service::{outbox_kinds, ConsistencySyncConfig},
    DurableJobKind as Kind, TriageErrorCode,
};
use uuid::Uuid;

#[tokio::test]
async fn pg_outbox_atomic_with_sop_and_feedback_mutations() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.sql("ALTER TABLE durable_jobs ADD CONSTRAINT injected CHECK(job_kind='outbox_feedback_invalidate')").await;
    assert!(f.register("atomic", 1).await.is_err());
    assert!(f.feedback().await.is_err());
    assert_eq!(f.count("SELECT (SELECT count(*) FROM sop_documents)+(SELECT count(*) FROM sop_assets)+(SELECT count(*) FROM sop_revision_outbox_payloads)+(SELECT count(*) FROM triage_feedback)+(SELECT count(*) FROM audit_log)+(SELECT count(*) FROM durable_jobs)+(SELECT count(*) FROM temporal_episodes)").await,0);
    f.sql("ALTER TABLE durable_jobs DROP CONSTRAINT injected")
        .await;
    // Fail at the very last write, with the payload, assets and both
    // feedback jobs already staged. The transaction must remove them all.
    f.sql("ALTER TABLE audit_log ADD CONSTRAINT injected CHECK(false)")
        .await;
    assert!(f.register("atomic", 1).await.is_err());
    assert!(f.feedback().await.is_err());
    assert_eq!(f.count("SELECT (SELECT count(*) FROM sop_documents)+(SELECT count(*) FROM sop_assets)+(SELECT count(*) FROM sop_revision_outbox_payloads)+(SELECT count(*) FROM triage_feedback)+(SELECT count(*) FROM durable_jobs)").await,0);
    f.sql("ALTER TABLE audit_log DROP CONSTRAINT injected")
        .await;
    let body = f.register("atomic", 1).await.unwrap();
    assert_eq!(body["assets_registered"], 1);
    assert_eq!(f.count("SELECT count(*) FROM sop_assets").await, 1);
    assert_eq!(f.count("SELECT count(*) FROM sop_documents d JOIN sop_revision_outbox_payloads p USING(doc_id,revision_seq) WHERE p.content_sha256=d.content_sha256 AND d.chunk_count=2").await,1);
    for key in ["points_upserted", "points_deactivated", "points_pruned"] {
        assert_eq!(body[key], 0);
    }
    assert_eq!(body["sync_status"], "queued");
    assert_eq!(body["revision_seq"], 1);
    let job = Uuid::parse_str(body["outbox_job_id"].as_str().unwrap()).unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT job_id FROM durable_jobs WHERE job_kind='outbox_sop_revision_sync'"
        )
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        job
    );
    assert_eq!(f.count("SELECT count(*) FROM sop_revision_outbox_payloads WHERE scrubbed_chunks_json::text LIKE '%fixtureSensitive%'").await,0);
    assert_eq!(
        f.archive(" atomic").await.unwrap_err().code,
        TriageErrorCode::InvalidArgument
    );
    f.sql("ALTER TABLE durable_jobs ADD CONSTRAINT injected CHECK(job_kind<>'outbox_sop_archive_sync')").await;
    assert!(f.archive("atomic").await.is_err());
    assert_eq!(
        f.count("SELECT count(*) FROM sop_documents WHERE NOT is_archived AND revision_seq=1")
            .await,
        1
    );
    assert_eq!(f.count("SELECT count(*) FROM audit_log").await, 1);
    f.sql("ALTER TABLE durable_jobs DROP CONSTRAINT injected")
        .await;
    let a = f.archive("atomic").await.unwrap();
    assert_eq!(a["archived"], true);
    assert_eq!(a["points_deactivated"], 0);
    assert_eq!(a["sync_status"], "queued");
    assert_eq!(a["revision_seq"], 2);
    assert_ne!(a["outbox_job_id"], body["outbox_job_id"]);
    f.feedback().await.unwrap();
    assert_eq!(
        f.count("SELECT count(DISTINCT job_kind) FROM durable_jobs")
            .await,
        4
    );
    assert_eq!(f.count("SELECT count(*) FROM audit_log").await, 3);
    assert_eq!(
        f.count("SELECT count(*) FROM durable_jobs WHERE priority <> 10")
            .await,
        0
    );
    assert!(f.v.points.lock().unwrap().is_empty());
    assert_eq!(f.count("SELECT count(*) FROM temporal_episodes").await, 0);
    f.close().await;
}

#[tokio::test]
async fn pg_feedback_kanban_dedupe_beyond_100_cards() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.incident().await;
    let id = f.feedback().await.unwrap();
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        0
    );
    f.sql("INSERT INTO kanban_cards(card_id,title,column_status,card_kind) SELECT gen_random_uuid(),'other','backlog','sop_gap' FROM generate_series(1,111)").await;
    f.sql("INSERT INTO kanban_cards(card_id,title,description,column_status,card_kind) SELECT gen_random_uuid(),'legacy',description,'backlog','sop_gap' FROM kanban_cards WHERE linked_feedback_id IS NOT NULL").await;
    assert_eq!(f.feedback().await.unwrap(), id);
    f.drain().await;
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>(
            "SELECT linked_feedback_id FROM kanban_cards WHERE linked_feedback_id IS NOT NULL"
        )
        .fetch_one(&f.pool)
        .await
        .unwrap(),
        id
    );
    assert_eq!(
        f.count("SELECT count(*) FROM kanban_cards WHERE card_kind='sop_gap'")
            .await,
        113
    );
    f.close().await;
}

#[tokio::test]
async fn pg_sop_lifecycle_v1_v2_archive_transient_failure_recovery() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    f.register("life", 1).await.unwrap();
    assert!(!outbox_kinds(false, false).contains(&Kind::OutboxSopArchiveSync));
    assert!(!outbox_kinds(false, false).contains(&Kind::OutboxSopRevisionSync));
    assert!(outbox_kinds(false, true).contains(&Kind::OutboxSopArchiveSync));
    assert!(f
        .state
        .jobs
        .claim_next("version-only", &outbox_kinds(false, true), 60, Utc::now())
        .await
        .unwrap()
        .is_none());
    let j = f.claim().await;
    let mut malformed = j.clone();
    malformed
        .payload
        .as_object_mut()
        .unwrap()
        .remove("doc_version");
    assert_eq!(
        f.apply(&malformed).await.unwrap_err().code,
        TriageErrorCode::InvalidArgument
    );
    f.v.fail.store(true, Ordering::SeqCst);
    assert!(f.apply(&j).await.is_err());
    f.sql("ALTER TABLE temporal_episodes ADD CONSTRAINT injected CHECK(false)")
        .await;
    assert!(f.apply(&j).await.is_err());
    f.sql("ALTER TABLE temporal_episodes DROP CONSTRAINT injected")
        .await;
    assert!(f.apply(&j).await.unwrap());
    f.sql("UPDATE durable_jobs SET lease_expires_at=clock_timestamp() WHERE status='running'")
        .await;
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        1
    );
    assert_eq!(
        f.count("SELECT count(*) FROM automation_sync_cursors")
            .await,
        0
    );
    let clean = f
        .state
        .automation_service()
        .consistency_tick(ConsistencySyncConfig::default())
        .await
        .unwrap();
    assert!(clean.converged && !clean.truncated);
    assert_eq!(
        (
            clean.scanned_count,
            clean.drift_count,
            clean.pending_repairs
        ),
        (1, 0, 0)
    );
    for (seq, version) in [(2, 2), (3, 1), (4, 1)] {
        assert_eq!(
            f.register("life", version).await.unwrap()["revision_seq"],
            seq
        );
        f.drain().await;
        let versions = f.v.inspect_document_versions("life").await.unwrap();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, version);
        assert_eq!(versions[0].max_revision_seq, seq);
        assert_eq!(
            f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
                .await,
            1
        );
    }
    assert_eq!(f.archive("life").await.unwrap()["revision_seq"], 5);
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_edges WHERE invalid_at IS NULL")
            .await,
        0
    );
    assert!(f.v.points.lock().unwrap().is_empty());
    assert!(f.count("SELECT count(*) FROM audit_log WHERE event_type='DOCUMENT_VECTOR_SYNCED' AND payload->>'points_upserted'='2'").await>0);
    assert_eq!(f.count("SELECT count(*) FROM audit_log WHERE event_type='DOCUMENT_VECTOR_SYNCED' AND payload->>'points_deactivated'='2' AND payload->>'revision_seq'='5'").await,1);
    f.sql("UPDATE temporal_edges SET invalid_at=NULL WHERE doc_id='life' AND doc_version=2")
        .await;
    assert!(!f
        .state
        .temporal_memory
        .sop_edges_match("life", None)
        .await
        .unwrap());
    f.close().await;
}

#[tokio::test]
async fn pg_outbox_ignores_stale_v1_event_after_v2_or_archive() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    for (id, archive) in [("first", false), ("second", true)] {
        f.register(id, 1).await.unwrap();
        let first = f.claim().await;
        f.v.pause.store(true, Ordering::SeqCst);
        let concurrent = async {
            f.v.started.notified().await;
            if archive {
                f.archive(id).await.unwrap();
            } else {
                f.register(id, 2).await.unwrap();
            }
            let newer = f.claim().await;
            assert!(!f.apply(&newer).await.unwrap());
            assert_eq!(f.count("SELECT count(*) FROM durable_jobs WHERE status='queued' AND attempts=0 AND last_error_code IS NULL").await,1);
            // Model a newer acknowledgement before the delayed write returns.
            // No queued job remains to mask a missing post-write repair.
            f.sql("UPDATE durable_jobs SET status='completed',finished_at=now() WHERE status='queued'").await;
            f.v.resume.notify_one();
        };
        let (done, ()) = tokio::time::timeout(std::time::Duration::from_secs(20), async {
            tokio::join!(f.apply(&first), concurrent)
        })
        .await
        .unwrap();
        assert!(done.unwrap());
        assert_eq!(
            f.count("SELECT count(*) FROM durable_jobs WHERE status='queued'")
                .await,
            1
        );
        f.drain().await;
        assert!(f.apply(&first).await.unwrap());
        f.complete(&first).await;
        assert_eq!(
            f.v.active_version(id).await.unwrap(),
            if archive { None } else { NonZeroU32::new(2) }
        );
        assert_eq!(
            f.count(
                "SELECT count(*) FROM temporal_edges WHERE doc_version=1 AND invalid_at IS NULL"
            )
            .await,
            0
        );
    }
    f.archive("first").await.unwrap();
    let stale_archive = f.claim().await;
    assert_eq!(stale_archive.job_kind, Kind::OutboxSopArchiveSync);
    f.register("first", 3).await.unwrap();
    f.drain().await;
    assert!(f.apply(&stale_archive).await.unwrap());
    f.complete(&stale_archive).await;
    assert_eq!(
        f.v.active_version("first").await.unwrap(),
        NonZeroU32::new(3)
    );
    let memory = &f.state.temporal_memory;
    assert!(memory.sop_edges_match("first", Some(3)).await.unwrap());
    // Keep the valid v3 edge alongside a corrupt edge for the same source.
    f.sql("INSERT INTO temporal_edges(edge_id,episode_id,source_entity_id,target_entity_id,relation,fact,doc_id,doc_version,segment,role_acl,valid_at)
           SELECT gen_random_uuid(),episode_id,source_entity_id,target_entity_id,relation,fact,doc_id,NULL,segment,role_acl,valid_at
           FROM temporal_edges WHERE doc_id='first' AND invalid_at IS NULL").await;
    assert!(!memory.sop_edges_match("first", Some(3)).await.unwrap());
    f.sql("UPDATE temporal_edges SET doc_version=2 WHERE doc_id='first' AND doc_version IS NULL")
        .await;
    assert!(!memory.sop_edges_match("first", Some(3)).await.unwrap());
    f.close().await;
}

#[tokio::test]
async fn pg_consistency_sync_scans_over_200_with_dual_active_and_hash_parity() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let cfg = ConsistencySyncConfig {
        page_size: 50,
        max_pages_per_tick: 2,
        ..Default::default()
    };
    assert_eq!(cfg.tick_budget(250), 10);
    assert_eq!(cfg.tick_budget(100_000), 200);
    for id in ["dual", "swap", "missing", "legacy"] {
        f.register(id, 2).await.unwrap();
    }
    f.drain().await;
    f.sql("INSERT INTO sop_documents(doc_id,source_filename,segment,source_type,role_acl,active_version,latest_ingested_version,valid_from,is_archived) SELECT 'arch-'||lpad(i::text,3,'0'),'a','EBIS','sop','[]',1,1,now(),true FROM generate_series(1,246) i").await;
    f.sql("DELETE FROM temporal_edges WHERE doc_id='missing'")
        .await;
    f.sql("DELETE FROM temporal_entities WHERE canonical_key='sop:missing:v2'")
        .await;
    f.sql("DELETE FROM sop_revision_outbox_payloads WHERE doc_id='legacy'")
        .await;
    f.sql("UPDATE sop_documents SET content_sha256=NULL WHERE doc_id='legacy'")
        .await;
    {
        let mut points = f.v.points.lock().unwrap();
        let mut old = points["dual"][0].clone();
        old.doc_version = NonZeroU32::new(1).unwrap();
        points.get_mut("dual").unwrap().push(old.clone());
        old.doc_id = "arch-001".into();
        points.insert(old.doc_id.clone(), vec![old]);
        let swapped = points.get_mut("swap").unwrap();
        let (a, b) = swapped.split_at_mut(1);
        std::mem::swap(&mut a[0].content, &mut b[0].content);
        std::mem::swap(&mut a[0].content_sha256, &mut b[0].content_sha256);
        assert!(inspect_payloads(vec![a[0].clone(), a[0].clone()]).is_err());
    }
    f.incident().await;
    f.feedback().await.unwrap();
    f.sql("UPDATE durable_jobs SET status='completed' WHERE job_kind LIKE 'outbox_feedback_%'")
        .await;
    let tick = || async {
        f.state
            .automation_service()
            .consistency_tick(cfg)
            .await
            .unwrap()
    };
    for n in [100, 200, 250] {
        let r = tick().await;
        if n < 250 {
            assert_eq!(
                f.count("SELECT scanned_count FROM automation_sync_cursors")
                    .await,
                n as i64
            );
        }
        assert_eq!(r.scanned_count, n);
        assert!(!r.converged);
        if n == 250 {
            assert_eq!(r.drift_count, 5);
            assert_eq!(r.pending_repairs, 6);
        }
    }
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='CONSISTENCY_REPAIR_ENQUEUED'")
            .await,
        6
    );
    let visits = f.v.visited.lock().unwrap().clone();
    assert_eq!(visits.len(), 250);
    assert_eq!(
        visits
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        250
    );
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='LEGACY_HASH_BACKFILLED'")
            .await,
        1
    );
    f.drain().await;
    assert_eq!(
        f.count("SELECT count(*) FROM temporal_episodes WHERE source_ref='doc:missing:v2'")
            .await,
        1
    );
    assert_eq!(
        f.count(
            "SELECT count(*) FROM temporal_edges WHERE doc_id='missing' AND invalid_at IS NULL"
        )
        .await,
        1
    );
    assert_eq!(
        f.count("SELECT count(*) FROM kanban_cards WHERE linked_feedback_id IS NOT NULL")
            .await,
        1
    );
    assert_eq!(f.count("SELECT count(*) FROM temporal_edges e JOIN temporal_episodes ep USING(episode_id) WHERE episode_kind='incident_summary' AND e.invalid_at IS NULL").await,0);
    for n in [100, 200, 250] {
        let r = tick().await;
        assert_eq!(r.scanned_count, n);
        assert_eq!(r.converged, n == 250);
        assert_eq!(r.truncated, n != 250);
        assert_eq!(
            (r.drift_count, r.pending_repairs, r.unrepairable_drift_count),
            (0, 0, 0)
        );
    }
    f.v.points.lock().unwrap().get_mut("legacy").unwrap()[0]
        .content
        .push('!');
    let mut last = tick().await;
    for _ in 1..10 {
        if last.cap_exceeded {
            break;
        }
        last = tick().await;
    }
    assert!(last.cap_exceeded && last.truncated && !last.converged);
    assert!(last.unrepairable_drift_count > 0);
    assert_eq!(f.count("SELECT count(*) FROM automation_sync_cursors WHERE cursor_value::jsonb->>'after'='arch-100'").await,1);
    let resumed = tick().await;
    assert_eq!(resumed.scanned_count, 200);
    assert!(!resumed.converged);
    assert_eq!(f.count("SELECT count(*) FROM kanban_cards WHERE description LIKE '%LEGACY_PAYLOAD_MISSING_MANUAL_REINGEST%'").await,1);
    assert_eq!(
        f.count("SELECT count(*) FROM audit_log WHERE event_type='CONSISTENCY_SYNC_CAP_EXCEEDED'")
            .await,
        1
    );
    // The resumed suffix still contains the tampered legacy document.
    f.sql("UPDATE sop_documents SET content_sha256=NULL WHERE doc_id='legacy'")
        .await;
    let suffix = tick().await;
    assert_eq!(suffix.scanned_count, 250);
    assert_eq!(suffix.unrepairable_drift_count, 1);
    assert_eq!(
        f.count(
            "SELECT count(*) FROM sop_documents WHERE doc_id='legacy' AND content_sha256 IS NULL"
        )
        .await,
        1
    );
    f.close().await;
}

#[tokio::test]
async fn f6_consistency_sync_holds_zero_outer_pg_transaction_across_qdrant_scan_pages() {
    let Some(f) = Fixture::with_pool_size(1).await else {
        return;
    };
    f.sql("INSERT INTO sop_documents(doc_id,source_filename,segment,source_type,role_acl,active_version,latest_ingested_version,valid_from,is_archived)
        SELECT i::text,'a','EBIS','sop','[]',1,1,now(),true FROM generate_series(1,3) i").await;
    let cfg = ConsistencySyncConfig {
        page_size: 1,
        max_pages_per_tick: 3,
        ..Default::default()
    };
    let service = f.state.automation_service();
    f.v.pause_scan.store(true, Ordering::SeqCst);
    let probe = async {
        f.v.started.notified().await;
        // Even the sole pool connection must be available during the vector RPC.
        let conn = tokio::time::timeout(Duration::from_secs(3), f.pool.acquire())
            .await
            .unwrap()
            .unwrap();
        drop(conn);
        let first = cursor_snapshot(&f).await;
        let busy = service.consistency_tick(cfg).await.unwrap();
        assert!(busy.busy && busy.truncated && !busy.converged);
        assert_eq!(first, cursor_snapshot(&f).await);
        f.v.resume.notify_one();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(service.consistency_tick(cfg), probe)
    })
    .await
    .unwrap();
    let outcome = result.unwrap();
    assert!(outcome.converged && !outcome.busy);
    assert_eq!(outcome.scanned_count, 3);
    assert_eq!(
        f.count("SELECT count(*) FROM automation_sync_cursors WHERE cursor_value IS NULL")
            .await,
        1
    );
    assert_eq!(
        service
            .consistency_tick(ConsistencySyncConfig {
                lease_ttl_secs: 0,
                ..cfg
            })
            .await
            .unwrap_err()
            .code,
        TriageErrorCode::InvalidArgument
    );
    f.v.fail_scan.store(true, Ordering::SeqCst);
    assert!(service.consistency_tick(cfg).await.is_err());
    assert_eq!(f.count("SELECT count(*) FROM automation_sync_cursors WHERE cursor_value::jsonb->>'lease_token' IS NOT NULL").await,0);
    assert!(service.consistency_tick(cfg).await.unwrap().converged);
    f.close().await;
}

async fn cursor_snapshot(f: &Fixture) -> (Uuid, String, i64, i64, chrono::DateTime<Utc>) {
    sqlx::query_as("SELECT cycle_id,cursor_value,scanned_count,drift_count,updated_at FROM automation_sync_cursors")
        .fetch_one(&f.pool).await.unwrap()
}

async fn mutation_counts(f: &Fixture) -> (i64, i64, i64) {
    sqlx::query_as("SELECT (SELECT count(*) FROM durable_jobs),(SELECT count(*) FROM audit_log),(SELECT count(*) FROM kanban_cards)")
        .fetch_one(&f.pool).await.unwrap()
}

#[tokio::test]
async fn f6_consistency_sync_concurrent_workers_fence_cursor_updates_without_pool_starvation() {
    let Some(f) = Fixture::with_pool_size(3).await else {
        return;
    };
    f.register("legacy", 1).await.unwrap();
    f.drain().await;
    f.sql("DELETE FROM sop_revision_outbox_payloads").await;
    f.sql("UPDATE sop_documents SET content_sha256=NULL").await;
    f.sql("DELETE FROM temporal_edges").await;
    let baseline = mutation_counts(&f).await;
    let cfg = ConsistencySyncConfig::default();
    assert_eq!(cfg.lease_ttl_secs, 60);
    let old = f.state.automation_service();
    let destination = std::sync::Arc::new(outbox_fixture::Destination::default());
    let new = f
        .state
        .clone()
        .with_retrieval(
            std::sync::Arc::new(triage_engine::StaticRetriever::default()),
            destination.clone(),
        )
        .automation_service();
    f.v.pause_scan.store(true, Ordering::SeqCst);
    destination.pause_scan.store(true, Ordering::SeqCst);
    let takeover = async {
        f.v.started.notified().await;
        let before = cursor_snapshot(&f).await;
        assert!(new.consistency_tick(cfg).await.unwrap().busy);
        assert_eq!(cursor_snapshot(&f).await, before);
        f.sql("UPDATE automation_sync_cursors SET cursor_value=jsonb_set(cursor_value::jsonb,'{lease_expires_at}',to_jsonb(clock_timestamp()-interval '1 second'))::text").await;
        new.consistency_tick(cfg).await
    };
    let verify = async {
        destination.started.notified().await;
        let current = cursor_snapshot(&f).await;
        f.v.resume.notify_one();
        current
    };
    let check_old = async {
        let (failed, current) = tokio::join!(old.consistency_tick(cfg), verify);
        assert_eq!(failed.unwrap_err().code, TriageErrorCode::StageConflict);
        assert_eq!(cursor_snapshot(&f).await, current);
        assert_eq!(mutation_counts(&f).await, baseline);
        assert_eq!(
            f.count("SELECT count(*) FROM sop_documents WHERE content_sha256 IS NULL")
                .await,
            1
        );
        // The rightful owner's RPC failure releases only its own token.
        destination.fail_scan.store(true, Ordering::SeqCst);
        destination.resume.notify_one();
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(takeover, check_old)
    })
    .await
    .unwrap();
    assert!(result.is_err());
    assert_eq!(f.count("SELECT count(*) FROM automation_sync_cursors WHERE cursor_value::jsonb->>'lease_token' IS NOT NULL").await,0);

    // A14: the first fence succeeds. The audit lock stalls a staged hash
    // backfill until DB time passes the deadline, without a takeover.
    let (barrier, pid) = f.audit_barrier().await;
    let wait_for_expiry = async {
        f.blocked_on(pid).await;
        let snapshot = cursor_snapshot(&f).await;
        f.sql("SELECT pg_sleep(GREATEST(0,EXTRACT(epoch FROM ((cursor_value::jsonb->>'lease_expires_at')::timestamptz-clock_timestamp())))::float8) FROM automation_sync_cursors").await;
        barrier.commit().await.unwrap();
        snapshot
    };
    let (expired, snapshot) = tokio::join!(
        old.consistency_tick(ConsistencySyncConfig {
            lease_ttl_secs: 2,
            ..cfg
        }),
        wait_for_expiry
    );
    assert_eq!(expired.unwrap_err().code, TriageErrorCode::StageConflict);
    assert_eq!(snapshot, cursor_snapshot(&f).await);
    assert_eq!(mutation_counts(&f).await, baseline);
    assert_eq!(
        f.count("SELECT count(*) FROM sop_documents WHERE content_sha256 IS NULL")
            .await,
        1
    );
    let recovered = old.consistency_tick(cfg).await.unwrap();
    assert_eq!(recovered.unrepairable_drift_count, 1);
    assert_eq!(f.count("SELECT count(*) FROM kanban_cards").await, 1);
    assert_eq!(
        f.count("SELECT count(*) FROM sop_documents WHERE content_sha256 IS NULL")
            .await,
        0
    );
    f.close().await;
}
