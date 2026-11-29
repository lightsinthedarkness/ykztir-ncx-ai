use async_trait::async_trait;
use sop_core::{
    AssetReviewStatus, ExtractedAsset, IngestResult, SopIngestionError, SopIngestionErrorCode,
    SopSegment, SourceType, REDACTED_SECRET,
};
use sop_ingestion::assets::{AssetSaveRequest, AssetStore, LocalFsAssetStore};
use sop_ingestion::chunker::ChunkerConfig;
use sop_ingestion::parser::ResourceLimits;
use sop_ingestion::pipeline::{IngestRequest, SopIngestionPipeline};
use sop_ingestion::vision::NoopVisionCaptioner;
use sop_test_support::{make_synthetic_docx, make_synthetic_pdf, make_valid_png_bytes};
use std::fs;
use std::num::NonZeroU32;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::tempdir;

fn build_secret_docx_bytes() -> Vec<u8> {
    let png1 = make_valid_png_bytes(10, 20, 30);
    let png2 = make_valid_png_bytes(40, 50, 60);
    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/before.png"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/after.png"/>
</Relationships>"#;
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Step 1 Import Cert -storepass HeadLeak88</w:t></w:r></w:p>
    <w:p><w:r><w:t>keytool -import -keystore /opt/ohs/cert.jks -storepass RealLeak99</w:t></w:r></w:p>
    <w:p><w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Step 2 Verify</w:t></w:r></w:p>
    <w:p><w:r><w:t>/opt/Siebel16/opmnctl status</w:t></w:r></w:p>
    <w:p><w:r><w:drawing><a:blip r:embed="rId2"/></w:drawing></w:r></w:p>
  </w:body>
</w:document>"#;
    make_synthetic_docx(
        doc_xml,
        None,
        Some(rels_xml),
        &[
            ("word/media/before.png", &png1),
            ("word/media/after.png", &png2),
        ],
    )
}

