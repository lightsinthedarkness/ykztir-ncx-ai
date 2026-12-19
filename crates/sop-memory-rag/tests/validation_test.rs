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
            source_span: None,
        }],
        timings: Default::default(),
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

#[test]
fn strict_tokens_extracts_case_insensitive_prioritized_domain_ids_and_anchored_paths() {
    use sop_memory_rag::{extract_strict_tokens, MAX_STRICT_TOKENS_PER_CHUNK};

    // Lowercase & mixed case domain IDs, anchored server paths, URL non-match, generic CLI excluded
    let text =
        "Error ora-01017 dan SBL-EAI-04307 pada tabel s_order_x serta CX_NCX_ORD dan EIM_ACCOUNT. \
        Cek /opt/Siebel16/bin/backup.sh. dan /etc/hosts, lalu abaikan https://example.com/opt/fake \
        dan perintah chmod 750 sqlplus openssl systemctl -keystore -f.";
    let tok = extract_strict_tokens(text);

    assert!(tok.domain_ids.contains(&"ora-01017".to_string()));
    assert!(tok.domain_ids.contains(&"sbl-eai-04307".to_string()));
    assert!(tok.domain_ids.contains(&"s_order_x".to_string()));
    assert!(tok.domain_ids.contains(&"cx_ncx_ord".to_string()));
    assert!(tok.domain_ids.contains(&"eim_account".to_string()));
    assert!(tok
        .paths
        .contains(&"/opt/siebel16/bin/backup.sh".to_string()));
    assert!(tok.paths.contains(&"/etc/hosts".to_string()));

    // Case-insensitive (?i) server path & Markdown inline-code backticks
    let tok_md = extract_strict_tokens(
        "Cek (/OPT/Siebel16/Certs/GW.CRT) dan `/var/log/siebel/eai.log` pada node backup.",
    );
    assert!(
        tok_md
            .paths
            .contains(&"/opt/siebel16/certs/gw.crt".to_string()),
        "uppercase anchored path must match case-insensitively: {:?}",
        tok_md.paths
    );
    assert!(
        tok_md
            .paths
            .contains(&"/var/log/siebel/eai.log".to_string()),
        "Markdown backtick path must match: {:?}",
        tok_md.paths
    );
    // URL path must NOT be extracted; generic OS path must NOT be in domain_ids; CLI words excluded
    assert!(!tok.paths.iter().any(|p| p.contains("fake")));
    assert!(!tok.domain_ids.iter().any(|p| p.contains("/etc/hosts")));
    for banned in [
        "chmod",
        "sqlplus",
        "openssl",
        "systemctl",
        "-keystore",
        "-f",
    ] {
        assert!(
            !tok.all_tokens().contains(&banned.to_string()),
            "generic CLI word '{banned}' must not enter strict_tokens"
        );
    }

    // Priority preservation under 64-token cap: 70 paths followed by ORA-01017 at the very end
    let mut big = String::new();
    for i in 0..70 {
        big.push_str(&format!(" /opt/siebel16/logs/file_{i}.log"));
    }
    big.push_str(" error ORA-01017 on S_ORDER_X");
    let capped = extract_strict_tokens(&big);
    assert_eq!(capped.all_tokens().len(), MAX_STRICT_TOKENS_PER_CHUNK);
    assert!(capped.domain_ids.contains(&"ora-01017".to_string()));
    assert!(capped.domain_ids.contains(&"s_order_x".to_string()));
}

#[test]
fn custom_stopwords_includes_common_id_en_words_and_preserves_negations() {
    use sop_memory_rag::custom_stopwords;

    let sw = custom_stopwords();
    for expected in [
        "bagaimana",
        "cara",
        "yang",
        "dan",
        "di",
        "untuk",
        "the",
        "how",
        "is",
    ] {
        assert!(
            sw.contains(&expected),
            "missing expected stopword '{expected}'"
        );
    }
    for keep in [
        "tidak", "belum", "bukan", "jangan", "gagal", "error", "not", "no", "cannot", "timeout",
        "stop", "down", "off",
    ] {
        assert!(
            !sw.contains(&keep),
            "troubleshooting word '{keep}' must NOT be in stopwords"
        );
    }
}

