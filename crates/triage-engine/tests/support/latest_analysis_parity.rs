use chrono::{Duration, TimeZone, Utc};
use serde_json::{json, Value};
use sop_core::SopSegment;
use uuid::Uuid;

use triage_engine::db::repositories::sessions::StoredMessage;
use triage_engine::{NewMessage, NewSession, SessionRepository, StageAdvance};

/// Mirrors the **legacy** (`1dcebcc`) `stored_analysis` gap predicate: `Uuid::parse_str` accepts
/// simple 32-hex, braced, `urn:uuid:` and canonical hyphenated UUIDs, and `Value::as_i64()`
/// rejects JSON floats (e.g. `1.0`). The new `latest_analysis_message` predicate intentionally
/// tightens both (`F52-C-03` / SPEC-F5 `D4`), so this legacy reference deliberately keeps the
/// *old* acceptance rules and the harness stays non-circular: the diverging classes are
/// asserted explicitly in section 6 of [`assert_latest_analysis_parity`] instead of through
/// [`assert_parity`].
fn legacy_latest_analysis_message(messages: &[StoredMessage]) -> Option<StoredMessage> {
    for message in messages.iter().rev() {
        if message.role != "assistant" {
            continue;
        }
        let Some(value) = message.citations.as_ref() else {
            continue;
        };
        let Some(obj) = value.as_object() else {
            continue;
        };
        let status = obj
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("matched");
        if status == "error" || status == "stale_version" {
            return Some(message.clone());
        }
        let has_hits = obj
            .get("hits")
            .and_then(Value::as_array)
            .is_some_and(|hits| !hits.is_empty());
        let has_valid_gap = obj
            .get("gap")
            .and_then(Value::as_object)
            .is_some_and(|gap| {
                let gap_id_ok = gap
                    .get("gap_id")
                    .and_then(Value::as_str)
                    .is_some_and(|raw| Uuid::parse_str(raw).is_ok());
                let segment_ok = gap
                    .get("segment")
                    .and_then(Value::as_str)
                    .is_some_and(|seg| matches!(seg, "EBIS" | "RETAIL" | "WIBS" | "GENERAL"));
                let count_ok = gap
                    .get("occurrence_count")
                    .and_then(Value::as_i64)
                    .and_then(|count| i32::try_from(count).ok())
                    .is_some();
                gap_id_ok && segment_ok && count_ok
            });
        if has_hits || has_valid_gap {
            return Some(message.clone());
        }
    }
    None
}

fn citation_hit_json(doc_id: &str, doc_version: u32, complete_fields: bool) -> Value {
    let sha = "a".repeat(64);
    if complete_fields {
        json!({
            "doc_id": doc_id,
            "chunk_id": format!("{doc_id}:c0"),
            "source_filename": format!("{doc_id}.docx"),
            "segment": "EBIS",
            "doc_version": doc_version,
            "section_heading": "Prosedur",
            "content_sha256": sha,
            "visible_evidence_sha256": "b".repeat(64),
            "truncated": false,
            "asset_ids": [format!("{doc_id}:v{doc_version}:img0")]
        })
    } else {
        json!({
            "doc_id": doc_id,
            "source_filename": format!("{doc_id}.docx"),
            "segment": "EBIS",
            "doc_version": doc_version,
            "section_heading": "Prosedur",
            "content_sha256": sha,
            "asset_ids": []
        })
    }
}

fn gap_json(gap_id: Uuid, segment: &str, occurrence_count: i32) -> Value {
    json!({
        "gap_id": gap_id,
        "segment": segment,
        "occurrence_count": occurrence_count
    })
}

fn stage_advance(stage: &str, turn_count: i32, updated_at: chrono::DateTime<Utc>) -> StageAdvance {
    StageAdvance {
        stage: stage.to_string(),
        fast_path: false,
        verdict_kind: None,
        slots: json!({ "segment": "EBIS" }),
        turn_count,
        hops: 0,
        ambiguous_confirmations: 0,
        updated_at,
    }
}

fn msg(
    message_id: Uuid,
    session_id: Uuid,
    turn_index: i32,
    role: &str,
    content: &str,
    citations: Option<Value>,
    created_at: chrono::DateTime<Utc>,
) -> NewMessage {
    NewMessage {
        message_id,
        session_id,
        turn_index,
        role: role.to_string(),
        content: content.to_string(),
        tool_name: None,
        is_error: None,
        citations,
        created_at,
    }
}