#[tokio::test]
async fn end_to_end_docx_scrubs_secrets_links_assets_and_supports_explicit_doc_id() {
    let dir = tempdir().expect("tempdir");
    let docx_v1 = dir.path().join("SOP_HTTPS.docx");
    let docx_v2 = dir.path().join("SOP_HTTPS_Rev2_Renamed.docx");
    let bytes = build_secret_docx_bytes();
    fs::write(&docx_v1, &bytes).expect("write v1");
    fs::write(&docx_v2, &bytes).expect("write v2");

    let store = LocalFsAssetStore::new(dir.path().join("assets"));
    let pipe = SopIngestionPipeline::new(
        store,
        NoopVisionCaptioner,
        ResourceLimits::default(),
        ChunkerConfig::default(),
    );

    let r1 = pipe
        .ingest_document(IngestRequest {
            file_path: docx_v1,
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(1).expect("1"),
            source_type: SourceType::Sop,
            doc_id_override: None,
        })
        .await
        .expect("ingest v1");

    let json = serde_json::to_string(&r1).expect("serialize");
    assert!(
        !json.contains("RealLeak99") && !json.contains("HeadLeak88"),
        "secret leaked into IngestResult JSON (chunks, headings, or captions)!"
    );
    assert!(json.contains(REDACTED_SECRET));
    assert_eq!(r1.assets.len(), 2);
    assert_eq!(r1.assets[0].filename, "img0.png");
    assert_eq!(r1.assets[1].filename, "img1.png");
    assert!(r1
        .assets
        .iter()
        .all(|a| a.review_status == AssetReviewStatus::PendingReview));
    for ch in &r1.chunks {
        assert_eq!(ch.valid_from, r1.metadata.valid_from);
    }

    // Critical #1 regression guard: img0 MUST belong to Step 1's chunk, img1 ONLY to Step 2's chunk!
    let c_step1 = r1
        .chunks
        .iter()
        .find(|c| c.content.contains("keytool -import"))
        .expect("Step 1 chunk");
    let c_step2 = r1
        .chunks
        .iter()
        .find(|c| c.content.contains("opmnctl status"))
        .expect("Step 2 chunk");
    assert_eq!(c_step1.asset_ids, vec![r1.assets[0].asset_id.clone()]);
    assert_eq!(c_step2.asset_ids, vec![r1.assets[1].asset_id.clone()]);

    // Important #6 regression guard: re-ingesting same (doc_id, v1) with 0 images MUST clean stale assets!
    let zero_img_md = dir.path().join("no_images.md");
    fs::write(
        &zero_img_md,
        "# Step 1\nText-only update without screenshots.\n",
    )
    .expect("write md");
    let r_zero = pipe
        .ingest_document(IngestRequest {
            file_path: zero_img_md,
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(1).expect("1"),
            source_type: SourceType::Sop,
            doc_id_override: Some(r1.metadata.doc_id.clone()),
        })
        .await
        .expect("re-ingest 0-image v1");
    assert!(r_zero.assets.is_empty());
    assert!(
        !dir.path()
            .join("assets")
            .join(&r1.metadata.doc_id)
            .join("v1/img0.png")
            .exists(),
        "stale img0.png must be deleted when re-ingesting (doc_id, v1) with 0 images"
    );

    // Explicit doc_id override binds a renamed v2 file to the exact same doc_id as v1
    let r2 = pipe
        .ingest_document(IngestRequest {
            file_path: docx_v2,
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(2).expect("2"),
            source_type: SourceType::Sop,
            doc_id_override: Some(r1.metadata.doc_id.clone()),
        })
        .await
        .expect("ingest v2 with explicit doc_id");
    assert_eq!(r2.metadata.doc_id, r1.metadata.doc_id);
    assert_eq!(r2.metadata.doc_version.get(), 2);

    // Invalid doc_id_override rejected with InvalidPath
    let bad = pipe
        .ingest_document(IngestRequest {
            file_path: dir.path().join("SOP_HTTPS.docx"),
            segment: SopSegment::Ebis,
            doc_version: NonZeroU32::new(3).expect("3"),
            source_type: SourceType::Sop,
            doc_id_override: Some("../escape".to_string()),
        })
        .await
        .expect_err("invalid override");
    assert_eq!(bad.code, SopIngestionErrorCode::InvalidPath);
}

#[tokio::test]
async fn ingests_scanned_pdf_and_domain_pack_yaml() {
    let dir = tempdir().expect("tempdir");
    let store = LocalFsAssetStore::new(dir.path().join("assets"));
    let pipe = SopIngestionPipeline::new(
        store,
        NoopVisionCaptioner,
        ResourceLimits::default(),
        ChunkerConfig::default(),
    );

    // Scanned 0-text PDF -> 1 image-backed chunk + 1 asset
    let scan_path = dir.path().join("scan.pdf");
    fs::write(&scan_path, make_synthetic_pdf(&[], true)).expect("write scan");
    let r_pdf = pipe
        .ingest_document(IngestRequest {
            file_path: scan_path,
            segment: SopSegment::Retail,
            doc_version: NonZeroU32::new(1).expect("1"),
            source_type: SourceType::Sop,
            doc_id_override: None,
        })
        .await
        .expect("ingest scan pdf");
    assert_eq!(r_pdf.assets.len(), 1);
    assert_eq!(r_pdf.chunks.len(), 1);
    assert_eq!(
        r_pdf.chunks[0].asset_ids,
        vec![r_pdf.assets[0].asset_id.clone()]
    );

    // Domain Pack YAML
    let dp_path = dir.path().join("oracle12c-tables.yml");
    fs::write(&dp_path, "tables:\n  - name: S_ORDER\n    pk: ROW_ID\n").expect("write yml");
    let r_dp = pipe
        .ingest_document(IngestRequest {
            file_path: dp_path,
            segment: SopSegment::General,
            doc_version: NonZeroU32::new(1).expect("1"),
            source_type: SourceType::DomainPack,
            doc_id_override: None,
        })
        .await
        .expect("ingest domain pack");
    assert_eq!(r_dp.metadata.source_type, SourceType::DomainPack);
    assert_eq!(r_dp.chunks[0].source_type, SourceType::DomainPack);
    assert_eq!(r_dp.chunks[0].segment, SopSegment::General);
}

