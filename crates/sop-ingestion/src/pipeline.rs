use crate::assets::{validate_doc_id, AssetSaveRequest, AssetStore};
use crate::chunker::{ChunkerConfig, CommandSafeChunker};
use crate::parser::{parse_document, ResourceLimits};
use crate::vision::VisionCaptioner;
use chrono::Utc;
use sop_core::{
    make_doc_id, ExtractedAsset, IngestResult, SopIngestionError, SopIngestionErrorCode,
    SopMetadata, SopSegment, SourceType,
};
use std::num::NonZeroU32;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct IngestRequest {
    pub file_path: PathBuf,
    pub segment: SopSegment,
    pub doc_version: NonZeroU32,
    pub source_type: SourceType,
    pub doc_id_override: Option<String>,
}

pub struct SopIngestionPipeline<A: AssetStore, V: VisionCaptioner> {
    asset_store: A,
    vision: V,
    limits: ResourceLimits,
    chunker_cfg: ChunkerConfig,
}

impl<A: AssetStore, V: VisionCaptioner> SopIngestionPipeline<A, V> {
    pub fn new(
        asset_store: A,
        vision: V,
        limits: ResourceLimits,
        chunker_cfg: ChunkerConfig,
    ) -> Self {
        Self {
            asset_store,
            vision,
            limits,
            chunker_cfg,
        }
    }

    pub async fn ingest_document(
        &self,
        req: IngestRequest,
    ) -> Result<IngestResult, SopIngestionError> {
        if let Some(ref explicit_id) = req.doc_id_override {
            validate_doc_id(explicit_id)?;
        }

        let file_path = req.file_path.clone();
        let limits = self.limits.clone();
        let mut parsed = tokio::task::spawn_blocking(move || parse_document(&file_path, &limits))
            .await
            .map_err(|e| {
                SopIngestionError::new(
                    SopIngestionErrorCode::CorruptFile,
                    format!("document parser task failed: {e}"),
                )
            })??;

        let doc_id = match req.doc_id_override {
            Some(explicit) => explicit,
            None => make_doc_id(req.segment, &parsed.source_filename),
        };
        validate_doc_id(&doc_id)?;

        // Single uniform timestamp stamped once per ingest_document() call.
        let valid_from = Utc::now();
        let metadata = SopMetadata {
            doc_id: doc_id.clone(),
            source_filename: parsed.source_filename.clone(),
            source_file_sha256: parsed.source_file_sha256.clone(),
            segment: req.segment,
            source_type: req.source_type,
            doc_version: req.doc_version,
            is_active: true,
            valid_from,
            valid_until: None,
            role_acl: vec!["user_kantor".to_string(), "admin_sop".to_string()],
        };

        self.vision.reset_circuit_breaker();

        let images = std::mem::take(&mut parsed.images);
        let mut assets: Vec<ExtractedAsset> = Vec::with_capacity(images.len());

        if !images.is_empty() {
            self.asset_store
                .prepare_version_dir(&doc_id, req.doc_version)
                .await?;

            for img in images {
                let ext = std::path::Path::new(&img.filename)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png");

                let cap = self
                    .vision
                    .caption_image(&img.data, &img.mime_type, &img.section_heading)
                    .await;

                let save_res = self
                    .asset_store
                    .save_asset(AssetSaveRequest {
                        doc_id: &doc_id,
                        doc_version: req.doc_version,
                        order_index: img.order_index,
                        block_index: img.block_index,
                        extension: ext,
                        mime_type: &img.mime_type,
                        bytes: &img.data,
                        caption: cap.caption,
                        caption_status: cap.status,
                        section_path: img.section_path,
                        section_heading: img.section_heading,
                    })
                    .await;

                // Explicitly drop image pixel buffer immediately after persistence.
                drop(img.data);

                match save_res {
                    Ok(asset) => assets.push(asset),
                    Err(err) => {
                        let _ = self
                            .asset_store
                            .delete_version_dir(&doc_id, req.doc_version)
                            .await;
                        return Err(err);
                    }
                }
            }
        } else {
            // Re-ingesting the same (doc_id, doc_version) with 0 images must clear stale assets.
            self.asset_store
                .delete_version_dir(&doc_id, req.doc_version)
                .await?;
        }

        let chunker = CommandSafeChunker::new(self.chunker_cfg.clone());
        let chunks = chunker.chunk_document(&metadata, &parsed, &assets);

        Ok(IngestResult {
            metadata,
            chunks,
            assets,
        })
    }
}
