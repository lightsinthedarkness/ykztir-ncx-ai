use chrono::Utc;
use sop_core::{
    AssetReviewStatus, BlockType, CaptionStatus, ExtractedAsset, ParsedBlock, ParsedDocument,
    SopMetadata, SopSegment, SourceType, REDACTED_SECRET,
};
use sop_ingestion::chunker::{ChunkerConfig, CommandSafeChunker};
use std::num::NonZeroU32;

fn sample_meta() -> SopMetadata {
    SopMetadata {
        doc_id: "ebis-test-docx-a1b2c3".to_string(),
        source_filename: "test.docx".to_string(),
        source_file_sha256: "deadbeef".to_string(),
        segment: SopSegment::Ebis,
        source_type: SourceType::Sop,
        doc_version: NonZeroU32::new(1).expect("1"),
        is_active: true,
        valid_from: Utc::now(),
        valid_until: None,
        role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
    }
}

fn make_asset(order: usize, block: usize, heading: &str, caption: &str) -> ExtractedAsset {
    ExtractedAsset {
        asset_id: format!("ebis-test-docx-a1b2c3:v1:img{order}"),
        doc_id: "ebis-test-docx-a1b2c3".to_string(),
        doc_version: NonZeroU32::new(1).expect("1"),
        filename: format!("img{order}.png"),
        mime_type: "image/png".to_string(),
        storage_uri: format!("local://ebis-test-docx-a1b2c3/v1/img{order}.png"),
        caption: caption.to_string(),
        caption_status: CaptionStatus::Ok,
        review_status: AssetReviewStatus::PendingReview,
        section_path: vec![heading.to_string()],
        section_heading: heading.to_string(),
        block_index: block,
        order_index: order,
    }
}

#[test]
fn classifies_cli_xml_sql_paragraphs_as_atomic_and_never_slices_with_overlap() {
    let meta = sample_meta();
    let cli = "keytool -importcert -keystore /opt/Siebel16/cert.jks -storepass SecretCli99 -alias prod\nchmod 600 /opt/Siebel16/cert.jks";
    let doc = ParsedDocument {
        source_filename: "test.docx".to_string(),
        source_file_sha256: "deadbeef".to_string(),
        blocks: vec![
            ParsedBlock {
                block_index: 0,
                block_type: BlockType::Paragraph,
                section_path: vec!["Step 1".to_string()],
                section_heading: "Step 1".to_string(),
                text: "Persiapan sertifikat SSL pada server produksi → pastikan backup dulu “sebelum ubah”."
                    .repeat(4),
            },
            ParsedBlock {
                block_index: 1,
                block_type: BlockType::Paragraph, // DOCX emits Paragraph; chunker must detect CodeCli
                section_path: vec!["Step 1".to_string()],
                section_heading: "Step 1".to_string(),
                text: cli.to_string(),
            },
            ParsedBlock {
                block_index: 2,
                block_type: BlockType::Paragraph,
                section_path: vec!["Step 1".to_string()],
                section_heading: "Step 1".to_string(),
                text: "Verifikasi hasil konfigurasi OHS setelah restart → cek log error.".repeat(4),
            },
        ],
        images: vec![],
    };

    let chunker = CommandSafeChunker::new(ChunkerConfig {
        max_chars: 180,
        overlap_chars: 40,
        max_atomic_chars: 4800,
    });
    let chunks = chunker.chunk_document(&meta, &doc, &[]);
    assert!(chunks.len() >= 2);

    let cli_chunk = chunks
        .iter()
        .find(|c| c.content.contains("keytool -importcert"))
        .expect("CLI chunk present");
    assert!(cli_chunk.has_code_or_cli);
    assert!(cli_chunk
        .content
        .contains("chmod 600 /opt/Siebel16/cert.jks"));
    assert!(!cli_chunk.content.contains("SecretCli99"));
    assert!(cli_chunk.content.contains(REDACTED_SECRET));

    // All chunks inherit single valid_from identically
    for ch in &chunks {
        assert_eq!(ch.valid_from, meta.valid_from);
    }
}

#[test]
fn splits_oversized_atomic_block_only_on_newlines_without_truncation() {
    let meta = sample_meta();
    let lines: Vec<String> = (0..120)
        .map(|i| {
            format!("SELECT ROW_ID, STATUS_CD FROM SIEBEL.S_ORDER WHERE ORDER_NUM = 'SC-{i:04}';")
        })
        .collect();
    let big_sql = lines.join("\n");
    assert!(big_sql.chars().count() > 4800);

    let doc = ParsedDocument {
        source_filename: "big.sql".to_string(),
        source_file_sha256: "deadbeef".to_string(),
        blocks: vec![ParsedBlock {
            block_index: 0,
            block_type: BlockType::CodeCli,
            section_path: vec!["big.sql".to_string()],
            section_heading: "big.sql".to_string(),
            text: big_sql,
        }],
        images: vec![],
    };

    let chunker = CommandSafeChunker::new(ChunkerConfig::default());
    let chunks = chunker.chunk_document(&meta, &doc, &[]);
    assert!(chunks.len() >= 2);
    assert!(chunks.iter().all(|c| c.oversized_atomic_split));
    assert!(chunks.iter().all(|c| c.has_code_or_cli));

    // Rejoined lines must match every single original line with zero truncation or mid-line cuts
    let rejoined: Vec<&str> = chunks.iter().flat_map(|c| c.content.lines()).collect();
    assert_eq!(rejoined.len(), 120);
    assert_eq!(rejoined[0], lines[0]);
    assert_eq!(rejoined[119], lines[119]);
}

