use chrono::Utc;
use schemars::schema_for;
use sop_core::{
    make_doc_id, sha256_bytes, sha256_text, AssetReviewStatus, BlockType, CaptionStatus,
    ExtractedAsset, IngestResult, ParsedBlock, ParsedDocument, ParsedImage, SopChunk,
    SopIngestionError, SopIngestionErrorCode, SopMetadata, SopSegment, SourceType,
};
use std::fs;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

#[test]
fn serde_round_trip_and_defaults_for_ingest_result() {
    let now = Utc::now();
    let v1 = NonZeroU32::new(1).expect("1 is non-zero");

    let meta_json = serde_json::json!({
        "doc_id": "ebis-config-https-docx-a1b2c3",
        "source_filename": "SOP Config HTTPS.docx",
        "source_file_sha256": sha256_text("abc"),
        "segment": "EBIS",
        "doc_version": 1,
        "valid_from": now,
        "valid_until": null
    });
    let meta: SopMetadata =
        serde_json::from_value(meta_json).expect("SopMetadata should deserialize with defaults");
    assert_eq!(meta.segment, SopSegment::Ebis);
    assert_eq!(meta.source_type, SourceType::Sop);
    assert!(meta.is_active);
    assert_eq!(meta.role_acl, vec!["user_kantor", "admin_sop"]);

    let asset_json = serde_json::json!({
        "asset_id": "ebis-config-https-docx-a1b2c3:v1:img0",
        "doc_id": "ebis-config-https-docx-a1b2c3",
        "doc_version": 1,
        "filename": "img0.png",
        "mime_type": "image/png",
        "storage_uri": "local://ebis-config-https-docx-a1b2c3/v1/img0.png",
        "caption": "Before changes screenshot",
        "caption_status": "noop",
        "section_path": ["Step 1"],
        "section_heading": "Step 1",
        "block_index": 1,
        "order_index": 0
    });
    let asset: ExtractedAsset = serde_json::from_value(asset_json).expect("asset deserialize");
    assert_eq!(asset.review_status, AssetReviewStatus::PendingReview);
    assert_eq!(asset.caption_status, CaptionStatus::Noop);

    let chunk = SopChunk {
        chunk_id: "ebis-config-https-docx-a1b2c3:v1:0".to_string(),
        chunk_index: 0,
        doc_id: meta.doc_id.clone(),
        source_filename: meta.source_filename.clone(),
        source_file_sha256: meta.source_file_sha256.clone(),
        segment: SopSegment::General,
        source_type: SourceType::DomainPack,
        doc_version: v1,
        is_active: true,
        valid_from: now,
        valid_until: None,
        role_acl: meta.role_acl.clone(),
        section_path: vec!["Catalog".to_string()],
        section_heading: "Catalog".to_string(),
        content: "S_ORDER reference".to_string(),
        has_code_or_cli: false,
        oversized_atomic_split: false,
        asset_ids: vec![asset.asset_id.clone()],
        asset_captions: vec![asset.caption.clone()],
        content_sha256: sha256_text("S_ORDER reference"),
        source_span: None,
    };

    let result = IngestResult {
        metadata: meta,
        chunks: vec![chunk],
        assets: vec![asset],
    };
    let encoded = serde_json::to_string(&result).expect("serialize IngestResult");
    assert!(encoded.contains("\"pending_review\""));
    assert!(encoded.contains("\"domain_pack\""));
    let decoded: IngestResult = serde_json::from_str(&encoded).expect("deserialize IngestResult");
    assert_eq!(decoded.chunks.len(), 1);
    assert_eq!(
        decoded.assets[0].review_status,
        AssetReviewStatus::PendingReview
    );
}

#[test]
fn doc_version_rejects_zero() {
    let invalid = serde_json::json!({
        "doc_id": "ebis-a-docx-000000",
        "source_filename": "a.docx",
        "source_file_sha256": "deadbeef",
        "segment": "EBIS",
        "doc_version": 0,
        "valid_from": Utc::now(),
        "valid_until": null
    });
    let parsed: Result<SopMetadata, _> = serde_json::from_value(invalid);
    assert!(
        parsed.is_err(),
        "doc_version = 0 must be rejected by NonZeroU32"
    );
}