#[test]
fn lexical_text_joins_section_path_and_scrubs_secrets() {
    use sop_memory_rag::build_lexical_text;

    let path = vec!["BAB 2 TLS".to_string(), "Before Changes".to_string()];
    let content = "keytool -importcert -storepass MySecret123 -keystore /opt/Siebel16/ks.jks";
    let captions = vec!["Screenshot password=TopSecret456".to_string()];
    let out = build_lexical_text(&path, content, &captions);

    assert!(out.starts_with("BAB 2 TLS > Before Changes\n"));
    assert!(!out.contains("MySecret123"));
    assert!(!out.contains("TopSecret456"));
    assert!(out.contains(sop_core::REDACTED_SECRET));
}

#[test]
fn chunk_point_id_is_deterministic_and_scoped_by_doc_version_chunk() {
    use sop_memory_rag::chunk_point_id;

    let v1 = NonZeroU32::new(1).expect("nonzero");
    let v2 = NonZeroU32::new(2).expect("nonzero");
    let a1 = chunk_point_id("doc_a", v1, "c0");
    let a1_again = chunk_point_id("doc_a", v1, "c0");
    let a2 = chunk_point_id("doc_a", v2, "c0");
    let b1 = chunk_point_id("doc_b", v1, "c0");

    assert_eq!(a1, a1_again);
    assert_ne!(a1, a2);
    assert_ne!(a1, b1);
    assert_ne!(a1, uuid::Uuid::nil());
}

#[test]
fn cosine_similarity_handles_normal_zero_and_mismatched_slices() {
    use sop_memory_rag::cosine_similarity;

    assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
    assert!((cosine_similarity(&[1.0, 0.0], &[0.0, 1.0])).abs() < 1e-6);
    assert!((cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
    assert_eq!(cosine_similarity(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
    assert_eq!(cosine_similarity(&[], &[]), 0.0);
}

#[test]
fn domain_pack_threshold_config_defaults_legacy_serde_and_validation() {
    let cfg = SopMemoryConfig::default();
    assert!((cfg.min_domain_pack_dense_cosine - 0.68).abs() < 1e-6);
    assert!((cfg.min_domain_pack_lexical_floor_cosine - 0.60).abs() < 1e-6);
    assert!(cfg.validate().is_ok());

    let dbg = format!("{cfg:?}");
    assert!(dbg.contains("min_domain_pack_dense_cosine"));
    assert!(dbg.contains("min_domain_pack_lexical_floor_cosine"));

    // Legacy JSON without the two new fields deserializes cleanly to defaults.
    let legacy_json = r#"{
        "qdrant_url": "http://127.0.0.1:6334",
        "api_key": null,
        "collection": "sop_chunks_v1",
        "min_dense_cosine": 0.52,
        "min_lexical_floor_cosine": 0.45,
        "min_bm25_solo_score": 3.0,
        "rrf_k": 60.0,
        "min_rerank_score": null,
        "rerank_candidates": 10,
        "query_timeout_ms": 5000,
        "ingest_batch_timeout_ms": 60000
    }"#;
    let parsed: SopMemoryConfig = serde_json::from_str(legacy_json).expect("legacy json");
    assert!((parsed.min_domain_pack_dense_cosine - 0.68).abs() < 1e-6);
    assert!((parsed.min_domain_pack_lexical_floor_cosine - 0.60).abs() < 1e-6);
    assert!(parsed.validate().is_ok());

    // Invalid bounds & inequalities fail validation cleanly.
    for mut bad in [
        SopMemoryConfig {
            min_domain_pack_dense_cosine: f32::NAN,
            ..SopMemoryConfig::default()
        },
        SopMemoryConfig {
            min_domain_pack_dense_cosine: 1.5,
            ..SopMemoryConfig::default()
        },
        SopMemoryConfig {
            min_domain_pack_dense_cosine: 0.40,
            ..SopMemoryConfig::default()
        },
        SopMemoryConfig {
            min_domain_pack_lexical_floor_cosine: f32::INFINITY,
            ..SopMemoryConfig::default()
        },
        SopMemoryConfig {
            min_domain_pack_lexical_floor_cosine: 0.30,
            ..SopMemoryConfig::default()
        },
    ] {
        let err = bad
            .validate()
            .expect_err("must reject invalid domain_pack threshold");
        assert_eq!(err.code, SopMemoryErrorCode::InvalidArgument);
        bad.min_domain_pack_dense_cosine = 0.68;
        bad.min_domain_pack_lexical_floor_cosine = 0.60;
        assert!(bad.validate().is_ok());
    }
}
