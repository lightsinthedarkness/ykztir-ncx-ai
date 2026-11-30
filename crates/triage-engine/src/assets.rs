//! Local asset hardening shared by the ingest pipeline (Task 5) and the asset gate (Task 6).
//!
//! Every path is validated lexically *and* canonically before any byte is read, the file must
//! be a regular file, and the read is bounded so a hostile or swapped file cannot exhaust
//! memory. Nothing here touches the network or the vector store.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sop_core::{sha256_bytes, AssetReviewStatus};
use tokio::io::AsyncReadExt;

use crate::auth::rbac::Principal;
use crate::db::repositories::assets::{AssetRecord, AssetRepository};
use crate::db::repositories::documents::DocumentRepository;
use crate::error::{TriageError, TriageErrorCode};

/// Hard cap for one local asset file (screenshots are far smaller).
pub const MAX_ASSET_BYTES: u64 = 8 * 1024 * 1024;
/// Blocking timeout for reading one asset file.
pub const ASSET_READ_TIMEOUT: Duration = Duration::from_secs(5);
pub const SUPPORTED_MIME_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
/// Windows device names that must never be created or served.
pub const WINDOWS_RESERVED_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

fn invalid(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::InvalidArgument, message)
}

fn not_found(message: impl Into<String>) -> TriageError {
    TriageError::new(TriageErrorCode::AssetNotFound, message)
}

/// The serving whitelist from spec §8.2.
pub fn validate_mime_type(mime_type: &str) -> Result<(), TriageError> {
    if SUPPORTED_MIME_TYPES.contains(&mime_type) {
        return Ok(());
    }
    Err(invalid(
        "asset mime type is not in the serving whitelist (png/jpeg/webp)",
    ))
}

fn validate_component(name: &str) -> Result<(), TriageError> {
    if name.trim().is_empty() || name == "." || name == ".." {
        return Err(invalid(
            "asset path contains an empty or relative component",
        ));
    }
    if name.contains('\\') || name.contains('/') || name.contains('\0') {
        return Err(invalid("asset path component contains a separator"));
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(name)
        .to_ascii_lowercase();
    if WINDOWS_RESERVED_NAMES.contains(&stem.as_str()) {
        return Err(invalid("asset path uses a Windows reserved device name"));
    }
    Ok(())
}

/// Resolves a `local://` storage URI inside `assets_root`, rejecting traversal, absolute
/// paths, backslashes, NUL bytes, drive prefixes and Windows reserved device names.
pub fn resolve_local_asset_path(
    assets_root: &Path,
    storage_uri: &str,
) -> Result<PathBuf, TriageError> {
    let Some(relative) = storage_uri.strip_prefix("local://") else {
        return Err(TriageError::new(
            TriageErrorCode::AssetStorageUnsupported,
            "only local:// asset storage is supported",
        ));
    };
    if relative.trim().is_empty() {
        return Err(invalid("asset storage_uri has no path"));
    }
    if relative.contains('\\') || relative.contains('\0') || relative.contains(':') {
        return Err(invalid(
            "asset storage_uri must not contain backslashes, NUL bytes or a drive prefix",
        ));
    }
    let candidate = Path::new(relative);
    if candidate.is_absolute() {
        return Err(invalid("asset storage_uri must be relative"));
    }
    for component in candidate.components() {
        match component {
            Component::Normal(name) => {
                let name = name
                    .to_str()
                    .ok_or_else(|| invalid("asset path must be valid UTF-8"))?;
                validate_component(name)?;
            }
            _ => {
                return Err(invalid(
                    "asset storage_uri must not contain '.' or '..' components",
                ))
            }
        }
    }
    Ok(assets_root.join(candidate))
}

#[derive(Debug, Clone)]
pub struct LocalAsset {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub content_sha256: String,
}

/// Canonical containment check: the resolved file must live inside the canonical root.
///
/// Order matters — canonicalize first, so a symlink cannot be probed for existence or size.
pub async fn resolve_within_root(
    assets_root: &Path,
    storage_uri: &str,
) -> Result<PathBuf, TriageError> {
    let lexical = resolve_local_asset_path(assets_root, storage_uri)?;
    let root = tokio::fs::canonicalize(assets_root).await.map_err(|_| {
        TriageError::new(
            TriageErrorCode::ConfigInvalid,
            "assets_root is not readable",
        )
    })?;
    let canonical = tokio::fs::canonicalize(&lexical)
        .await
        .map_err(|_| not_found("asset file referenced by storage_uri does not exist"))?;
    if !canonical.starts_with(&root) {
        return Err(invalid("asset storage_uri escapes assets_root"));
    }
    Ok(canonical)
}

/// Opens and reads one asset with regular-file, size and TOCTOU guards.
pub async fn read_local_asset(
    assets_root: &Path,
    storage_uri: &str,
) -> Result<LocalAsset, TriageError> {
    let canonical = resolve_within_root(assets_root, storage_uri).await?;
    let file = tokio::fs::File::open(&canonical)
        .await
        .map_err(|_| not_found("asset file is not readable"))?;
    let metadata = file
        .metadata()
        .await
        .map_err(|_| not_found("asset file is not readable"))?;
    if !metadata.is_file() {
        return Err(not_found("asset path is not a regular file"));
    }
    if metadata.len() > MAX_ASSET_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            "asset file exceeds the 8 MiB limit",
        ));
    }

    let mut bytes = Vec::new();
    let mut reader = file.take(MAX_ASSET_BYTES + 1);
    let read = tokio::time::timeout(ASSET_READ_TIMEOUT, reader.read_to_end(&mut bytes)).await;
    match read {
        Ok(Ok(_)) => {}
        Ok(Err(_)) => return Err(not_found("asset file is not readable")),
        Err(_) => {
            return Err(TriageError::new(
                TriageErrorCode::DependencyUnavailable,
                "timed out while reading the asset file",
            ))
        }
    }
    if bytes.len() as u64 > MAX_ASSET_BYTES {
        return Err(TriageError::new(
            TriageErrorCode::PayloadTooLarge,
            "asset file exceeds the 8 MiB limit",
        ));
    }
    Ok(LocalAsset {
        path: canonical,
        content_sha256: sha256_bytes(&bytes),
        bytes,
    })
}

