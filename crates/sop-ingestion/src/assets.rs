use async_trait::async_trait;
use sop_core::{
    scrub_secrets, AssetReviewStatus, CaptionStatus, ExtractedAsset, SopIngestionError,
    SopIngestionErrorCode,
};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::AsyncWriteExt;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone)]
pub struct AssetSaveRequest<'a> {
    pub doc_id: &'a str,
    pub doc_version: NonZeroU32,
    pub order_index: usize,
    pub block_index: usize,
    pub extension: &'a str,
    pub mime_type: &'a str,
    pub bytes: &'a [u8],
    pub caption: String,
    pub caption_status: CaptionStatus,
    pub section_path: Vec<String>,
    pub section_heading: String,
}

#[async_trait]
pub trait AssetStore: Send + Sync {
    async fn prepare_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError>;

    async fn save_asset(
        &self,
        req: AssetSaveRequest<'_>,
    ) -> Result<ExtractedAsset, SopIngestionError>;

    async fn delete_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError>;
}

#[async_trait]
pub trait S3PutObject: Send + Sync {
    async fn put_object(
        &self,
        bucket: &str,
        key: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<(), SopIngestionError>;

    async fn delete_prefix(&self, bucket: &str, prefix: &str) -> Result<(), SopIngestionError>;
}

pub fn validate_doc_id(doc_id: &str) -> Result<(), SopIngestionError> {
    if doc_id.is_empty() || doc_id.len() > 64 {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            "doc_id must be 1..=64 characters",
        ));
    }
    if doc_id == "."
        || doc_id == ".."
        || doc_id.contains("..")
        || doc_id.ends_with('.')
        || doc_id.ends_with(' ')
        || doc_id.starts_with(' ')
    {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            "doc_id contains forbidden traversal or trailing dot/space",
        ));
    }
    if !doc_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            "doc_id contains disallowed characters",
        ));
    }

    let upper = doc_id.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if WINDOWS_RESERVED_NAMES.contains(&upper.as_str()) || WINDOWS_RESERVED_NAMES.contains(&stem) {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            "doc_id uses a reserved Windows device name",
        ));
    }

    Ok(())
}

pub fn validate_extension(ext: &str) -> Result<String, SopIngestionError> {
    let cleaned = ext.trim_start_matches('.');
    if cleaned.is_empty()
        || cleaned.len() > 10
        || !cleaned.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            "asset extension must be 1..=10 ASCII alphanumeric characters",
        ));
    }
    Ok(cleaned.to_ascii_lowercase())
}

async fn ensure_not_symlink(path: &Path) -> Result<(), SopIngestionError> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(SopIngestionError::new(
                    SopIngestionErrorCode::InvalidPath,
                    "symlink paths are forbidden in AssetStore",
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SopIngestionError::new(
            SopIngestionErrorCode::AssetStoreFailed,
            format!("failed to inspect asset path metadata: {e}"),
        )),
    }
}

#[derive(Debug, Clone)]
pub struct LocalFsAssetStore {
    root: PathBuf,
}

impl LocalFsAssetStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    async fn checked_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<PathBuf, SopIngestionError> {
        validate_doc_id(doc_id)?;
        ensure_not_symlink(&self.root).await?;
        let doc_dir = self.root.join(doc_id);
        ensure_not_symlink(&doc_dir).await?;
        let ver_dir = doc_dir.join(format!("v{doc_version}"));
        ensure_not_symlink(&ver_dir).await?;
        Ok(ver_dir)
    }
}

