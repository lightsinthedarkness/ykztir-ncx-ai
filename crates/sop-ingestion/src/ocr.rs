//! Optional 100% Pure-Rust offline local OCR fallback (`ocrs 0.14` + `rten 0.28`, `F11` / SPEC-u3 §5).
//!
//! Invoked only when VLM captioning returns `CaptionStatus::Noop` or `CaptionStatus::Failed`.
//! Zero Tesseract/C++/Python runtime, zero `openssl-sys`, bounded model & image decoding limits.

use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use image::{ImageReader, Limits};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten::Model;
use sop_core::{scrub_secrets, CaptionStatus, SopIngestionError, SopIngestionErrorCode};

use crate::vision::{CaptionResult, VisionCaptioner};

pub const DEFAULT_MAX_OCR_CHARS: usize = 2_000;
pub const MAX_OCR_CHARS_LIMIT: usize = 16_000;
pub const MAX_OCR_MODEL_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_OCR_IMAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_OCR_IMAGE_DIMENSION: u32 = 8_192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrConfig {
    pub detection_model_path: PathBuf,
    pub recognition_model_path: PathBuf,
    pub max_ocr_chars: usize,
    pub max_model_bytes: u64,
}

impl OcrConfig {
    pub fn new(detection_model_path: PathBuf, recognition_model_path: PathBuf) -> Self {
        Self {
            detection_model_path,
            recognition_model_path,
            max_ocr_chars: DEFAULT_MAX_OCR_CHARS,
            max_model_bytes: MAX_OCR_MODEL_BYTES,
        }
    }

    pub fn validate(&self) -> Result<(), SopIngestionError> {
        if self.detection_model_path.as_os_str().is_empty() {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::InvalidPath,
                "OCR detection_model_path must not be empty",
            ));
        }
        if self.recognition_model_path.as_os_str().is_empty() {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::InvalidPath,
                "OCR recognition_model_path must not be empty",
            ));
        }
        if !(1..=MAX_OCR_CHARS_LIMIT).contains(&self.max_ocr_chars) {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::InvalidMetadata,
                format!("max_ocr_chars must be within 1..={MAX_OCR_CHARS_LIMIT}"),
            ));
        }
        if !(1..=MAX_OCR_MODEL_BYTES).contains(&self.max_model_bytes) {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::ResourceLimitExceeded,
                format!("max_model_bytes must be within 1..={MAX_OCR_MODEL_BYTES}"),
            ));
        }
        Ok(())
    }
}

/// Offline-testable OCR provider abstraction.
pub trait OcrEngineProvider: Send + Sync {
    fn extract_text(&self, image_bytes: &[u8]) -> Result<String, SopIngestionError>;
}

fn read_model_bytes_bounded(path: &Path, max_bytes: u64) -> Result<Vec<u8>, SopIngestionError> {
    let sym_meta = fs::symlink_metadata(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            SopIngestionError::new(
                SopIngestionErrorCode::FileNotFound,
                format!("OCR model file not found: {}", path.display()),
            )
        } else {
            SopIngestionError::new(
                SopIngestionErrorCode::InvalidPath,
                format!("failed to stat OCR model {}: {err}", path.display()),
            )
        }
    })?;
    if sym_meta.file_type().is_symlink() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            format!("refusing symlinked OCR model file: {}", path.display()),
        ));
    }
    let file = File::open(path).map_err(|err| {
        SopIngestionError::new(
            SopIngestionErrorCode::FileNotFound,
            format!("failed to open OCR model {}: {err}", path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|err| {
        SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            format!("failed to read OCR model metadata: {err}"),
        )
    })?;
    if !meta.is_file() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::InvalidPath,
            format!("OCR model path is not a regular file: {}", path.display()),
        ));
    }
    let limit = max_bytes.saturating_add(1);
    let mut buf = Vec::new();
    file.take(limit).read_to_end(&mut buf).map_err(|err| {
        SopIngestionError::new(
            SopIngestionErrorCode::CorruptFile,
            format!("failed to read OCR model {}: {err}", path.display()),
        )
    })?;
    if buf.is_empty() {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::EmptyFile,
            format!("OCR model file is empty: {}", path.display()),
        ));
    }
    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(SopIngestionError::new(
            SopIngestionErrorCode::ResourceLimitExceeded,
            format!(
                "OCR model file exceeds {} bytes limit: {}",
                max_bytes,
                path.display()
            ),
        ));
    }
    Ok(buf)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Pure-Rust local OCR engine backed by `ocrs 0.14` + `rten 0.28`.
pub struct OcrsLocalEngine {
    engine: OcrEngine,
    max_ocr_chars: usize,
}

impl OcrsLocalEngine {
    pub fn from_config(config: OcrConfig) -> Result<Self, SopIngestionError> {
        config.validate()?;
        let det_bytes =
            read_model_bytes_bounded(&config.detection_model_path, config.max_model_bytes)?;
        let rec_bytes =
            read_model_bytes_bounded(&config.recognition_model_path, config.max_model_bytes)?;

        let detection_model = Model::load(det_bytes).map_err(|err| {
            SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                format!("failed to parse OCR detection .rten model: {err}"),
            )
        })?;
        let recognition_model = Model::load(rec_bytes).map_err(|err| {
            SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                format!("failed to parse OCR recognition .rten model: {err}"),
            )
        })?;

        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection_model),
            recognition_model: Some(recognition_model),
            ..Default::default()
        })
        .map_err(|err| {
            SopIngestionError::new(
                SopIngestionErrorCode::CorruptFile,
                format!("failed to initialize ocrs OcrEngine: {err}"),
            )
        })?;

        Ok(Self {
            engine,
            max_ocr_chars: config.max_ocr_chars,
        })
    }
}