#[test]
fn parsed_document_skips_image_bytes_in_serde() {
    let doc = ParsedDocument {
        source_filename: "sample.docx".to_string(),
        source_file_sha256: sha256_bytes(b"hello"),
        blocks: vec![ParsedBlock {
            block_index: 0,
            block_type: BlockType::Paragraph,
            section_path: vec!["Intro".to_string()],
            section_heading: "Intro".to_string(),
            text: "Hello".to_string(),
        }],
        images: vec![ParsedImage {
            order_index: 0,
            block_index: 0,
            section_path: vec!["Intro".to_string()],
            section_heading: "Intro".to_string(),
            filename: "image1.png".to_string(),
            mime_type: "image/png".to_string(),
            data: vec![137, 80, 78, 71],
        }],
    };
    let json = serde_json::to_string(&doc).expect("serialize ParsedDocument");
    assert!(
        !json.contains("\"data\""),
        "ParsedImage.data must be skipped during serialization"
    );
    let back: ParsedDocument = serde_json::from_str(&json).expect("deserialize ParsedDocument");
    assert!(back.images[0].data.is_empty());
}

#[test]
fn json_schema_generation_succeeds_for_ingest_result() {
    let schema = schema_for!(IngestResult);
    let rendered = serde_json::to_string(&schema).expect("serialize JSON Schema");
    assert!(rendered.contains("SopMetadata"));
    assert!(rendered.contains("AssetReviewStatus"));
    assert!(rendered.contains("SourceType"));
}

#[test]
fn error_code_display_is_screaming_snake_case() {
    let cases = [
        (SopIngestionErrorCode::FileNotFound, "FILE_NOT_FOUND"),
        (SopIngestionErrorCode::InvalidPath, "INVALID_PATH"),
        (SopIngestionErrorCode::InvalidMetadata, "INVALID_METADATA"),
        (
            SopIngestionErrorCode::UnsupportedFormat,
            "UNSUPPORTED_FORMAT",
        ),
        (SopIngestionErrorCode::EmptyFile, "EMPTY_FILE"),
        (SopIngestionErrorCode::CorruptFile, "CORRUPT_FILE"),
        (
            SopIngestionErrorCode::AssetStoreFailed,
            "ASSET_STORE_FAILED",
        ),
        (
            SopIngestionErrorCode::VisionHostBlocked,
            "VISION_HOST_BLOCKED",
        ),
        (SopIngestionErrorCode::VisionFailed, "VISION_FAILED"),
        (
            SopIngestionErrorCode::ResourceLimitExceeded,
            "RESOURCE_LIMIT_EXCEEDED",
        ),
    ];
    for (code, expected) in cases {
        assert_eq!(code.to_string(), expected);
        let err = SopIngestionError::new(code, "safe detail");
        assert_eq!(err.to_string(), format!("[{expected}] safe detail"));
    }
}

