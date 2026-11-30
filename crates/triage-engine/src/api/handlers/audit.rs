//! Read-only audit log endpoints: listing and hash-chain verification (spec §3.1, §4.3).

use axum::extract::{Query, State};
use axum::Json;
use serde_json::json;

use crate::api::models::{
    AuditListResponse, AuditQuery, AuditRecordDto, AuditVerifyQuery, AuditVerifyResponse,
};
use crate::api::state::ApiState;
use crate::audit::chain::{verify_records, AuditStore, AuditVerifyReport};
use crate::auth::middleware::RequireAdmin;
use crate::error::{TriageError, TriageErrorCode};

pub const MAX_AUDIT_PAGE: i64 = 100;
pub const VERIFY_BATCH_SIZE: i64 = 1_000;

fn store(state: &ApiState) -> Result<&std::sync::Arc<dyn AuditStore>, TriageError> {
    state.audit_store.as_ref().ok_or_else(|| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "audit store is not configured on this instance",
        )
    })
}

fn parse_audit_cursor(raw: &str) -> Result<i64, TriageError> {
    let parsed = raw.trim().parse::<i64>().map_err(|_| {
        TriageError::new(
            TriageErrorCode::InvalidArgument,
            "cursor must be a positive integer sequence number",
        )
    })?;
    if parsed < 1 {
        return Err(TriageError::new(
            TriageErrorCode::InvalidArgument,
            "cursor must be >= 1",
        ));
    }
    Ok(parsed)
}

pub async fn list_audit(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<AuditQuery>,
) -> Result<Json<AuditListResponse>, TriageError> {
    let store = store(&state)?;
    let cursor_seq = match query.cursor.as_deref() {
        Some(raw) => Some(parse_audit_cursor(raw)?),
        None => None,
    };
    let from_seq = cursor_seq.or(query.from_seq).unwrap_or(1).max(1);
    let head = store.head().await?.map(|(seq, _)| seq).unwrap_or(0);
    let to_seq = query.to_seq.unwrap_or(head).min(head.max(from_seq));
    let limit = query.limit.clamp(1, MAX_AUDIT_PAGE);
    if head == 0 || to_seq < from_seq {
        return Ok(Json(AuditListResponse {
            items: Vec::new(),
            next_cursor: None,
        }));
    }
    let upper = to_seq.min(from_seq.saturating_add(limit - 1));
    let records = store.fetch_range(from_seq, upper).await?;
    let next_cursor = records
        .last()
        .filter(|record| record.seq < to_seq && records.len() as i64 >= limit)
        .map(|record| (record.seq + 1).to_string());
    Ok(Json(AuditListResponse {
        items: records
            .into_iter()
            .map(|record| AuditRecordDto {
                seq: record.seq,
                event_type: record.event_type,
                actor_user_id: record.actor_user_id,
                session_id: record.session_id,
                request_id: record.request_id,
                payload: record.payload,
                recorded_at: record.recorded_at,
                prev_hash: record.prev_hash,
                record_hash: record.record_hash,
            })
            .collect(),
        next_cursor,
    }))
}

pub async fn verify_audit(
    State(state): State<ApiState>,
    RequireAdmin(_principal): RequireAdmin,
    Query(query): Query<AuditVerifyQuery>,
) -> Result<Json<AuditVerifyResponse>, TriageError> {
    let store = store(&state)?;
    let from_seq = query.from_seq.unwrap_or(1).max(1);
    let report = verify_store(store.as_ref(), from_seq, query.to_seq).await?;
    if let Some(seq) = report.first_broken_seq {
        return Err(TriageError::new(
            TriageErrorCode::AuditChainBroken,
            "the audit hash chain is broken",
        )
        .with_details(json!({
            "first_broken_seq": seq,
            "checked": report.checked,
        })));
    }
    Ok(Json(AuditVerifyResponse {
        checked: report.checked,
        first_broken_seq: report.first_broken_seq,
        head_hash: report.head_hash,
    }))
}

/// Same algorithm as `AuditChain::verify`, streamed in bounded batches so large audit
/// tables cannot exhaust memory during a full-range verification.
async fn verify_store(
    store: &dyn AuditStore,
    from_seq: i64,
    to_seq: Option<i64>,
) -> Result<AuditVerifyReport, TriageError> {
    let head = store.head().await?;
    let upper = match to_seq {
        Some(value) => value,
        None => match head {
            Some((seq, _)) => seq,
            None => {
                return Ok(AuditVerifyReport {
                    checked: 0,
                    first_broken_seq: None,
                    head_hash: None,
                })
            }
        },
    };
    if upper < from_seq {
        return Ok(AuditVerifyReport {
            checked: 0,
            first_broken_seq: None,
            head_hash: None,
        });
    }
    let mut prev_hash = if from_seq <= 1 {
        None
    } else {
        match store.record_hash_at(from_seq - 1).await? {
            Some(hash) => Some(hash),
            None => {
                let probe = store
                    .fetch_range(
                        from_seq,
                        upper.min(from_seq.saturating_add(VERIFY_BATCH_SIZE - 1)),
                    )
                    .await?;
                if probe.is_empty() {
                    return Ok(AuditVerifyReport {
                        checked: 0,
                        first_broken_seq: None,
                        head_hash: None,
                    });
                }
                return Ok(AuditVerifyReport {
                    checked: 0,
                    first_broken_seq: Some(from_seq - 1),
                    head_hash: None,
                });
            }
        }
    };
    let mut checked: u64 = 0;
    let mut head_hash = prev_hash.clone();
    let mut cursor = from_seq;
    while cursor <= upper {
        let batch_end = upper.min(cursor.saturating_add(VERIFY_BATCH_SIZE - 1));
        let records = store.fetch_range(cursor, batch_end).await?;
        if records.is_empty() {
            if checked == 0 {
                break;
            }
            return Ok(AuditVerifyReport {
                checked,
                first_broken_seq: Some(cursor),
                head_hash,
            });
        }
        let batch = verify_records(&records, prev_hash.as_deref(), cursor);
        checked = checked.saturating_add(batch.checked);
        if let Some(broken) = batch.first_broken_seq {
            return Ok(AuditVerifyReport {
                checked,
                first_broken_seq: Some(broken),
                head_hash: batch.head_hash.or(head_hash),
            });
        }
        let last_seq = records.last().map(|record| record.seq).unwrap_or(batch_end);
        prev_hash = batch.head_hash.clone();
        head_hash = batch.head_hash;
        if last_seq < batch_end && last_seq < upper {
            return Ok(AuditVerifyReport {
                checked,
                first_broken_seq: Some(last_seq.saturating_add(1)),
                head_hash,
            });
        }
        cursor = batch_end.saturating_add(1);
    }
    Ok(AuditVerifyReport {
        checked,
        first_broken_seq: None,
        head_hash,
    })
}