#[test]
fn links_repeated_before_changes_assets_by_block_index_and_handles_orphans_and_image_only() {
    let meta = sample_meta();
    let doc = ParsedDocument {
        source_filename: "repeated.docx".to_string(),
        source_file_sha256: "deadbeef".to_string(),
        blocks: vec![
            ParsedBlock {
                block_index: 0,
                block_type: BlockType::Heading,
                section_path: vec!["Before Changes".to_string()],
                section_heading: "Before Changes".to_string(),
                text: "Before Changes".to_string(),
            },
            ParsedBlock {
                block_index: 1,
                block_type: BlockType::Paragraph,
                section_path: vec!["Before Changes".to_string()],
                section_heading: "Before Changes".to_string(),
                text: "Langkah pertama cek port 8443 pada OHS.".repeat(8),
            },
            ParsedBlock {
                block_index: 2,
                block_type: BlockType::Heading,
                section_path: vec!["Before Changes".to_string()],
                section_heading: "Before Changes".to_string(),
                text: "Before Changes".to_string(),
            },
            ParsedBlock {
                block_index: 3,
                block_type: BlockType::Paragraph,
                section_path: vec!["Before Changes".to_string()],
                section_heading: "Before Changes".to_string(),
                text: "Langkah kedua cek konfigurasi Gateway Siebel.".repeat(8),
            },
        ],
        images: vec![],
    };

    let assets = vec![
        make_asset(0, 0, "Before Changes", "Leading img before block 0"),
        make_asset(1, 1, "Before Changes", "Step 1 OHS screenshot"),
        make_asset(2, 3, "Before Changes", "Step 2 Gateway screenshot"),
        make_asset(3, 99, "Before Changes", "Trailing img after last block"),
    ];

    let chunker = CommandSafeChunker::new(ChunkerConfig {
        max_chars: 220,
        overlap_chars: 20,
        max_atomic_chars: 4800,
    });
    let chunks_ok = chunker.chunk_document(&meta, &doc, &assets);

    // Every asset must be attached (0 orphans), and img1 must NOT appear on Step 2's chunk
    let all_linked: Vec<&String> = chunks_ok.iter().flat_map(|c| c.asset_ids.iter()).collect();
    assert_eq!(all_linked.len(), 4, "zero orphan assets allowed");

    let c_step1 = chunks_ok
        .iter()
        .find(|c| c.content.contains("port 8443"))
        .expect("step 1 chunk");
    let c_step2 = chunks_ok
        .iter()
        .find(|c| c.content.contains("Gateway Siebel"))
        .expect("step 2 chunk");
    assert!(c_step1.asset_ids.contains(&assets[1].asset_id));
    assert!(!c_step1.asset_ids.contains(&assets[2].asset_id));
    assert!(c_step2.asset_ids.contains(&assets[2].asset_id));
    assert!(!c_step2.asset_ids.contains(&assets[1].asset_id));
    assert!(chunks_ok
        .last()
        .expect("last")
        .asset_ids
        .contains(&assets[3].asset_id));

    // content_sha256 must be independent of Vision captions
    let noop_assets: Vec<ExtractedAsset> = assets
        .iter()
        .cloned()
        .map(|mut a| {
            a.caption = "[NOOP]".to_string();
            a.caption_status = CaptionStatus::Noop;
            a
        })
        .collect();
    let chunks_noop = chunker.chunk_document(&meta, &doc, &noop_assets);
    assert_eq!(chunks_ok.len(), chunks_noop.len());
    for (a, b) in chunks_ok.iter().zip(chunks_noop.iter()) {
        assert_eq!(
            a.content_sha256, b.content_sha256,
            "content_sha256 must be independent of Vision mode"
        );
    }

    // Image-only document (e.g. 0-text scanned PDF) produces an image-backed chunk with 0 orphans
    let empty_text_doc = ParsedDocument {
        source_filename: "scan.pdf".to_string(),
        source_file_sha256: "deadbeef".to_string(),
        blocks: vec![],
        images: vec![],
    };
    let scan_assets = vec![make_asset(0, 0, "Page 1", "Scanned screenshot of OHS UI")];
    let scan_chunks = chunker.chunk_document(&meta, &empty_text_doc, &scan_assets);
    assert_eq!(scan_chunks.len(), 1);
    assert_eq!(
        scan_chunks[0].asset_ids,
        vec![scan_assets[0].asset_id.clone()]
    );
    // H10 policy: only Approved captions enter the chunk. `make_asset` builds PendingReview
    // assets, so the placeholder chunk keeps provenance via `asset_ids` while the caption stays
    // out of the chunk (and therefore out of lexical_text/strict_tokens) until it is approved
    // and the document reindexed. The caption itself still lives on the asset record.
    assert_eq!(
        scan_chunks[0].asset_captions,
        vec![String::new()],
        "PendingReview caption must not enter the chunk (H10)"
    );
}