#[test]
fn sha256_helpers_match_standard_vectors() {
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_text("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn make_doc_id_is_deterministic_non_colliding_and_capped() {
    let id1 = make_doc_id(SopSegment::Ebis, "deploy.docx");
    let id2 = make_doc_id(SopSegment::Ebis, "deploy.docx");
    let id_sh = make_doc_id(SopSegment::Ebis, "deploy.sh");
    assert_eq!(
        id1, id2,
        "make_doc_id must be deterministic across versions"
    );
    assert_ne!(
        id1, id_sh,
        "deploy.docx and deploy.sh must not collide in doc_id"
    );
    assert!(id1.starts_with("ebis-"));
    assert!(id1.contains("docx"));
    assert!(id_sh.contains("sh"));
    assert!(id1.len() <= 64);

    let long_name = format!("{}.docx", "a".repeat(200));
    let long_id = make_doc_id(SopSegment::General, &long_name);
    assert!(
        long_id.len() <= 64,
        "doc_id must be <= 64 chars, got {}",
        long_id.len()
    );
    assert!(
        long_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
        "doc_id must only contain Windows-safe lowercase ASCII & hyphen: {long_id}"
    );
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root two levels above sop-ingestion")
        .to_path_buf()
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | ".git" | ".agents" | "node_modules") {
                    continue;
                }
                collect_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

#[test]
fn zero_db_policy_forbids_oracle_and_ssh_crates_and_subprocesses() {
    let root = workspace_root();
    let forbidden_crates = [
        "oracle",
        "sibyl",
        "oci",
        "odpi",
        "russh",
        "ssh2",
        "openssh",
        "async-ssh2-tokio",
    ];

    let mut files = Vec::new();
    collect_files(&root, &mut files);

    for file in &files {
        let fname = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname == "Cargo.toml" || fname == "Cargo.lock" {
            let content = fs::read_to_string(file).expect("read Cargo manifest/lock");
            for line in content.lines() {
                let trimmed = line.trim();
                for banned in forbidden_crates {
                    let dep_key = format!("{banned} ");
                    let dep_eq = format!("{banned}=");
                    let lock_name = format!("name = \"{banned}\"");
                    assert!(
                        !(trimmed.starts_with(&dep_key)
                            || trimmed.starts_with(&dep_eq)
                            || trimmed.starts_with(&format!("{banned}."))
                            || trimmed == lock_name),
                        "Forbidden Oracle/SSH crate '{banned}' found in {}: {trimmed}",
                        file.display()
                    );
                }
            }
        }
    }

    let crates_dir = root.join("crates");
    let mut src_files = Vec::new();
    collect_files(&crates_dir, &mut src_files);
    for file in src_files {
        let in_src = file.components().any(|c| c.as_os_str() == "src");
        if in_src && file.extension().and_then(|e| e.to_str()) == Some("rs") {
            let content = fs::read_to_string(&file).expect("read rust src");
            let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
            assert!(
                !compact.contains("Command::new(\"sqlplus\"")
                    && !compact.contains("Command::new(\"ssh\""),
                "Forbidden sqlplus/ssh subprocess invocation found in {}",
                file.display()
            );
        }
    }
}

#[test]
fn zero_db_policy_covers_the_triage_engine_crate() {
    let root = workspace_root();
    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("read root manifest");
    assert!(
        manifest.contains("\"crates/triage-engine\""),
        "triage-engine must stay a workspace member"
    );

    let triage_manifest = fs::read_to_string(root.join("crates/triage-engine/Cargo.toml"))
        .expect("read triage-engine manifest");
    for banned in [
        "oracle",
        "sibyl",
        "oci",
        "odpi",
        "russh",
        "ssh2",
        "openssh",
        "async-ssh2-tokio",
    ] {
        let dep_key = format!("{banned} ");
        let dep_eq = format!("{banned}=");
        let dep_dotted = format!("{banned}.");
        for line in triage_manifest.lines() {
            let trimmed = line.trim();
            assert!(
                !(trimmed.starts_with(&dep_key)
                    || trimmed.starts_with(&dep_eq)
                    || trimmed.starts_with(&dep_dotted)),
                "Forbidden crate {banned} in triage-engine manifest: {trimmed}"
            );
        }
    }

    let src_dir = root.join("crates/triage-engine/src");
    let mut files = Vec::new();
    collect_files(&src_dir, &mut files);
    assert!(
        !files.is_empty(),
        "crates/triage-engine/src must not be empty"
    );
    for file in files {
        if file.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let content = fs::read_to_string(&file).expect("read triage-engine src");
        let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(
            !compact.contains("Command::new("),
            "triage-engine must never spawn a process: {}",
            file.display()
        );
        assert!(
            !compact.contains("process::Command"),
            "triage-engine must never reference process::Command: {}",
            file.display()
        );
    }
}
