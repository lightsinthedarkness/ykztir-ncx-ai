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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::tempdir;

    struct StubVision {
        status: CaptionStatus,
        caption: String,
        resets: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl VisionCaptioner for StubVision {
        fn reset_circuit_breaker(&self) {
            self.resets.fetch_add(1, Ordering::SeqCst);
        }

        async fn caption_image(
            &self,
            _image_bytes: &[u8],
            _mime_type: &str,
            _context_hint: &str,
        ) -> CaptionResult {
            CaptionResult {
                caption: self.caption.clone(),
                status: self.status,
            }
        }
    }

    struct StubOcr {
        calls: Arc<AtomicUsize>,
        output: Result<String, SopIngestionErrorCode>,
    }

    impl OcrEngineProvider for StubOcr {
        fn extract_text(&self, _image_bytes: &[u8]) -> Result<String, SopIngestionError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match &self.output {
                Ok(text) => Ok(text.clone()),
                Err(code) => Err(SopIngestionError::new(*code, "stub ocr error")),
            }
        }
    }

    #[test]
    fn ocr_config_validate_rejects_invalid_paths_and_limits() {
        let valid = OcrConfig::new(PathBuf::from("det.rten"), PathBuf::from("rec.rten"));
        assert!(valid.validate().is_ok());

        let empty_det = OcrConfig::new(PathBuf::new(), PathBuf::from("rec.rten"));
        assert_eq!(
            empty_det.validate().unwrap_err().code,
            SopIngestionErrorCode::InvalidPath
        );

        let empty_rec = OcrConfig::new(PathBuf::from("det.rten"), PathBuf::new());
        assert_eq!(
            empty_rec.validate().unwrap_err().code,
            SopIngestionErrorCode::InvalidPath
        );

        let mut zero_chars = valid.clone();
        zero_chars.max_ocr_chars = 0;
        assert_eq!(
            zero_chars.validate().unwrap_err().code,
            SopIngestionErrorCode::InvalidMetadata
        );

        let mut too_many_chars = valid.clone();
        too_many_chars.max_ocr_chars = MAX_OCR_CHARS_LIMIT + 1;
        assert_eq!(
            too_many_chars.validate().unwrap_err().code,
            SopIngestionErrorCode::InvalidMetadata
        );

        let mut zero_bytes = valid.clone();
        zero_bytes.max_model_bytes = 0;
        assert_eq!(
            zero_bytes.validate().unwrap_err().code,
            SopIngestionErrorCode::ResourceLimitExceeded
        );

        let mut too_many_bytes = valid;
        too_many_bytes.max_model_bytes = MAX_OCR_MODEL_BYTES + 1;
        assert_eq!(
            too_many_bytes.validate().unwrap_err().code,
            SopIngestionErrorCode::ResourceLimitExceeded
        );
    }

    #[test]
    fn read_model_bytes_bounded_enforces_existence_type_size_and_symlink_rules() {
        let dir = tempdir().expect("tempdir");

        // Missing file
        let missing = dir.path().join("missing.rten");
        assert_eq!(
            read_model_bytes_bounded(&missing, 1024).unwrap_err().code,
            SopIngestionErrorCode::FileNotFound
        );

        // Directory is not a regular file
        assert_eq!(
            read_model_bytes_bounded(dir.path(), 1024).unwrap_err().code,
            SopIngestionErrorCode::InvalidPath
        );

        // Empty file
        let empty_file = dir.path().join("empty.rten");
        fs::write(&empty_file, b"").expect("write empty");
        assert_eq!(
            read_model_bytes_bounded(&empty_file, 1024)
                .unwrap_err()
                .code,
            SopIngestionErrorCode::EmptyFile
        );

        // Oversized file
        let big_file = dir.path().join("big.rten");
        fs::write(&big_file, vec![0xAB; 32]).expect("write big");
        assert_eq!(
            read_model_bytes_bounded(&big_file, 16).unwrap_err().code,
            SopIngestionErrorCode::ResourceLimitExceeded
        );

        // Valid bounded file
        let read_back = read_model_bytes_bounded(&big_file, 32).expect("read bounded");
        assert_eq!(read_back.len(), 32);

        // Symlink refused on unix
        #[cfg(unix)]
        {
            let link_path = dir.path().join("link.rten");
            std::os::unix::fs::symlink(&big_file, &link_path).expect("symlink");
            assert_eq!(
                read_model_bytes_bounded(&link_path, 64).unwrap_err().code,
                SopIngestionErrorCode::InvalidPath
            );
        }
    }

    #[test]
    fn ocrs_local_engine_from_config_fails_closed_on_corrupt_models() {
        let dir = tempdir().expect("tempdir");
        let det = dir.path().join("det.rten");
        let rec = dir.path().join("rec.rten");
        fs::write(&det, b"not-a-valid-rten-model").expect("write det");
        fs::write(&rec, b"not-a-valid-rten-model").expect("write rec");

        let cfg = OcrConfig::new(det, rec);
        let err = OcrsLocalEngine::from_config(cfg)
            .err()
            .expect("corrupt model must fail");
        assert_eq!(err.code, SopIngestionErrorCode::CorruptFile);

        assert_eq!(truncate_chars("héllo world", 4), "héll");
    }

    #[tokio::test]
    async fn ocr_fallback_captioner_validates_and_runs_fallback_paths() {
        let resets = Arc::new(AtomicUsize::new(0));
        let ocr_calls = Arc::new(AtomicUsize::new(0));

        // Rejects invalid max_ocr_chars
        let bad = OcrFallbackCaptioner::new(
            StubVision {
                status: CaptionStatus::Noop,
                caption: String::new(),
                resets: Arc::clone(&resets),
            },
            Arc::new(StubOcr {
                calls: Arc::clone(&ocr_calls),
                output: Ok("text".to_string()),
            }),
            0,
        );
        assert!(matches!(
            bad,
            Err(err) if err.code == SopIngestionErrorCode::InvalidMetadata
        ));

        // Vision OK short-circuits OCR and forwards reset_circuit_breaker
        let ok_cap = OcrFallbackCaptioner::new(
            StubVision {
                status: CaptionStatus::Ok,
                caption: "vlm caption".to_string(),
                resets: Arc::clone(&resets),
            },
            Arc::new(StubOcr {
                calls: Arc::clone(&ocr_calls),
                output: Ok("unused".to_string()),
            }),
            128,
        )
        .expect("ok cap");
        ok_cap.reset_circuit_breaker();
        assert_eq!(resets.load(Ordering::SeqCst), 1);
        let res = ok_cap.caption_image(b"png", "image/png", "ctx").await;
        assert_eq!(res.status, CaptionStatus::Ok);
        assert_eq!(res.caption, "vlm caption");
        assert_eq!(ocr_calls.load(Ordering::SeqCst), 0);

        // Vision Noop + empty bytes skips OCR
        let noop_cap = OcrFallbackCaptioner::new(
            StubVision {
                status: CaptionStatus::Noop,
                caption: String::new(),
                resets: Arc::clone(&resets),
            },
            Arc::new(StubOcr {
                calls: Arc::clone(&ocr_calls),
                output: Ok("  ORA-01017 password=secretpass123 extra trailing text  ".to_string()),
            }),
            24,
        )
        .expect("noop cap");
        let empty_res = noop_cap.caption_image(b"", "image/png", "ctx").await;
        assert_eq!(empty_res.status, CaptionStatus::Noop);
        assert_eq!(ocr_calls.load(Ordering::SeqCst), 0);

        // Vision Noop + non-empty bytes invokes OCR, scrubs secrets, truncates, and prefixes
        let fallback_res = noop_cap
            .caption_image(b"img-bytes", "image/png", "ctx")
            .await;
        assert_eq!(fallback_res.status, CaptionStatus::Ok);
        assert!(fallback_res.caption.starts_with("[LOCAL_OCR] "));
        assert!(!fallback_res.caption.contains("secretpass123"));
        assert!(fallback_res.caption.chars().count() <= "[LOCAL_OCR] ".len() + 24);
        assert_eq!(ocr_calls.load(Ordering::SeqCst), 1);

        // Vision Failed + whitespace-only OCR returns inner Failed
        let ws_cap = OcrFallbackCaptioner::new(
            StubVision {
                status: CaptionStatus::Failed,
                caption: String::new(),
                resets: Arc::clone(&resets),
            },
            Arc::new(StubOcr {
                calls: Arc::clone(&ocr_calls),
                output: Ok("   \n\t  ".to_string()),
            }),
            64,
        )
        .expect("ws cap");
        let ws_res = ws_cap.caption_image(b"img", "image/png", "ctx").await;
        assert_eq!(ws_res.status, CaptionStatus::Failed);

        // Vision Failed + OCR error returns inner Failed
        let err_cap = OcrFallbackCaptioner::new(
            StubVision {
                status: CaptionStatus::Failed,
                caption: String::new(),
                resets,
            },
            Arc::new(StubOcr {
                calls: ocr_calls,
                output: Err(SopIngestionErrorCode::VisionFailed),
            }),
            64,
        )
        .expect("err cap");
        let err_res = err_cap.caption_image(b"img", "image/png", "ctx").await;
        assert_eq!(err_res.status, CaptionStatus::Failed);
    }
}