async fn assert_parity(
    repo: &dyn SessionRepository,
    session_id: Uuid,
    scenario: &str,
) -> Option<StoredMessage> {
    let actual = repo
        .latest_analysis_message(session_id)
        .await
        .expect("latest_analysis_message");
    let all = repo
        .list_messages(session_id, None)
        .await
        .expect("list_messages");
    let legacy = legacy_latest_analysis_message(&all);
    assert_eq!(
        actual, legacy,
        "latest_analysis_message diverged from legacy scan in scenario: {scenario}"
    );
    actual
}

/// Shared parity test harness exercised by both `InMemorySessionRepository` and live
/// PostgreSQL `SqlxSessionRepository` across every `stored_analysis` edge case.
///
/// Sections 1–5 use [`assert_parity`] (new `latest_analysis_message` == legacy reference
/// scan). Section 6 covers the two classes where the new predicate intentionally *tightens*
/// the legacy rules (`F52-C-03` / SPEC-F5 `D4`) and therefore asserts the documented
/// divergence directly instead of claiming parity: legacy `Uuid::parse_str` accepted
/// simple/braced/`urn:uuid:` `gap_id` forms the new canonical-hyphenated predicate rejects,
/// and a hand-crafted raw-SQL `jsonb` numeric literal in scientific notation (e.g. `1e3`)
/// would be normalised by PostgreSQL to `1000` and accepted by the SQL predicate while being
/// unreachable through the repository API (serde_json serialises `f64` floats such as `1.0`
/// or `1e3` as `1.0` / `1000.0`, which both sides reject).
pub async fn assert_latest_analysis_parity(repo: &dyn SessionRepository, user_id: Uuid) {
    // Whole-second base timestamp so PostgreSQL TIMESTAMPTZ microsecond storage matches
    // Rust DateTime<Utc> values identically.
    let base = Utc
        .with_ymd_and_hms(2026, 12, 18, 12, 0, 0)
        .single()
        .expect("valid timestamp");

    // 1. Unknown session -> None.
    assert!(assert_parity(repo, Uuid::new_v4(), "unknown session")
        .await
        .is_none());

    // 2. Empty session -> None.
    let empty_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: empty_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create empty session");
    assert!(assert_parity(repo, empty_session, "empty session")
        .await
        .is_none());

    // 3. Non-analysis messages only: non-assistant roles, citations=None, status="none",
    //    non-object JSONB, non-array hits, and malformed gap variants.
    let non_analysis_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: non_analysis_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create non-analysis session");

    let valid_hit = citation_hit_json("ebis-doc-ignored", 1, true);
    let batch_0 = [
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            0,
            "user",
            "user row with citations must be ignored",
            Some(json!({ "status": "matched", "hits": [valid_hit.clone()], "gap": null })),
            base + Duration::seconds(1),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            0,
            "tool",
            "tool row with citations must be ignored",
            Some(json!({ "status": "matched", "hits": [valid_hit.clone()], "gap": null })),
            base + Duration::seconds(2),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            0,
            "system",
            "system row with error status must be ignored",
            Some(json!({ "status": "error", "hits": [], "gap": null })),
            base + Duration::seconds(3),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            0,
            "assistant",
            "assistant row with null citations",
            None,
            base + Duration::seconds(4),
        ),
    ];
    let batch_1 = [
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            1,
            "assistant",
            "INTERVIEW none payload",
            Some(json!({ "status": "none", "hits": [], "gap": null })),
            base + Duration::seconds(5),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            1,
            "assistant",
            "non-object JSONB array",
            Some(json!(["unexpected"])),
            base + Duration::seconds(6),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            1,
            "assistant",
            "non-array hits object",
            Some(json!({ "status": "matched", "hits": { "bad": 1 }, "gap": null })),
            base + Duration::seconds(7),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            1,
            "assistant",
            "non-string status number",
            Some(json!({ "status": 42, "hits": [], "gap": null })),
            base + Duration::seconds(8),
        ),
    ];
    let batch_2 = [
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            2,
            "assistant",
            "gap invalid uuid",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": { "gap_id": "not-a-uuid", "segment": "EBIS", "occurrence_count": 1 }
            })),
            base + Duration::seconds(9),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            2,
            "assistant",
            "gap unknown segment",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": { "gap_id": Uuid::new_v4(), "segment": "UNKNOWN", "occurrence_count": 1 }
            })),
            base + Duration::seconds(10),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            2,
            "assistant",
            "gap string occurrence_count",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": { "gap_id": Uuid::new_v4(), "segment": "EBIS", "occurrence_count": "2" }
            })),
            base + Duration::seconds(11),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            2,
            "assistant",
            "gap i32 overflow occurrence_count",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": { "gap_id": Uuid::new_v4(), "segment": "EBIS", "occurrence_count": 9_999_999_999_i64 }
            })),
            base + Duration::seconds(12),
        ),
        msg(
            Uuid::new_v4(),
            non_analysis_session,
            2,
            "assistant",
            "gap float occurrence_count",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": { "gap_id": Uuid::new_v4(), "segment": "EBIS", "occurrence_count": 1.5 }
            })),
            base + Duration::seconds(13),
        ),
    ];
    let non_analysis_batches: [&[NewMessage]; 3] = [&batch_0, &batch_1, &batch_2];
    for (idx, batch) in non_analysis_batches.iter().enumerate() {
        repo.apply_turn(
            non_analysis_session,
            &stage_advance(
                "INTERVIEW",
                i32::try_from(idx + 1).expect("turn count"),
                base + Duration::seconds(15 + i64::try_from(idx).expect("idx")),
            ),
            batch,
        )
        .await
        .expect("seed non-analysis batch");
    }
    assert!(assert_parity(
        repo,
        non_analysis_session,
        "non-analysis and malformed gap rows"
    )
    .await
    .is_none());

    // 4. Full lifecycle on one session: verify-pending minimal hit -> complete hit ->
    //    omitted status hit -> VERDICT follow-ups -> valid gap -> error -> stale_version ->
    //    malformed non-empty hits.
    let session_id = Uuid::new_v4();
    repo.create(&NewSession {
        session_id,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create lifecycle session");

    // 4a. Minimal (verify-pending) hit fields.
    let minimal_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 1, base + Duration::seconds(20)),
        &[msg(
            minimal_id,
            session_id,
            0,
            "assistant",
            "minimal hit analysis",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-min", 1, false)],
                "gap": null
            })),
            base + Duration::seconds(20),
        )],
    )
    .await
    .expect("minimal hit");
    let got = assert_parity(repo, session_id, "verify-pending minimal hit")
        .await
        .expect("minimal hit row");
    assert_eq!(got.message_id, minimal_id);

    // 4b. Complete hit fields + omitted-status legacy payload + trailing VERDICT follow-ups.
    let complete_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 2, base + Duration::seconds(21)),
        &[msg(
            complete_id,
            session_id,
            1,
            "assistant",
            "complete hit analysis",
            Some(json!({
                "hits": [citation_hit_json("ebis-complete", 2, true)]
            })),
            base + Duration::seconds(21),
        )],
    )
    .await
    .expect("complete hit");
    for turn in 2..=4 {
        repo.apply_turn(
            session_id,
            &stage_advance(
                "VERDICT",
                turn + 1,
                base + Duration::seconds(20 + i64::from(turn)),
            ),
            &[
                msg(
                    Uuid::new_v4(),
                    session_id,
                    turn,
                    "user",
                    "follow-up question",
                    None,
                    base + Duration::seconds(20 + i64::from(turn)),
                ),
                msg(
                    Uuid::new_v4(),
                    session_id,
                    turn,
                    "assistant",
                    "VERDICT follow-up without new analysis",
                    if turn == 4 {
                        None
                    } else {
                        Some(json!({ "status": "none", "hits": [], "gap": null }))
                    },
                    base + Duration::seconds(20 + i64::from(turn)),
                ),
            ],
        )
        .await
        .expect("verdict follow-up");
    }
    let got = assert_parity(
        repo,
        session_id,
        "complete hit followed by verdict follow-ups",
    )
    .await
    .expect("complete hit row");
    assert_eq!(got.message_id, complete_id);

    // 4c. Valid gap (no_sop_match) followed by non-analysis turn.
    let gap_msg_id = Uuid::new_v4();
    let gap_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 6, base + Duration::seconds(30)),
        &[msg(
            gap_msg_id,
            session_id,
            5,
            "assistant",
            "no sop match recorded gap",
            Some(json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": gap_json(gap_id, "WIBS", 3)
            })),
            base + Duration::seconds(30),
        )],
    )
    .await
    .expect("gap turn");
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 7, base + Duration::seconds(31)),
        &[msg(
            Uuid::new_v4(),
            session_id,
            6,
            "assistant",
            "trailing none after gap",
            Some(json!({ "status": "none", "hits": [], "gap": null })),
            base + Duration::seconds(31),
        )],
    )
    .await
    .expect("none after gap");
    let got = assert_parity(repo, session_id, "valid gap followed by none")
        .await
        .expect("gap row");
    assert_eq!(got.message_id, gap_msg_id);

    // 4d. Error boundary followed by none, then stale_version boundary.
    let err_msg_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 8, base + Duration::seconds(32)),
        &[msg(
            err_msg_id,
            session_id,
            7,
            "assistant",
            "retrieval failed boundary",
            Some(json!({ "status": "error", "hits": [], "gap": null })),
            base + Duration::seconds(32),
        )],
    )
    .await
    .expect("error boundary");
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 9, base + Duration::seconds(33)),
        &[msg(
            Uuid::new_v4(),
            session_id,
            8,
            "assistant",
            "trailing none after error",
            Some(json!({ "status": "none", "hits": [], "gap": null })),
            base + Duration::seconds(33),
        )],
    )
    .await
    .expect("none after error");
    let got = assert_parity(repo, session_id, "error boundary followed by none")
        .await
        .expect("error row");
    assert_eq!(got.message_id, err_msg_id);

    let stale_msg_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 10, base + Duration::seconds(34)),
        &[msg(
            stale_msg_id,
            session_id,
            9,
            "assistant",
            "stale version boundary",
            Some(json!({ "status": "stale_version", "hits": [], "gap": null })),
            base + Duration::seconds(34),
        )],
    )
    .await
    .expect("stale boundary");
    let got = assert_parity(repo, session_id, "stale_version boundary")
        .await
        .expect("stale row");
    assert_eq!(got.message_id, stale_msg_id);

    // 4e. Malformed non-empty hits array must NOT be skipped (caller must fail closed).
    let malformed_hits_id = Uuid::new_v4();
    repo.apply_turn(
        session_id,
        &stage_advance("CONFIRM", 11, base + Duration::seconds(35)),
        &[msg(
            malformed_hits_id,
            session_id,
            10,
            "assistant",
            "malformed non-empty hits",
            Some(json!({ "status": "matched", "hits": [{ "broken": true }], "gap": null })),
            base + Duration::seconds(35),
        )],
    )
    .await
    .expect("malformed hits");
    let got = assert_parity(repo, session_id, "malformed non-empty hits")
        .await
        .expect("malformed hits row");
    assert_eq!(got.message_id, malformed_hits_id);

    // 5. Long 55+ message session with topic switches + same-turn created_at & message_id
    //    tie-breakers + cross-session isolation.
    let long_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: long_session,
        user_id,
        segment: Some(SopSegment::General),
        created_at: base,
    })
    .await
    .expect("create long session");

    let mut last_expected_id = Uuid::nil();
    for turn in 0..28 {
        let ts = base + Duration::seconds(100 + i64::from(turn));
        let assistant_id = Uuid::new_v4();
        let citations = match turn {
            2 => {
                last_expected_id = assistant_id;
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("topic-a", 1, true)],
                    "gap": null
                }))
            }
            10 => {
                last_expected_id = assistant_id;
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("topic-b", 2, true)],
                    "gap": null
                }))
            }
            17 => {
                last_expected_id = assistant_id;
                Some(json!({
                    "status": "no_sop_match",
                    "hits": [],
                    "gap": gap_json(Uuid::new_v4(), "RETAIL", 1)
                }))
            }
            23 => {
                last_expected_id = assistant_id;
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("topic-c", 3, true)],
                    "gap": null
                }))
            }
            _ => Some(json!({ "status": "none", "hits": [], "gap": null })),
        };
        repo.apply_turn(
            long_session,
            &stage_advance("CONFIRM", turn + 1, ts),
            &[
                msg(
                    Uuid::new_v4(),
                    long_session,
                    turn,
                    "user",
                    &format!("long session user turn {turn}"),
                    None,
                    ts,
                ),
                msg(
                    assistant_id,
                    long_session,
                    turn,
                    "assistant",
                    &format!("long session assistant turn {turn}"),
                    citations,
                    ts,
                ),
            ],
        )
        .await
        .expect("seed long turn");
    }
    // 28 * 2 = 56 messages total.
    let got = assert_parity(repo, long_session, "56-message session with topic switches")
        .await
        .expect("topic-c row");
    assert_eq!(got.message_id, last_expected_id);

    // 5a. Cross-session isolation: another session with higher turn_index must not leak.
    let other_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: other_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create other session");
    repo.apply_turn(
        other_session,
        &stage_advance("CONFIRM", 100, base + Duration::seconds(500)),
        &[msg(
            Uuid::new_v4(),
            other_session,
            99,
            "assistant",
            "other session turn 99",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("other-session-doc", 1, true)],
                "gap": null
            })),
            base + Duration::seconds(500),
        )],
    )
    .await
    .expect("seed other session");
    let got = assert_parity(repo, long_session, "cross-session isolation")
        .await
        .expect("still topic-c");
    assert_eq!(got.message_id, last_expected_id);

    // 5b. Same turn_index (28), distinct created_at (insert later timestamp FIRST, earlier SECOND).
    let later_ts_id = Uuid::new_v4();
    let earlier_ts_id = Uuid::new_v4();
    repo.apply_turn(
        long_session,
        &stage_advance("CONFIRM", 29, base + Duration::seconds(210)),
        &[
            msg(
                later_ts_id,
                long_session,
                28,
                "assistant",
                "same turn later created_at",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("same-turn-later", 1, true)],
                    "gap": null
                })),
                base + Duration::seconds(210),
            ),
            msg(
                earlier_ts_id,
                long_session,
                28,
                "assistant",
                "same turn earlier created_at",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("same-turn-earlier", 1, true)],
                    "gap": null
                })),
                base + Duration::seconds(205),
            ),
        ],
    )
    .await
    .expect("seed same-turn distinct created_at");
    let got = assert_parity(repo, long_session, "same turn_index distinct created_at")
        .await
        .expect("later created_at row");
    assert_eq!(got.message_id, later_ts_id);

    // 5c. Same turn_index (29) AND identical created_at, distinct message_id:
    //     insert high_id FIRST and low_id SECOND to prove ORDER BY message_id DESC tie-break.
    let id_a = Uuid::new_v4();
    let id_b = Uuid::new_v4();
    let (low_id, high_id) = if id_a < id_b {
        (id_a, id_b)
    } else {
        (id_b, id_a)
    };
    let tie_ts = base + Duration::seconds(300);
    repo.apply_turn(
        long_session,
        &stage_advance("CONFIRM", 30, tie_ts),
        &[
            msg(
                high_id,
                long_session,
                29,
                "assistant",
                "tie-break high message_id inserted first",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("tie-high", 1, true)],
                    "gap": null
                })),
                tie_ts,
            ),
            msg(
                low_id,
                long_session,
                29,
                "assistant",
                "tie-break low message_id inserted second",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("tie-low", 1, true)],
                    "gap": null
                })),
                tie_ts,
            ),
        ],
    )
    .await
    .expect("seed identical turn_index and created_at tie-break");
    let got = repo
        .latest_analysis_message(long_session)
        .await
        .expect("tie-break latest_analysis_message")
        .expect("tie-break row");
    assert_eq!(
        got.message_id, high_id,
        "ORDER BY turn_index DESC, created_at DESC, message_id DESC must pick higher message_id"
    );

    // 6. Documented strict-predicate tightening (`F52-C-03` / SPEC-F5 `D4`) — asserted directly
    //    instead of through `assert_parity` so the harness neither hides nor claims parity for
    //    the two classes where the new predicate intentionally rejects rows the legacy
    //    `Uuid::parse_str` / `Value::as_i64()` reference accepted.
    // 6a. Non-canonical gap_id forms (simple 32-hex, braced, urn:uuid:).
    let non_canonical_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: non_canonical_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create non-canonical gap_id session");
    let non_canonical_gap_id = Uuid::new_v4();
    let non_canonical_forms = [
        non_canonical_gap_id.simple().to_string(),
        format!("{{{non_canonical_gap_id}}}"),
        format!("urn:uuid:{non_canonical_gap_id}"),
    ];
    for (offset, gap_id_text) in non_canonical_forms.iter().enumerate() {
        let turn = i32::try_from(offset).expect("turn index");
        let ts = base + Duration::seconds(400 + i64::from(turn));
        repo.apply_turn(
            non_canonical_session,
            &stage_advance("CONFIRM", turn + 1, ts),
            &[msg(
                Uuid::new_v4(),
                non_canonical_session,
                turn,
                "assistant",
                &format!("non-canonical gap_id form {gap_id_text}"),
                Some(json!({
                    "status": "no_sop_match",
                    "hits": [],
                    "gap": {
                        "gap_id": gap_id_text,
                        "segment": "EBIS",
                        "occurrence_count": 1
                    }
                })),
                ts,
            )],
        )
        .await
        .expect("seed non-canonical gap_id row");
    }
    assert!(
        repo.latest_analysis_message(non_canonical_session)
            .await
            .expect("latest_analysis_message non-canonical gap_id")
            .is_none(),
        "tightened predicate must skip non-canonical gap_id forms (simple/braced/urn)"
    );
    let legacy_scan = legacy_latest_analysis_message(
        &repo
            .list_messages(non_canonical_session, None)
            .await
            .expect("list_messages non-canonical gap_id"),
    );
    assert_eq!(
        legacy_scan.map(|message| message.turn_index),
        Some(2),
        "legacy reference must still accept non-canonical gap_id forms (documented divergence)"
    );

    // 6b. Numeric normalisation of occurrence_count floats: serde_json serialises `1.0` and
    //     `1e3` as `1.0` / `1000.0`, PostgreSQL jsonb text preserves the `.0` suffix, so the
    //     SQL regex `^-?[0-9]+$` rejects them exactly like `Value::as_i64()` in memory. A
    //     hand-crafted raw-SQL literal `1e3` (normalised to `1000` by PostgreSQL) is the only
    //     theoretical SQL-side-only acceptance and is unreachable through the repository API.
    let float_count_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: float_count_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create float occurrence_count session");
    for (offset, count) in [1.0_f64, 1e3_f64].into_iter().enumerate() {
        let turn = i32::try_from(offset).expect("turn index");
        let ts = base + Duration::seconds(420 + i64::from(turn));
        repo.apply_turn(
            float_count_session,
            &stage_advance("CONFIRM", turn + 1, ts),
            &[msg(
                Uuid::new_v4(),
                float_count_session,
                turn,
                "assistant",
                "float occurrence_count gap",
                Some(json!({
                    "status": "no_sop_match",
                    "hits": [],
                    "gap": {
                        "gap_id": Uuid::new_v4(),
                        "segment": "EBIS",
                        "occurrence_count": count
                    }
                })),
                ts,
            )],
        )
        .await
        .expect("seed float occurrence_count row");
    }
    assert!(
        assert_parity(repo, float_count_session, "float occurrence_count rows")
            .await
            .is_none(),
        "float occurrence_count must be rejected identically by SQL and in-memory predicates"
    );

    // 6c. Clarification-only turns marked `inherited_analysis: true` must be skipped identically
    //     by both PostgreSQL and InMemory `latest_analysis_message`, while non-true values
    //     (`false`, string `"true"`, `null`) remain eligible and `error`/`stale_version` rows
    //     still act as hard boundaries even if `inherited_analysis: true` is present.
    let inherited_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: inherited_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create inherited_analysis session");
    let root_id = Uuid::new_v4();
    repo.apply_turn(
        inherited_session,
        &stage_advance("CONFIRM", 1, base + Duration::seconds(500)),
        &[msg(
            root_id,
            inherited_session,
            0,
            "assistant",
            "original analysis",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-root", 1, false)],
                "gap": null,
                "grounding_status": "unverified"
            })),
            base + Duration::seconds(500),
        )],
    )
    .await
    .expect("seed root analysis");
    for (turn, extra) in [
        (
            1,
            json!({ "inherited_analysis": true, "grounding_status": "not_evaluated" }),
        ),
        (
            2,
            json!({ "inherited_analysis": true, "analysis_unverified": true, "grounding_status": "not_evaluated" }),
        ),
    ] {
        let mut payload = json!({
            "status": "matched",
            "hits": [citation_hit_json("ebis-root", 1, false)],
            "gap": null
        });
        if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        let ts = base + Duration::seconds(500 + i64::from(turn));
        repo.apply_turn(
            inherited_session,
            &stage_advance("CONFIRM", turn + 1, ts),
            &[msg(
                Uuid::new_v4(),
                inherited_session,
                turn,
                "assistant",
                "Konfirmasi belum jelas; mohon jawab ya atau tidak.",
                Some(payload),
                ts,
            )],
        )
        .await
        .expect("seed inherited clarification");
    }
    let got_root = repo
        .latest_analysis_message(inherited_session)
        .await
        .expect("latest_analysis_message skips inherited_analysis=true")
        .expect("root analysis returned");
    assert_eq!(
        got_root.message_id, root_id,
        "inherited_analysis:true clarification rows must be skipped"
    );
    for (turn, val) in [(3, json!(false)), (4, json!("true")), (5, json!(null))] {
        let expected_id = Uuid::new_v4();
        let ts = base + Duration::seconds(500 + i64::from(turn));
        repo.apply_turn(
            inherited_session,
            &stage_advance("CONFIRM", turn + 1, ts),
            &[msg(
                expected_id,
                inherited_session,
                turn,
                "assistant",
                "non-boolean inherited_analysis",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("ebis-root", 1, false)],
                    "gap": null,
                    "inherited_analysis": val
                })),
                ts,
            )],
        )
        .await
        .expect("seed non-true inherited_analysis row");
        let got = repo
            .latest_analysis_message(inherited_session)
            .await
            .expect("latest_analysis_message non-true inherited_analysis")
            .expect("row returned");
        assert_eq!(
            got.message_id, expected_id,
            "only boolean inherited_analysis:true may be skipped (value={val})"
        );
    }
    let error_boundary_id = Uuid::new_v4();
    repo.apply_turn(
        inherited_session,
        &stage_advance("CONFIRM", 7, base + Duration::seconds(510)),
        &[msg(
            error_boundary_id,
            inherited_session,
            6,
            "assistant",
            "error boundary",
            Some(json!({
                "status": "error",
                "hits": [],
                "gap": null,
                "inherited_analysis": true
            })),
            base + Duration::seconds(510),
        )],
    )
    .await
    .expect("seed error boundary with inherited_analysis=true");
    assert_eq!(
        repo.latest_analysis_message(inherited_session)
            .await
            .expect("error boundary lookup")
            .expect("error boundary present")
            .message_id,
        error_boundary_id,
        "status=error must remain a hard boundary even if inherited_analysis=true"
    );

    // 6d. `latest_verdict_message` skips `verdict_followup: true` rows even when they carry
    //     `analysis_verified` at the same key-presence priority as the issued verdict (matched
    //     hits, gap, `status=error`, or `status=stale_version`), skips boolean `true` in a
    //     keyless history while preserving non-boolean/false values, and selects unmarked
    //     boundary rows (`error` / `stale_version`) in a keyless history.
    let verdict_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: verdict_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create verdict parity session");
    let issued_id = Uuid::new_v4();
    repo.apply_turn(
        verdict_session,
        &stage_advance("VERDICT", 1, base + Duration::seconds(600)),
        &[msg(
            issued_id,
            verdict_session,
            0,
            "assistant",
            "issued unverified verdict A",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-a", 1, false)],
                "gap": null,
                "grounding_status": "unverified",
                "analysis_verified": false
            })),
            base + Duration::seconds(600),
        )],
    )
    .await
    .expect("seed issued verdict A");
    for (turn, payload) in [
        (
            1,
            json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-b", 1, false)],
                "gap": null,
                "grounding_status": "verified",
                "analysis_verified": true,
                "verdict_followup": true
            }),
        ),
        (
            2,
            json!({
                "status": "no_sop_match",
                "hits": [],
                "gap": {
                    "gap_id": Uuid::new_v4().to_string(),
                    "segment": "EBIS",
                    "occurrence_count": 1
                },
                "grounding_status": "not_evaluated",
                "analysis_verified": null,
                "verdict_followup": true
            }),
        ),
        (
            3,
            json!({
                "status": "error",
                "hits": [],
                "gap": null,
                "analysis_verified": false,
                "verdict_followup": true
            }),
        ),
        (
            4,
            json!({
                "status": "stale_version",
                "hits": [],
                "gap": null,
                "analysis_verified": true,
                "verdict_followup": true
            }),
        ),
    ] {
        let ts = base + Duration::seconds(600 + i64::from(turn));
        repo.apply_turn(
            verdict_session,
            &stage_advance("VERDICT", turn + 1, ts),
            &[msg(
                Uuid::new_v4(),
                verdict_session,
                turn,
                "assistant",
                "verdict follow-up",
                Some(payload),
                ts,
            )],
        )
        .await
        .expect("seed verdict follow-up");
    }
    assert_eq!(
        repo.latest_verdict_message(verdict_session)
            .await
            .expect("latest_verdict_message skips verdict_followup")
            .expect("issued verdict returned")
            .message_id,
        issued_id,
        "verdict_followup:true rows at the same analysis_verified key priority (verified hits, gap, error, or stale_version) must never replace the issued verdict"
    );

    let legacy_verdict_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: legacy_verdict_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create legacy verdict parity session");
    let mut last_legacy_id = Uuid::nil();
    for (turn, val) in [(0, json!(false)), (1, json!("true")), (2, json!(null))] {
        let expected_id = Uuid::new_v4();
        let ts = base + Duration::seconds(700 + i64::from(turn));
        repo.apply_turn(
            legacy_verdict_session,
            &stage_advance("VERDICT", turn + 1, ts),
            &[msg(
                expected_id,
                legacy_verdict_session,
                turn,
                "assistant",
                "legacy non-boolean verdict_followup",
                Some(json!({
                    "status": "matched",
                    "hits": [citation_hit_json("ebis-legacy", 1, false)],
                    "gap": null,
                    "verdict_followup": val
                })),
                ts,
            )],
        )
        .await
        .expect("seed legacy verdict row");
        assert_eq!(
            repo.latest_verdict_message(legacy_verdict_session)
                .await
                .expect("legacy latest_verdict_message")
                .expect("legacy row returned")
                .message_id,
            expected_id,
            "only boolean verdict_followup:true may be skipped (value={val})"
        );
        last_legacy_id = expected_id;
    }
    let skipped_bool_true_ts = base + Duration::seconds(703);
    repo.apply_turn(
        legacy_verdict_session,
        &stage_advance("VERDICT", 4, skipped_bool_true_ts),
        &[msg(
            Uuid::new_v4(),
            legacy_verdict_session,
            3,
            "assistant",
            "legacy boolean true verdict_followup",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-legacy-skipped", 1, false)],
                "gap": null,
                "verdict_followup": true
            })),
            skipped_bool_true_ts,
        )],
    )
    .await
    .expect("seed legacy boolean true verdict_followup");
    assert_eq!(
        repo.latest_verdict_message(legacy_verdict_session)
            .await
            .expect("legacy latest_verdict_message skips boolean true")
            .expect("legacy non-boolean row still returned")
            .message_id,
        last_legacy_id,
        "boolean verdict_followup:true must be skipped even in a keyless history"
    );

    let keyless_boundary_session = Uuid::new_v4();
    repo.create(&NewSession {
        session_id: keyless_boundary_session,
        user_id,
        segment: Some(SopSegment::Ebis),
        created_at: base,
    })
    .await
    .expect("create keyless boundary parity session");
    repo.apply_turn(
        keyless_boundary_session,
        &stage_advance("VERDICT", 1, base + Duration::seconds(800)),
        &[msg(
            Uuid::new_v4(),
            keyless_boundary_session,
            0,
            "assistant",
            "keyless matched row",
            Some(json!({
                "status": "matched",
                "hits": [citation_hit_json("ebis-keyless", 1, false)],
                "gap": null
            })),
            base + Duration::seconds(800),
        )],
    )
    .await
    .expect("seed keyless matched row");
    for (turn, payload) in [
        (
            1,
            json!({
                "status": "error",
                "hits": [],
                "gap": null
            }),
        ),
        (
            2,
            json!({
                "status": "stale_version",
                "hits": [],
                "gap": null,
                "inherited_analysis": true
            }),
        ),
    ] {
        let boundary_id = Uuid::new_v4();
        let ts = base + Duration::seconds(800 + i64::from(turn));
        repo.apply_turn(
            keyless_boundary_session,
            &stage_advance("VERDICT", turn + 1, ts),
            &[msg(
                boundary_id,
                keyless_boundary_session,
                turn,
                "assistant",
                "unmarked boundary row",
                Some(payload),
                ts,
            )],
        )
        .await
        .expect("seed keyless boundary row");
        assert_eq!(
            repo.latest_verdict_message(keyless_boundary_session)
                .await
                .expect("keyless boundary latest_verdict_message")
                .expect("boundary row returned")
                .message_id,
            boundary_id,
            "unmarked error/stale_version boundary rows must remain eligible in a keyless history (turn={turn})"
        );
    }
}