/// One asset that passed the review gate, ready to be streamed.
#[derive(Debug)]
pub struct AuthorizedAsset {
    pub asset: AssetRecord,
    pub bytes: Vec<u8>,
}

#[async_trait::async_trait]
pub trait AssetGate: Send + Sync {
    /// User endpoint: every failure mode collapses into `404 ASSET_NOT_FOUND`.
    async fn authorize_user(
        &self,
        principal: &Principal,
        asset_id: &str,
    ) -> Result<AuthorizedAsset, TriageError>;

    /// Admin preview: any review status, same containment/read hardening as the user path.
    async fn preview_admin(&self, asset_id: &str) -> Result<AuthorizedAsset, TriageError>;
}

/// Filesystem-backed implementation of the spec §8.2 gate.
pub struct LocalAssetGate {
    assets: Arc<dyn AssetRepository>,
    documents: Arc<dyn DocumentRepository>,
    assets_root: PathBuf,
}

impl LocalAssetGate {
    pub fn new(
        assets: Arc<dyn AssetRepository>,
        documents: Arc<dyn DocumentRepository>,
        assets_root: PathBuf,
    ) -> Self {
        Self {
            assets,
            documents,
            assets_root,
        }
    }

    fn hide(err: TriageError) -> TriageError {
        // Any path/mime/containment/integrity problem is indistinguishable from "no such
        // asset". ASSET_STORAGE_UNSUPPORTED is the one documented exception (spec §8.2):
        // an approved, active, ACL-matching asset on s3:// keeps its own code, while an
        // unapproved/unauthorized s3:// row never reaches this point.
        match err.code {
            TriageErrorCode::PayloadTooLarge | TriageErrorCode::AssetStorageUnsupported => err,
            _ => not_found("asset is not available"),
        }
    }

    /// Reads one local asset and proves the bytes still match the hash recorded at
    /// registration time. A swapped/tampered file is hidden exactly like a missing one.
    async fn load(&self, asset: &AssetRecord) -> Result<Vec<u8>, TriageError> {
        validate_mime_type(&asset.mime_type).map_err(Self::hide)?;
        let local = read_local_asset(&self.assets_root, &asset.storage_uri)
            .await
            .map_err(Self::hide)?;
        if local.content_sha256 != asset.content_sha256 {
            return Err(Self::hide(TriageError::new(
                TriageErrorCode::Internal,
                "asset bytes no longer match the registered content_sha256",
            )));
        }
        Ok(local.bytes)
    }
}

#[async_trait::async_trait]
impl AssetGate for LocalAssetGate {
    async fn authorize_user(
        &self,
        principal: &Principal,
        asset_id: &str,
    ) -> Result<AuthorizedAsset, TriageError> {
        let asset = self
            .assets
            .get(asset_id)
            .await?
            .ok_or_else(|| not_found("asset is not available"))?;
        if asset.review_status != AssetReviewStatus::Approved {
            return Err(not_found("asset is not available"));
        }
        let document = self
            .documents
            .get(&asset.doc_id)
            .await?
            .ok_or_else(|| not_found("asset is not available"))?;
        if document.is_archived || asset.doc_version != document.active_version {
            return Err(not_found("asset is not available"));
        }
        if !document
            .role_acl
            .iter()
            .any(|role| role == principal.role.as_str())
        {
            return Err(not_found("asset is not available"));
        }
        let bytes = self.load(&asset).await?;
        Ok(AuthorizedAsset { asset, bytes })
    }

    async fn preview_admin(&self, asset_id: &str) -> Result<AuthorizedAsset, TriageError> {
        let asset = self
            .assets
            .get(asset_id)
            .await?
            .ok_or_else(|| not_found("asset is not available"))?;
        let _document = self
            .documents
            .get(&asset.doc_id)
            .await?
            .ok_or_else(|| not_found("asset is not available"))?;
        // Admin preview is transparent about path/mime problems (no review-status leak there,
        // because the row already had to exist), but a tampered file is a server-side
        // integrity failure, not a client error: it must surface as INTERNAL.
        validate_mime_type(&asset.mime_type)?;
        let local = read_local_asset(&self.assets_root, &asset.storage_uri).await?;
        if local.content_sha256 != asset.content_sha256 {
            return Err(TriageError::new(
                TriageErrorCode::Internal,
                "asset bytes no longer match the registered content_sha256",
            ));
        }
        Ok(AuthorizedAsset {
            asset,
            bytes: local.bytes,
        })
    }
}
