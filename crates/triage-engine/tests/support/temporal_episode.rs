use chrono::Utc;
use sop_core::SopSegment;
use triage_engine::memory::{
    EntityKind, EpisodeKind, MemoryRoleAcl, NewTemporalEdge, NewTemporalEntity, RecordEpisodeInput,
    TemporalRelation,
};
use uuid::Uuid;

pub fn episode(kind: EpisodeKind, version: i32) -> RecordEpisodeInput {
    let id = Uuid::new_v4();
    let at = Utc::now();
    let segment = SopSegment::Ebis;
    let role_acl = MemoryRoleAcl::AllOffice;
    let entity = |entity_kind, key: String| NewTemporalEntity {
        entity_kind,
        display_name: key.clone(),
        canonical_key: key,
        segment,
    };
    let incident = kind == EpisodeKind::IncidentSummary;
    let source = if incident {
        entity(EntityKind::Component, format!("comp:{id}"))
    } else {
        entity(EntityKind::SopDocument, format!("sop:race:v{version}"))
    };
    RecordEpisodeInput {
        episode_id: id,
        episode_kind: kind,
        segment,
        role_acl,
        source_ref: format!("race:{id}"),
        summary: "race".into(),
        valid_at: at,
        content_sha256: sop_core::sha256_text(&id.to_string()),
        invalidate_active_doc_id: (!incident).then(|| "race".into()),
        edges: if kind == EpisodeKind::SopArchive {
            vec![]
        } else {
            vec![NewTemporalEdge {
                source,
                target: entity(EntityKind::Segment, "seg:EBIS".into()),
                relation: TemporalRelation::AppliesToSegment,
                fact: "race".into(),
                doc_id: Some("race".into()),
                doc_version: Some(version),
                segment,
                role_acl,
                valid_at: at,
            }]
        },
    }
}