impl OcrEngineProvider for OcrsLocalEngine {
    fn extract_text(&self, image_bytes: &[u8]) -> Result<String, SopIngestionError> {
        if image_bytes.is_empty() {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::EmptyFile,
                "OCR image payload is empty",
            ));
        }
        if image_bytes.len() > MAX_OCR_IMAGE_BYTES {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::ResourceLimitExceeded,
                format!("OCR image payload exceeds {MAX_OCR_IMAGE_BYTES} bytes"),
            ));
        }

        let mut reader = ImageReader::new(Cursor::new(image_bytes))
            .with_guessed_format()
            .map_err(|err| {
                SopIngestionError::new(
                    SopIngestionErrorCode::UnsupportedFormat,
                    format!("failed to detect image format for OCR: {err}"),
                )
            })?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(u64::try_from(MAX_OCR_IMAGE_BYTES).unwrap_or(u64::MAX));
        limits.max_image_width = Some(MAX_OCR_IMAGE_DIMENSION);
        limits.max_image_height = Some(MAX_OCR_IMAGE_DIMENSION);
        reader.limits(limits);

        let rgb = reader
            .decode()
            .map_err(|err| {
                SopIngestionError::new(
                    SopIngestionErrorCode::CorruptFile,
                    format!("failed to decode image for OCR: {err}"),
                )
            })?
            .to_rgb8();

        let img_source =
            ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions()).map_err(|err| {
                SopIngestionError::new(
                    SopIngestionErrorCode::CorruptFile,
                    format!("failed to construct ocrs ImageSource: {err}"),
                )
            })?;
        let ocr_input = self.engine.prepare_input(img_source).map_err(|err| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionFailed,
                format!("ocrs prepare_input failed: {err}"),
            )
        })?;
        let raw_text = self.engine.get_text(&ocr_input).map_err(|err| {
            SopIngestionError::new(
                SopIngestionErrorCode::VisionFailed,
                format!("ocrs get_text failed: {err}"),
            )
        })?;

        let cleaned = scrub_secrets(raw_text.trim());
        Ok(truncate_chars(&cleaned, self.max_ocr_chars))
    }
}

/// Wraps any `VisionCaptioner` and runs local pure-Rust OCR only when the inner captioner
/// returns `CaptionStatus::Noop` or `CaptionStatus::Failed`.
pub struct OcrFallbackCaptioner<V: VisionCaptioner, O: OcrEngineProvider + 'static> {
    vision: V,
    ocr: Arc<O>,
    max_ocr_chars: usize,
}

impl<V: VisionCaptioner, O: OcrEngineProvider + 'static> OcrFallbackCaptioner<V, O> {
    pub fn new(vision: V, ocr: Arc<O>, max_ocr_chars: usize) -> Result<Self, SopIngestionError> {
        if !(1..=MAX_OCR_CHARS_LIMIT).contains(&max_ocr_chars) {
            return Err(SopIngestionError::new(
                SopIngestionErrorCode::InvalidMetadata,
                format!("max_ocr_chars must be within 1..={MAX_OCR_CHARS_LIMIT}"),
            ));
        }
        Ok(Self {
            vision,
            ocr,
            max_ocr_chars,
        })
    }
}

#[async_trait]
impl<V: VisionCaptioner, O: OcrEngineProvider + 'static> VisionCaptioner
    for OcrFallbackCaptioner<V, O>
{
    fn reset_circuit_breaker(&self) {
        self.vision.reset_circuit_breaker();
    }

    async fn caption_image(
        &self,
        image_bytes: &[u8],
        mime_type: &str,
        context_hint: &str,
    ) -> CaptionResult {
        let inner = self
            .vision
            .caption_image(image_bytes, mime_type, context_hint)
            .await;
        if inner.status == CaptionStatus::Ok {
            return inner;
        }
        if image_bytes.is_empty() || image_bytes.len() > MAX_OCR_IMAGE_BYTES {
            return inner;
        }
        let owned_bytes = image_bytes.to_vec();
        let ocr = Arc::clone(&self.ocr);
        let max_chars = self.max_ocr_chars;
        match tokio::task::spawn_blocking(move || ocr.extract_text(&owned_bytes)).await {
            Ok(Ok(raw)) => {
                let cleaned = scrub_secrets(raw.trim());
                if cleaned.trim().is_empty() {
                    inner
                } else {
                    let bounded = truncate_chars(cleaned.trim(), max_chars);
                    CaptionResult {
                        caption: format!("[LOCAL_OCR] {bounded}"),
                        status: CaptionStatus::Ok,
                    }
                }
            }
            Ok(Err(_)) | Err(_) => inner,
        }
    }
}
