//! Unit & integration tests for pure-Rust `ocrs` local OCR fallback (`F11` / SPEC-u3 §5).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use sop_core::{CaptionStatus, SopIngestionError, SopIngestionErrorCode};
use sop_ingestion::ocr::{
    OcrConfig, OcrEngineProvider, OcrFallbackCaptioner, OcrsLocalEngine, DEFAULT_MAX_OCR_CHARS,
    MAX_OCR_IMAGE_BYTES, MAX_OCR_MODEL_BYTES,
};
use sop_ingestion::vision::{CaptionResult, NoopVisionCaptioner, VisionCaptioner};
use tempfile::TempDir;

struct FakeVision {
    result: CaptionResult,
    resets: Arc<AtomicUsize>,
}

#[async_trait]
impl VisionCaptioner for FakeVision {
    async fn caption_image(&self, _: &[u8], _: &str, _: &str) -> CaptionResult {
        self.result.clone()
    }

    fn reset_circuit_breaker(&self) {
        self.resets.fetch_add(1, Ordering::SeqCst);
    }
}

struct FakeOcr {
    response: Result<String, SopIngestionErrorCode>,
    calls: AtomicUsize,
}

impl OcrEngineProvider for FakeOcr {
    fn extract_text(&self, _image_bytes: &[u8]) -> Result<String, SopIngestionError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.response {
            Ok(text) => Ok(text.clone()),
            Err(code) => Err(SopIngestionError::new(*code, "fake ocr failure")),
        }
    }
}

#[tokio::test]
async fn ocr_fallback_skips_when_vlm_ok_and_delegates_circuit_breaker_reset() {
    let resets = Arc::new(AtomicUsize::new(0));
    let vision = FakeVision {
        result: CaptionResult {
            caption: "VLM described screen".to_string(),
            status: CaptionStatus::Ok,
        },
        resets: Arc::clone(&resets),
    };
    let ocr = Arc::new(FakeOcr {
        response: Ok("OCR should not run".to_string()),
        calls: AtomicUsize::new(0),
    });
    let cap = OcrFallbackCaptioner::new(vision, Arc::clone(&ocr), DEFAULT_MAX_OCR_CHARS)
        .expect("captioner");

    cap.reset_circuit_breaker();
    assert_eq!(resets.load(Ordering::SeqCst), 1);

    let out = cap.caption_image(b"png-bytes", "image/png", "Step 1").await;
    assert_eq!(out.status, CaptionStatus::Ok);
    assert_eq!(out.caption, "VLM described screen");
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn ocr_fallback_runs_on_noop_and_failed_scrubs_secrets_and_handles_errors() {
    // 1. Noop -> OCR succeeds, scrubs secret, prefixes [LOCAL_OCR]
    let ocr = Arc::new(FakeOcr {
        response: Ok("Error ORA-12154 password=supersecret".to_string()),
        calls: AtomicUsize::new(0),
    });
    let cap =
        OcrFallbackCaptioner::new(NoopVisionCaptioner, Arc::clone(&ocr), 200).expect("captioner");
    let out = cap
        .caption_image(b"fake-image", "image/png", "Konfigurasi")
        .await;
    assert_eq!(out.status, CaptionStatus::Ok);
    assert!(out.caption.starts_with("[LOCAL_OCR] "));
    assert!(!out.caption.contains("supersecret"));
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 1);

    // 2. Empty image bytes -> does not invoke OCR, returns inner result
    let empty_out = cap.caption_image(b"", "image/png", "Konfigurasi").await;
    assert_eq!(empty_out.status, CaptionStatus::Noop);
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 1);

    // 3. Oversized image (> MAX_OCR_IMAGE_BYTES) -> does not allocate or invoke OCR
    let huge = vec![0u8; MAX_OCR_IMAGE_BYTES + 1];
    let huge_out = cap.caption_image(&huge, "image/png", "Konfigurasi").await;
    assert_eq!(huge_out.status, CaptionStatus::Noop);
    assert_eq!(ocr.calls.load(Ordering::SeqCst), 1);

    // 4. Failed VLM + OCR error -> gracefully returns inner Failed result
    let failing_vlm = FakeVision {
        result: CaptionResult {
            caption: "[VISION_FAILED] timeout".to_string(),
            status: CaptionStatus::Failed,
        },
        resets: Arc::new(AtomicUsize::new(0)),
    };
    let failing_ocr = Arc::new(FakeOcr {
        response: Err(SopIngestionErrorCode::VisionFailed),
        calls: AtomicUsize::new(0),
    });
    let cap_fail = OcrFallbackCaptioner::new(failing_vlm, failing_ocr, 200).expect("cap_fail");
    let out_fail = cap_fail.caption_image(b"img", "image/png", "Step").await;
    assert_eq!(out_fail.status, CaptionStatus::Failed);
    assert_eq!(out_fail.caption, "[VISION_FAILED] timeout");

    // 5. Blank OCR text -> gracefully returns inner Noop result
    let blank_ocr = Arc::new(FakeOcr {
        response: Ok("   \n\t ".to_string()),
        calls: AtomicUsize::new(0),
    });
    let cap_blank =
        OcrFallbackCaptioner::new(NoopVisionCaptioner, blank_ocr, 200).expect("cap_blank");
    let out_blank = cap_blank.caption_image(b"img", "image/png", "Step").await;
    assert_eq!(out_blank.status, CaptionStatus::Noop);
}

