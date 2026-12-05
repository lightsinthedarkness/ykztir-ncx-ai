use async_trait::async_trait;
use clap::{Parser, Subcommand, ValueEnum};
use sop_core::{SopSegment, SourceType};
use sop_ingestion::assets::LocalFsAssetStore;
use sop_ingestion::chunker::ChunkerConfig;
use sop_ingestion::ocr::{OcrConfig, OcrFallbackCaptioner, OcrsLocalEngine, DEFAULT_MAX_OCR_CHARS};
use sop_ingestion::parser::ResourceLimits;
use sop_ingestion::pipeline::{IngestRequest, SopIngestionPipeline};
use sop_ingestion::vision::{
    CaptionResult, NoopVisionCaptioner, OpenAiCompatibleVisionCaptioner, VisionCaptioner,
    VisionConfig,
};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

#[derive(Parser, Debug)]
#[command(
    name = "sop-ingestion",
    about = "Multimodal Pure-Rust SOP & Domain Pack ingestion CLI (MO NCX)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Ingest a single SOP or domain-pack document and emit scrubbed ingest_result.json
    Ingest {
        #[arg(long)]
        file: PathBuf,
        #[arg(long, value_enum, ignore_case = true)]
        segment: CliSegment,
        #[arg(long)]
        version: NonZeroU32,
        #[arg(long, value_enum, ignore_case = true, default_value_t = CliSourceType::Sop)]
        source_type: CliSourceType,
        #[arg(long)]
        doc_id: Option<String>,
        #[arg(long)]
        output_dir: PathBuf,
        #[arg(long)]
        vision_endpoint: Option<String>,
        #[arg(long, default_value = "Qwen/Qwen2.5-VL-7B-Instruct")]
        vision_model: String,
        /// Optional path to local ocrs text-detection .rten model (must pair with --ocr-recognition-model)
        #[arg(long)]
        ocr_detection_model: Option<PathBuf>,
        /// Optional path to local ocrs text-recognition .rten model (must pair with --ocr-detection-model)
        #[arg(long)]
        ocr_recognition_model: Option<PathBuf>,
    },
}

enum CliCaptioner {
    Noop(NoopVisionCaptioner),
    Vlm(OpenAiCompatibleVisionCaptioner),
    NoopWithOcr(OcrFallbackCaptioner<NoopVisionCaptioner, OcrsLocalEngine>),
    VlmWithOcr(OcrFallbackCaptioner<OpenAiCompatibleVisionCaptioner, OcrsLocalEngine>),
}

#[async_trait]
impl VisionCaptioner for CliCaptioner {
    async fn caption_image(
        &self,
        image_bytes: &[u8],
        mime_type: &str,
        context_hint: &str,
    ) -> CaptionResult {
        match self {
            Self::Noop(c) => c.caption_image(image_bytes, mime_type, context_hint).await,
            Self::Vlm(c) => c.caption_image(image_bytes, mime_type, context_hint).await,
            Self::NoopWithOcr(c) => c.caption_image(image_bytes, mime_type, context_hint).await,
            Self::VlmWithOcr(c) => c.caption_image(image_bytes, mime_type, context_hint).await,
        }
    }

    fn reset_circuit_breaker(&self) {
        match self {
            Self::Noop(c) => c.reset_circuit_breaker(),
            Self::Vlm(c) => c.reset_circuit_breaker(),
            Self::NoopWithOcr(c) => c.reset_circuit_breaker(),
            Self::VlmWithOcr(c) => c.reset_circuit_breaker(),
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliSegment {
    Ebis,
    Retail,
    Wibs,
    General,
}

impl From<CliSegment> for SopSegment {
    fn from(s: CliSegment) -> Self {
        match s {
            CliSegment::Ebis => Self::Ebis,
            CliSegment::Retail => Self::Retail,
            CliSegment::Wibs => Self::Wibs,
            CliSegment::General => Self::General,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum CliSourceType {
    Sop,
    DomainPack,
}

impl From<CliSourceType> for SourceType {
    fn from(s: CliSourceType) -> Self {
        match s {
            CliSourceType::Sop => Self::Sop,
            CliSourceType::DomainPack => Self::DomainPack,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Commands::Ingest {
            file,
            segment,
            version,
            source_type,
            doc_id,
            output_dir,
            vision_endpoint,
            vision_model,
            ocr_detection_model,
            ocr_recognition_model,
        } => {
            let ocr_engine = match (ocr_detection_model, ocr_recognition_model) {
                (None, None) => None,
                (Some(_), None) | (None, Some(_)) => {
                    eprintln!("--ocr-detection-model and --ocr-recognition-model must be provided together");
                    return ExitCode::FAILURE;
                }
                (Some(det), Some(rec)) => {
                    match OcrsLocalEngine::from_config(OcrConfig::new(det, rec)) {
                        Ok(engine) => Some(Arc::new(engine)),
                        Err(e) => {
                            eprintln!("failed to initialize local OCR engine: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                }
            };
            if let Err(e) = tokio::fs::create_dir_all(&output_dir).await {
                eprintln!("failed to create output_dir: {e}");
                return ExitCode::FAILURE;
            }
            let assets_dir = output_dir.join("assets");
            let store = LocalFsAssetStore::new(&assets_dir);
            let req = IngestRequest {
                file_path: file,
                segment: segment.into(),
                doc_version: version,
                source_type: source_type.into(),
                doc_id_override: doc_id,
            };

            let captioner_res: Result<CliCaptioner, sop_core::SopIngestionError> =
                if let Some(endpoint) = vision_endpoint {
                    let cfg = VisionConfig::local_default(endpoint, vision_model);
                    OpenAiCompatibleVisionCaptioner::try_new(cfg)
                        .await
                        .and_then(|v| match ocr_engine {
                            Some(ocr) => OcrFallbackCaptioner::new(v, ocr, DEFAULT_MAX_OCR_CHARS)
                                .map(CliCaptioner::VlmWithOcr),
                            None => Ok(CliCaptioner::Vlm(v)),
                        })
                } else {
                    match ocr_engine {
                        Some(ocr) => OcrFallbackCaptioner::new(
                            NoopVisionCaptioner,
                            ocr,
                            DEFAULT_MAX_OCR_CHARS,
                        )
                        .map(CliCaptioner::NoopWithOcr),
                        None => Ok(CliCaptioner::Noop(NoopVisionCaptioner)),
                    }
                };

            let res = match captioner_res {
                Ok(captioner) => {
                    let pipe = SopIngestionPipeline::new(
                        store,
                        captioner,
                        ResourceLimits::default(),
                        ChunkerConfig::default(),
                    );
                    pipe.ingest_document(req).await
                }
                Err(e) => Err(e),
            };

            match res {
                Ok(result) => {
                    let json_path = output_dir.join("ingest_result.json");
                    match serde_json::to_string_pretty(&result) {
                        Ok(json) => {
                            if let Err(e) = tokio::fs::write(&json_path, json).await {
                                eprintln!("failed to write ingest_result.json: {e}");
                                return ExitCode::FAILURE;
                            }
                            println!(
                                "OK doc_id={} chunks={} assets={} out={}",
                                result.metadata.doc_id,
                                result.chunks.len(),
                                result.assets.len(),
                                json_path.display()
                            );
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("failed to serialize IngestResult: {e}");
                            ExitCode::FAILURE
                        }
                    }
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}