struct FailOnSecondAssetStore {
    inner: LocalFsAssetStore,
    calls: AtomicUsize,
    rolled_back: Arc<AtomicBool>,
}

#[async_trait]
impl AssetStore for FailOnSecondAssetStore {
    async fn prepare_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        self.inner.prepare_version_dir(doc_id, doc_version).await
    }

    async fn save_asset(
        &self,
        req: AssetSaveRequest<'_>,
    ) -> Result<ExtractedAsset, SopIngestionError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 1 {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::AssetStoreFailed,
                "simulated disk error on 2nd image",
            ));
        }
        self.inner.save_asset(req).await
    }

    async fn delete_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        self.rolled_back.store(true, Ordering::SeqCst);
        self.inner.delete_version_dir(doc_id, doc_version).await
    }
}

#[tokio::test]
async fn rolls_back_version_dir_when_asset_store_fails_mid_document() {
    let dir = tempdir().expect("tempdir");
    let docx_path = dir.path().join("rollback.docx");
    fs::write(&docx_path, build_secret_docx_bytes()).expect("write docx");

    let rolled_back = Arc::new(AtomicBool::new(false));
    let assets_root = dir.path().join("assets");
    let store = FailOnSecondAssetStore {
        inner: LocalFsAssetStore::new(&assets_root),
        calls: AtomicUsize::new(0),
        rolled_back: rolled_back.clone(),
    };
    let pipe = SopIngestionPipeline::new(
        store,
        NoopVisionCaptioner,
        ResourceLimits::default(),
        ChunkerConfig::default(),
    );

    let err = pipe
        .ingest_document(IngestRequest {
            file_path: docx_path,
            segment: SopSegment::Wibs,
            doc_version: NonZeroU32::new(1).expect("1"),
            source_type: SourceType::Sop,
            doc_id_override: Some("wibs-rollback-01".to_string()),
        })
        .await
        .expect_err("2nd image fails");
    assert_eq!(err.code, SopIngestionErrorCode::AssetStoreFailed);
    assert!(
        rolled_back.load(Ordering::SeqCst),
        "pipeline MUST invoke delete_version_dir on mid-doc failure"
    );
    assert!(
        !assets_root.join("wibs-rollback-01/v1").exists(),
        "partial v1 dir must be removed on rollback"
    );
}

#[test]
fn cli_binary_ingests_docx_and_writes_scrubbed_json() {
    let dir = tempdir().expect("tempdir");
    let docx_path = dir.path().join("cli_sop.docx");
    let out_dir = dir.path().join("out");
    fs::write(&docx_path, build_secret_docx_bytes()).expect("write docx");

    let bin = env!("CARGO_BIN_EXE_sop-ingestion");
    let output = Command::new(bin)
        .args([
            "ingest",
            "--file",
            docx_path.to_str().expect("utf8"),
            "--segment",
            "EBIS",
            "--version",
            "1",
            "--source-type",
            "sop",
            "--doc-id",
            "ebis-cli-custom-01",
            "--output-dir",
            out_dir.to_str().expect("utf8"),
        ])
        .output()
        .expect("run sop-ingestion CLI");

    assert!(
        output.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json_raw = fs::read_to_string(out_dir.join("ingest_result.json")).expect("read JSON");
    assert!(!json_raw.contains("RealLeak99"));
    assert!(json_raw.contains(REDACTED_SECRET));
    let parsed: IngestResult = serde_json::from_str(&json_raw).expect("valid IngestResult JSON");
    assert_eq!(parsed.metadata.doc_id, "ebis-cli-custom-01");
    assert_eq!(parsed.assets.len(), 2);
}