#[test]
fn ocr_config_and_local_engine_enforce_bounds_and_reject_invalid_model_files() {
    let mut cfg = OcrConfig::new(PathBuf::from("det.rten"), PathBuf::from("rec.rten"));
    cfg.max_ocr_chars = 0;
    assert_eq!(
        cfg.validate().expect_err("0 chars").code,
        SopIngestionErrorCode::InvalidMetadata
    );

    let mut cfg_big = OcrConfig::new(PathBuf::from("det.rten"), PathBuf::from("rec.rten"));
    cfg_big.max_model_bytes = MAX_OCR_MODEL_BYTES + 1;
    assert_eq!(
        cfg_big.validate().expect_err("huge model cap").code,
        SopIngestionErrorCode::ResourceLimitExceeded
    );

    // Missing model file
    let tmp = TempDir::new().expect("tmp");
    let missing_err = OcrsLocalEngine::from_config(OcrConfig::new(
        tmp.path().join("missing_det.rten"),
        tmp.path().join("missing_rec.rten"),
    ))
    .err()
    .expect("missing");
    assert_eq!(missing_err.code, SopIngestionErrorCode::FileNotFound);

    // Empty model file
    let empty_det = tmp.path().join("empty_det.rten");
    let valid_placeholder = tmp.path().join("rec.rten");
    fs::write(&empty_det, b"").expect("write empty");
    fs::write(&valid_placeholder, b"not-a-valid-rten-model").expect("write rec");
    let empty_err =
        OcrsLocalEngine::from_config(OcrConfig::new(empty_det, valid_placeholder.clone()))
            .err()
            .expect("empty");
    assert_eq!(empty_err.code, SopIngestionErrorCode::EmptyFile);

    // Oversized model file relative to configured max_model_bytes
    let mut small_cap = OcrConfig::new(valid_placeholder.clone(), valid_placeholder.clone());
    small_cap.max_model_bytes = 4;
    let size_err = OcrsLocalEngine::from_config(small_cap)
        .err()
        .expect("oversized");
    assert_eq!(size_err.code, SopIngestionErrorCode::ResourceLimitExceeded);

    // Corrupt .rten bytes
    let corrupt_err =
        OcrsLocalEngine::from_config(OcrConfig::new(valid_placeholder.clone(), valid_placeholder))
            .err()
            .expect("corrupt");
    assert_eq!(corrupt_err.code, SopIngestionErrorCode::CorruptFile);

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let real = tmp.path().join("real.rten");
        let link = tmp.path().join("link.rten");
        fs::write(&real, b"placeholder").expect("write real");
        symlink(&real, &link).expect("symlink");
        let sym_err = OcrsLocalEngine::from_config(OcrConfig::new(link, real))
            .err()
            .expect("symlink");
        assert_eq!(sym_err.code, SopIngestionErrorCode::InvalidPath);
    }
}

#[test]
fn cli_binary_rejects_half_configured_ocr_model_flags() {
    let tmp = TempDir::new().expect("tmp");
    let dummy_file = tmp.path().join("doc.md");
    fs::write(&dummy_file, "# Dummy SOP\n").expect("write doc");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sop-ingestion"))
        .args([
            "ingest",
            "--file",
            dummy_file.to_str().expect("utf8 path"),
            "--segment",
            "ebis",
            "--version",
            "1",
            "--output-dir",
            tmp.path().join("out").to_str().expect("utf8 out"),
            "--ocr-detection-model",
            tmp.path().join("only_det.rten").to_str().expect("utf8 det"),
        ])
        .output()
        .expect("run sop-ingestion binary");
    assert!(
        !out.status.success(),
        "half-configured OCR flags must fail closed"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(
            "--ocr-detection-model and --ocr-recognition-model must be provided together"
        ),
        "unexpected stderr: {stderr}"
    );
}
