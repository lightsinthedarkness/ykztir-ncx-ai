use chrono::Utc;
use schemars::schema_for;
use sop_core::{SopSegment, SourceType};
use sop_memory_rag::{
    LocalBgem3Config, LocalRerankerConfig, MatchStatus, PartialUpsertReport, RetrievedChunk,
    ScoreKind, SearchRequest, SearchResponse, SimilarDocCandidate, SopMemoryConfig, SopMemoryError,
    SopMemoryErrorCode, UpsertOptions, UpsertReport,
};
use std::num::NonZeroU32;
use std::path::PathBuf;

#[test]
fn error_codes_display_and_serialize_screaming_snake_case() {
    let cases = [
        (SopMemoryErrorCode::InvalidArgument, "INVALID_ARGUMENT"),
        (SopMemoryErrorCode::InvalidChunk, "INVALID_CHUNK"),
        (SopMemoryErrorCode::InvalidRoleAcl, "INVALID_ROLE_ACL"),
        (SopMemoryErrorCode::EmptyQuery, "EMPTY_QUERY"),
        (SopMemoryErrorCode::Unauthorized, "UNAUTHORIZED"),
        (
            SopMemoryErrorCode::UnauthorizedInactiveAccess,
            "UNAUTHORIZED_INACTIVE_ACCESS",
        ),
        (
            SopMemoryErrorCode::StaleVersionRejected,
            "STALE_VERSION_REJECTED",
        ),
        (SopMemoryErrorCode::PartialUpsert, "PARTIAL_UPSERT"),
        (SopMemoryErrorCode::SchemaMismatch, "SCHEMA_MISMATCH"),
        (SopMemoryErrorCode::EmbeddingFailed, "EMBEDDING_FAILED"),
        (SopMemoryErrorCode::RerankFailed, "RERANK_FAILED"),
        (SopMemoryErrorCode::QdrantUnavailable, "QDRANT_UNAVAILABLE"),
        (SopMemoryErrorCode::ModelLoadFailed, "MODEL_LOAD_FAILED"),
    ];
    for (code, expected) in cases {
        assert_eq!(code.to_string(), expected);
        let json = serde_json::to_string(&code).expect("serialize code");
        assert_eq!(json, format!("\"{expected}\""));
        let back: SopMemoryErrorCode = serde_json::from_str(&json).expect("deserialize code");
        assert_eq!(back, code);
    }

    let err = SopMemoryError::partial_upsert(
        "step 6 failed",
        PartialUpsertReport {
            failed_step: "deactivate_old_versions".to_string(),
            points_upserted: 4,
            points_deactivated: 0,
            points_pruned: 0,
        },
    );
    assert_eq!(err.code, SopMemoryErrorCode::PartialUpsert);
    assert!(err.to_string().contains("[PARTIAL_UPSERT]"));
    assert_eq!(
        err.partial_report.as_ref().map(|r| r.points_upserted),
        Some(4)
    );
}

#[test]
fn public_dtos_support_serde_and_json_schema() {
    let _ = schema_for!(SopMemoryConfig);
    let _ = schema_for!(LocalBgem3Config);
    let _ = schema_for!(LocalRerankerConfig);
    let _ = schema_for!(UpsertOptions);
    let _ = schema_for!(UpsertReport);
    let _ = schema_for!(PartialUpsertReport);
    let _ = schema_for!(SearchRequest);
    let _ = schema_for!(SearchResponse);
    let _ = schema_for!(RetrievedChunk);
    let _ = schema_for!(SimilarDocCandidate);

    let now = Utc::now();
    let resp = SearchResponse {
        status: MatchStatus::Matched,
        hits: vec![RetrievedChunk {
            chunk_id: "doc:v1:0".to_string(),
            chunk_index: 0,
            doc_id: "ebis_sop_a1b2c3".to_string(),
            source_filename: "sop.docx".to_string(),
            segment: SopSegment::Ebis,
            source_type: SourceType::Sop,
            doc_version: NonZeroU32::new(1).expect("nonzero"),
            is_active: true,
            valid_from: now,
            valid_until: None,
            section_path: vec!["Step 1".to_string()],
            section_heading: "Step 1".to_string(),
            content: "srvrmgr restart".to_string(),
            content_sha256: "abc".to_string(),
            has_code_or_cli: true,
            asset_ids: vec![],
            asset_captions: vec![],
            score: 0.72,
            score_kind: ScoreKind::Rrf,
        }],
    };
    let json = serde_json::to_string(&resp).expect("serialize resp");
    assert!(json.contains("\"matched\""));
    assert!(json.contains("\"rrf\""));
    let back: SearchResponse = serde_json::from_str(&json).expect("deserialize resp");
    assert_eq!(back.status, MatchStatus::Matched);
    assert_eq!(back.hits.len(), 1);
    assert_eq!(back.hits[0].valid_from, now);
}

