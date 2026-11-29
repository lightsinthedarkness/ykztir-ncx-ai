use async_trait::async_trait;
use sop_core::{AssetReviewStatus, CaptionStatus, SopIngestionError, SopIngestionErrorCode};
use sop_ingestion::assets::{
    AssetSaveRequest, AssetStore, LocalFsAssetStore, MinioAssetStore, S3PutObject,
};
use sop_test_support::make_valid_png_bytes;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[tokio::test]
async fn local_fs_writes_windows_safe_filename_isolates_versions_and_defaults_pending_review() {
    let dir = tempdir().expect("tempdir");
    let store = LocalFsAssetStore::new(dir.path());
    let v1 = NonZeroU32::new(1).expect("1");
    let v2 = NonZeroU32::new(2).expect("2");
    let png = make_valid_png_bytes(10, 20, 30);

    store
        .prepare_version_dir("ebis-cert-docx-a1b2c3", v1)
        .await
        .expect("prepare v1");
    let a1 = store
        .save_asset(AssetSaveRequest {
            doc_id: "ebis-cert-docx-a1b2c3",
            doc_version: v1,
            order_index: 0,
            block_index: 2,
            extension: "png",
            mime_type: "image/png",
            bytes: &png,
            caption: "Before changes".to_string(),
            caption_status: CaptionStatus::Noop,
            section_path: vec!["Step 1".to_string()],
            section_heading: "Step 1".to_string(),
        })
        .await
        .expect("save v1");

    assert_eq!(a1.asset_id, "ebis-cert-docx-a1b2c3:v1:img0");
    assert_eq!(a1.filename, "img0.png");
    assert!(!a1.filename.contains(':'));
    assert_eq!(a1.storage_uri, "local://ebis-cert-docx-a1b2c3/v1/img0.png");
    assert_eq!(a1.review_status, AssetReviewStatus::PendingReview);

    let on_disk_v1 = dir
        .path()
        .join("ebis-cert-docx-a1b2c3")
        .join("v1")
        .join("img0.png");
    assert_eq!(std::fs::read(&on_disk_v1).expect("read v1"), png);

    // Ensure no leftover .tmp files exist after atomic rename
    for entry in std::fs::read_dir(on_disk_v1.parent().expect("parent")).expect("read_dir") {
        let name = entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .to_string();
        assert!(!name.contains(".tmp"), "leftover temp file found: {name}");
    }

    // Version v2 is isolated from v1
    store
        .prepare_version_dir("ebis-cert-docx-a1b2c3", v2)
        .await
        .expect("prepare v2");
    let a2 = store
        .save_asset(AssetSaveRequest {
            doc_id: "ebis-cert-docx-a1b2c3",
            doc_version: v2,
            order_index: 0,
            block_index: 2,
            extension: "png",
            mime_type: "image/png",
            bytes: &png,
            caption: "After changes".to_string(),
            caption_status: CaptionStatus::Noop,
            section_path: vec!["Step 1".to_string()],
            section_heading: "Step 1".to_string(),
        })
        .await
        .expect("save v2");
    assert_eq!(a2.asset_id, "ebis-cert-docx-a1b2c3:v2:img0");
    assert!(
        on_disk_v1.exists(),
        "v1 asset must remain intact when v2 is saved"
    );
}

#[tokio::test]
async fn local_fs_reingest_cleans_stale_assets_and_delete_rolls_back() {
    let dir = tempdir().expect("tempdir");
    let store = LocalFsAssetStore::new(dir.path());
    let v1 = NonZeroU32::new(1).expect("1");
    let png = make_valid_png_bytes(1, 2, 3);

    store
        .prepare_version_dir("ebis-doc-docx-111111", v1)
        .await
        .expect("prep1");
    store
        .save_asset(AssetSaveRequest {
            doc_id: "ebis-doc-docx-111111",
            doc_version: v1,
            order_index: 99,
            block_index: 0,
            extension: "png",
            mime_type: "image/png",
            bytes: &png,
            caption: "stale".to_string(),
            caption_status: CaptionStatus::Noop,
            section_path: vec![],
            section_heading: String::new(),
        })
        .await
        .expect("save stale");

    let stale = dir.path().join("ebis-doc-docx-111111/v1/img99.png");
    assert!(stale.exists());

    // Re-preparing v1 cleans stale assets
    store
        .prepare_version_dir("ebis-doc-docx-111111", v1)
        .await
        .expect("prep2");
    assert!(!stale.exists(), "re-ingest prepare must remove stale files");

    // Rollback deletes the version directory
    store
        .delete_version_dir("ebis-doc-docx-111111", v1)
        .await
        .expect("rollback delete");
    assert!(!dir.path().join("ebis-doc-docx-111111/v1").exists());
}

