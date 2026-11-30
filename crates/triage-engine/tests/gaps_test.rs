use chrono::{Duration, Utc};
use sop_core::SopSegment;
use triage_engine::error::TriageErrorCode;
use triage_engine::{GapFilter, GapRepository, GapStatus, InMemoryGapRepository, PageCursor};
use uuid::Uuid;

fn hash(seed: u8) -> String {
    format!("{:02x}", seed).repeat(32)
}

#[tokio::test]
async fn upsert_is_idempotent_and_counts_occurrences() {
    let repo = InMemoryGapRepository::new();
    let now = Utc::now();
    let first = repo
        .upsert_gap(
            SopSegment::Ebis,
            &hash(0xab),
            "cara restart OHS",
            Some(Uuid::new_v4()),
            now,
        )
        .await
        .expect("first gap");
    assert_eq!(first.occurrence_count, 1);
    assert_eq!(first.status, GapStatus::Open);

    let second = repo
        .upsert_gap(
            SopSegment::Ebis,
            &hash(0xab),
            "cara restart OHS ebis",
            None,
            now + Duration::seconds(5),
        )
        .await
        .expect("second gap");
    assert_eq!(second.gap_id, first.gap_id);
    assert_eq!(second.occurrence_count, 2);
    assert_eq!(second.query_text, "cara restart OHS ebis");
    assert_eq!(second.created_at, first.created_at);
    assert!(second.updated_at > first.updated_at);

    // The same hash in another segment is a different gap.
    let other_segment = repo
        .upsert_gap(
            SopSegment::Retail,
            &hash(0xab),
            "cara restart OHS",
            None,
            now,
        )
        .await
        .expect("segment scoped gap");
    assert_ne!(other_segment.gap_id, first.gap_id);
    assert_eq!(repo.all().await.len(), 2);
}

#[tokio::test]
async fn invalid_hashes_and_texts_are_rejected() {
    let repo = InMemoryGapRepository::new();
    let now = Utc::now();
    for (query_hash, query_text) in [
        ("short".to_string(), "cara restart".to_string()),
        ("AB".repeat(32).to_uppercase(), "cara restart".to_string()),
        (hash(0x11), "   ".to_string()),
        (hash(0x11), " padded query ".to_string()),
    ] {
        let error = repo
            .upsert_gap(SopSegment::General, &query_hash, &query_text, None, now)
            .await
            .expect_err("invalid gap must be rejected");
        assert_eq!(error.code, TriageErrorCode::InvalidArgument, "{query_text}");
    }
}

#[tokio::test]
async fn filters_and_status_transitions_work() {
    let repo = InMemoryGapRepository::new();
    let now = Utc::now();
    let ebis = repo
        .upsert_gap(SopSegment::Ebis, &hash(0x01), "gap ebis", None, now)
        .await
        .expect("gap");
    repo.upsert_gap(SopSegment::Wibs, &hash(0x02), "gap wibs", None, now)
        .await
        .expect("gap");

    let by_segment = repo
        .list(
            &GapFilter {
                status: None,
                segment: Some(SopSegment::Ebis),
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(by_segment.items.len(), 1);
    assert_eq!(by_segment.items[0].gap_id, ebis.gap_id);

    assert!(repo
        .set_status(ebis.gap_id, GapStatus::Triaged, now + Duration::seconds(1))
        .await
        .expect("set status"));
    assert!(!repo
        .set_status(Uuid::new_v4(), GapStatus::Resolved, now)
        .await
        .expect("unknown gap returns false"));

    let triaged = repo
        .list(
            &GapFilter {
                status: Some(GapStatus::Triaged),
                segment: None,
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(triaged.items.len(), 1);
    assert_eq!(triaged.items[0].status, GapStatus::Triaged);

    let open = repo
        .list(
            &GapFilter {
                status: Some(GapStatus::Open),
                segment: None,
            },
            10,
            None,
        )
        .await
        .expect("list");
    assert_eq!(open.items.len(), 1);
}

#[tokio::test]
async fn pagination_walks_every_gap_once() {
    let repo = InMemoryGapRepository::new();
    let now = Utc::now();
    for index in 0..5u8 {
        repo.upsert_gap(
            SopSegment::General,
            &hash(index),
            &format!("gap {index}"),
            None,
            now + Duration::seconds(index as i64),
        )
        .await
        .expect("gap");
    }

    let mut seen = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    loop {
        let page = repo
            .list(&GapFilter::default(), 2, cursor.clone())
            .await
            .expect("page");
        seen.extend(page.items.iter().map(|gap| gap.gap_id));
        match page.next_cursor {
            Some(raw) => cursor = Some(PageCursor::decode(&raw).expect("cursor")),
            None => break,
        }
        assert!(seen.len() <= 5, "pagination must terminate");
    }
    assert_eq!(seen.len(), 5);
    let unique: std::collections::BTreeSet<_> = seen.iter().collect();
    assert_eq!(unique.len(), 5, "no gap may repeat across pages");
}

#[test]
fn gap_status_wire_strings_round_trip() {
    for status in [
        GapStatus::Open,
        GapStatus::Triaged,
        GapStatus::Resolved,
        GapStatus::Dismissed,
    ] {
        assert_eq!(
            GapStatus::parse(status.as_str()).expect("round trip"),
            status
        );
    }
    assert_eq!(
        GapStatus::parse("unknown")
            .expect_err("unknown status")
            .code,
        TriageErrorCode::Internal
    );
}

#[tokio::test]
async fn gap_cursor_requires_a_uuid_id() {
    let repo = InMemoryGapRepository::new();
    let bogus = PageCursor {
        timestamp_micros: Utc::now().timestamp_micros(),
        id: "not-a-uuid".to_string(),
    };
    let error = repo
        .list(&GapFilter::default(), 5, Some(bogus))
        .await
        .expect_err("bad cursor must be rejected");
    assert_eq!(error.code, TriageErrorCode::InvalidArgument);
}