#[test]
fn config_debug_redacts_api_key() {
    let secret = "super-secret-qdrant-api-key-987654";
    let cfg = SopMemoryConfig {
        api_key: Some(secret.to_string()),
        ..SopMemoryConfig::default()
    };
    let rendered = format!("{cfg:?}");
    assert!(
        !rendered.contains(secret),
        "raw api_key leaked in Debug: {rendered}"
    );
    assert!(
        rendered.contains("<REDACTED>"),
        "expected <REDACTED> marker in Debug: {rendered}"
    );
}

#[test]
fn config_validate_rejects_nan_inf_invalid_ranges_and_missing_rerank_threshold() {
    let default_cfg = SopMemoryConfig::default();
    assert!(default_cfg.validate().is_ok());
    assert!(default_cfg.validate_for_reranker(false).is_ok());

    // Active reranker MUST require min_rerank_score = Some(finite)
    let err = default_cfg
        .validate_for_reranker(true)
        .expect_err("active reranker without min_rerank_score must fail");
    assert_eq!(err.code, SopMemoryErrorCode::InvalidArgument);

    let with_rerank = SopMemoryConfig {
        min_rerank_score: Some(0.0),
        ..default_cfg.clone()
    };
    assert!(with_rerank.validate_for_reranker(true).is_ok());

    // NaN / Inf / out-of-range checks
    let bad_configs = [
        SopMemoryConfig {
            min_dense_cosine: f32::NAN,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_dense_cosine: 1.5,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_dense_cosine: -1.5,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_lexical_floor_cosine: f32::INFINITY,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_bm25_solo_score: -0.1,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_bm25_solo_score: f32::NAN,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            rrf_k: 0.0,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            rrf_k: -10.0,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            rrf_k: f32::NAN,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_rerank_score: Some(f32::NAN),
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            min_rerank_score: Some(f32::NEG_INFINITY),
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            query_timeout_ms: 0,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            ingest_batch_timeout_ms: 0,
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            collection: "   ".to_string(),
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            collection: " sop_chunks_v1 ".to_string(),
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            qdrant_url: "ftp://127.0.0.1:6334".to_string(),
            ..default_cfg.clone()
        },
        SopMemoryConfig {
            qdrant_url: "   ".to_string(),
            ..default_cfg.clone()
        },
    ];
    for (idx, bad) in bad_configs.iter().enumerate() {
        let e = bad
            .validate()
            .expect_err(&format!("expected invalid config at index {idx}"));
        assert_eq!(e.code, SopMemoryErrorCode::InvalidArgument);
    }
}

#[test]
fn local_model_configs_validate_max_length_bounds() {
    let ok_emb = LocalBgem3Config::new(PathBuf::from("m.onnx"), PathBuf::from("tok"));
    assert_eq!(ok_emb.max_length, 1024);
    assert!(ok_emb.validate().is_ok());

    let mut bad0 = ok_emb.clone();
    bad0.max_length = 0;
    assert_eq!(
        bad0.validate().expect_err("0 must fail").code,
        SopMemoryErrorCode::InvalidArgument
    );

    let mut bad_hi = ok_emb;
    bad_hi.max_length = 8193;
    assert_eq!(
        bad_hi.validate().expect_err(">8192 must fail").code,
        SopMemoryErrorCode::InvalidArgument
    );

    let mut bad_rr = LocalRerankerConfig::new(PathBuf::from("r.onnx"), PathBuf::from("tok"));
    bad_rr.max_length = 0;
    assert_eq!(
        bad_rr.validate().expect_err("0 must fail").code,
        SopMemoryErrorCode::InvalidArgument
    );
}