#[tokio::test]
async fn local_fs_rejects_traversal_windows_reserved_and_bad_extensions_before_mkdir() {
    let dir = tempdir().expect("tempdir");
    let store = LocalFsAssetStore::new(dir.path());
    let v1 = NonZeroU32::new(1).expect("1");
    let png = make_valid_png_bytes(5, 5, 5);

    let bad_doc_ids = [
        "",
        "..",
        "../escape",
        "foo/bar",
        "foo\\bar",
        "doc:colon",
        "C:drive",
        "CON",
        "nul",
        "AUX.txt",
        "COM1",
        "LPT9",
        "trailing.",
        "trailing ",
    ];

    for bad in bad_doc_ids {
        let err = store
            .prepare_version_dir(bad, v1)
            .await
            .expect_err(&format!("must reject doc_id '{bad}'"));
        assert_eq!(err.code, SopIngestionErrorCode::InvalidPath);
        assert!(
            std::fs::read_dir(dir.path())
                .expect("read root")
                .next()
                .is_none(),
            "must NOT create any directory when doc_id '{bad}' is rejected"
        );
    }

    // Bad extension rejected before writing
    store
        .prepare_version_dir("ebis-good-docx-123456", v1)
        .await
        .expect("prep good");
    let bad_ext = store
        .save_asset(AssetSaveRequest {
            doc_id: "ebis-good-docx-123456",
            doc_version: v1,
            order_index: 0,
            block_index: 0,
            extension: "../sh",
            mime_type: "image/png",
            bytes: &png,
            caption: String::new(),
            caption_status: CaptionStatus::Noop,
            section_path: vec![],
            section_heading: String::new(),
        })
        .await
        .expect_err("must reject bad extension");
    assert_eq!(bad_ext.code, SopIngestionErrorCode::InvalidPath);
}

#[cfg(unix)]
#[tokio::test]
async fn local_fs_rejects_symlink_doc_dir() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().expect("tempdir");
    let outside = tempdir().expect("outside");
    let link_path = dir.path().join("ebis-sym-docx-abcdef");
    symlink(outside.path(), &link_path).expect("create symlink");

    let store = LocalFsAssetStore::new(dir.path());
    let v1 = NonZeroU32::new(1).expect("1");
    let err = store
        .prepare_version_dir("ebis-sym-docx-abcdef", v1)
        .await
        .expect_err("must reject symlinked doc dir");
    assert_eq!(err.code, SopIngestionErrorCode::InvalidPath);
}

type PutRecord = (String, String, String, usize);

#[derive(Default, Clone)]
struct MockS3 {
    puts: Arc<Mutex<Vec<PutRecord>>>,
    deleted_prefixes: Arc<Mutex<Vec<(String, String)>>>,
}

#[async_trait]
impl S3PutObject for MockS3 {
    async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<(), SopIngestionError> {
        self.puts.lock().expect("lock").push((
            bucket.to_string(),
            key.to_string(),
            content_type.to_string(),
            bytes.len(),
        ));
        Ok(())
    }

    async fn delete_prefix(&self, bucket: &str, prefix: &str) -> Result<(), SopIngestionError> {
        self.deleted_prefixes
            .lock()
            .expect("lock")
            .push((bucket.to_string(), prefix.to_string()));
        Ok(())
    }
}

#[tokio::test]
async fn minio_store_uploads_with_s3_uri_and_supports_rollback() {
    let mock = MockS3::default();
    let store = MinioAssetStore::new("sop-assets", mock.clone());
    let v1 = NonZeroU32::new(1).expect("1");
    let png = make_valid_png_bytes(9, 9, 9);

    store
        .prepare_version_dir("ebis-s3-docx-abcdef", v1)
        .await
        .expect("prep s3");
    let asset = store
        .save_asset(AssetSaveRequest {
            doc_id: "ebis-s3-docx-abcdef",
            doc_version: v1,
            order_index: 1,
            block_index: 4,
            extension: "png",
            mime_type: "image/png",
            bytes: &png,
            caption: "S3 cap".to_string(),
            caption_status: CaptionStatus::Ok,
            section_path: vec!["Verify".to_string()],
            section_heading: "Verify".to_string(),
        })
        .await
        .expect("save s3");

    assert_eq!(asset.asset_id, "ebis-s3-docx-abcdef:v1:img1");
    assert_eq!(asset.filename, "img1.png");
    assert_eq!(
        asset.storage_uri,
        "s3://sop-assets/ebis-s3-docx-abcdef/v1/img1.png"
    );
    assert_eq!(asset.review_status, AssetReviewStatus::PendingReview);
    assert_eq!(mock.puts.lock().expect("lock").len(), 1);

    store
        .delete_version_dir("ebis-s3-docx-abcdef", v1)
        .await
        .expect("rollback s3");
    assert_eq!(
        mock.deleted_prefixes.lock().expect("lock").as_slice(),
        &[
            (
                "sop-assets".to_string(),
                "ebis-s3-docx-abcdef/v1/".to_string()
            ),
            (
                "sop-assets".to_string(),
                "ebis-s3-docx-abcdef/v1/".to_string()
            ),
        ]
    );
}