#[async_trait]
impl AssetStore for LocalFsAssetStore {
    async fn prepare_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        let ver_dir = self.checked_version_dir(doc_id, doc_version).await?;
        if tokio::fs::try_exists(&ver_dir).await.unwrap_or(false) {
            tokio::fs::remove_dir_all(&ver_dir).await.map_err(|e| {
                SopIngestionError::new(
                    SopIngestionErrorCode::AssetStoreFailed,
                    format!("failed to clean existing version dir: {e}"),
                )
            })?;
        }
        tokio::fs::create_dir_all(&ver_dir).await.map_err(|e| {
            SopIngestionError::new(
                SopIngestionErrorCode::AssetStoreFailed,
                format!("failed to create version dir: {e}"),
            )
        })?;
        Ok(())
    }

    async fn save_asset(
        &self,
        req: AssetSaveRequest<'_>,
    ) -> Result<ExtractedAsset, SopIngestionError> {
        let ver_dir = self
            .checked_version_dir(req.doc_id, req.doc_version)
            .await?;
        let ext = validate_extension(req.extension)?;

        tokio::fs::create_dir_all(&ver_dir).await.map_err(|e| {
            SopIngestionError::new(
                SopIngestionErrorCode::AssetStoreFailed,
                format!("failed to ensure version dir: {e}"),
            )
        })?;

        let filename = format!("img{}.{ext}", req.order_index);
        let final_path = ver_dir.join(&filename);
        ensure_not_symlink(&final_path).await?;

        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{filename}.tmp.{}.{seq}", std::process::id());
        let tmp_path = ver_dir.join(tmp_name);

        let write_res: Result<(), std::io::Error> = async {
            let mut file = tokio::fs::File::create(&tmp_path).await?;
            file.write_all(req.bytes).await?;
            file.sync_all().await?;
            tokio::fs::rename(&tmp_path, &final_path).await?;
            Ok(())
        }
        .await;

        if let Err(e) = write_res {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::AssetStoreFailed,
                format!("failed to write asset atomically: {e}"),
            ));
        }

        let asset_id = format!("{}:v{}:img{}", req.doc_id, req.doc_version, req.order_index);
        let storage_uri = format!("local://{}/v{}/{filename}", req.doc_id, req.doc_version);

        Ok(ExtractedAsset {
            asset_id,
            doc_id: req.doc_id.to_string(),
            doc_version: req.doc_version,
            filename,
            mime_type: req.mime_type.to_string(),
            storage_uri,
            caption: scrub_secrets(&req.caption),
            caption_status: req.caption_status,
            review_status: AssetReviewStatus::PendingReview,
            section_path: req.section_path.iter().map(|s| scrub_secrets(s)).collect(),
            section_heading: scrub_secrets(&req.section_heading),
            block_index: req.block_index,
            order_index: req.order_index,
        })
    }

    async fn delete_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        let ver_dir = self.checked_version_dir(doc_id, doc_version).await?;
        if tokio::fs::try_exists(&ver_dir).await.unwrap_or(false) {
            tokio::fs::remove_dir_all(&ver_dir).await.map_err(|e| {
                SopIngestionError::new(
                    SopIngestionErrorCode::AssetStoreFailed,
                    format!("failed to delete version dir: {e}"),
                )
            })?;
        }
        Ok(())
    }
}

pub struct MinioAssetStore<S: S3PutObject> {
    bucket: String,
    client: S,
}

impl<S: S3PutObject> MinioAssetStore<S> {
    pub fn new(bucket: impl Into<String>, client: S) -> Self {
        Self {
            bucket: bucket.into(),
            client,
        }
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }
}

#[async_trait]
impl<S: S3PutObject> AssetStore for MinioAssetStore<S> {
    async fn prepare_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        validate_doc_id(doc_id)?;
        let prefix = format!("{doc_id}/v{doc_version}/");
        self.client.delete_prefix(&self.bucket, &prefix).await
    }

    async fn save_asset(
        &self,
        req: AssetSaveRequest<'_>,
    ) -> Result<ExtractedAsset, SopIngestionError> {
        validate_doc_id(req.doc_id)?;
        let ext = validate_extension(req.extension)?;
        let filename = format!("img{}.{ext}", req.order_index);
        let key = format!("{}/v{}/{filename}", req.doc_id, req.doc_version);

        self.client
            .put_object(&self.bucket, &key, req.mime_type, req.bytes.to_vec())
            .await?;

        Ok(ExtractedAsset {
            asset_id: format!("{}:v{}:img{}", req.doc_id, req.doc_version, req.order_index),
            doc_id: req.doc_id.to_string(),
            doc_version: req.doc_version,
            filename,
            mime_type: req.mime_type.to_string(),
            storage_uri: format!("s3://{}/{key}", self.bucket),
            caption: scrub_secrets(&req.caption),
            caption_status: req.caption_status,
            review_status: AssetReviewStatus::PendingReview,
            section_path: req.section_path.iter().map(|s| scrub_secrets(s)).collect(),
            section_heading: scrub_secrets(&req.section_heading),
            block_index: req.block_index,
            order_index: req.order_index,
        })
    }

    async fn delete_version_dir(
        &self,
        doc_id: &str,
        doc_version: NonZeroU32,
    ) -> Result<(), SopIngestionError> {
        validate_doc_id(doc_id)?;
        let prefix = format!("{doc_id}/v{doc_version}/");
        self.client.delete_prefix(&self.bucket, &prefix).await
    }
}
