use clap::{Parser, Subcommand, ValueEnum};
use sop_core::{SopSegment, SourceType};
use sop_ingestion::assets::LocalFsAssetStore;
use sop_ingestion::chunker::ChunkerConfig;
use sop_ingestion::parser::ResourceLimits;
use sop_ingestion::pipeline::{IngestRequest, SopIngestionPipeline};
use sop_ingestion::vision::{NoopVisionCaptioner, OpenAiCompatibleVisionCaptioner, VisionConfig};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::process::ExitCode;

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
    },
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
        } => {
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

            let res = if let Some(endpoint) = vision_endpoint {
                let cfg = VisionConfig::local_default(endpoint, vision_model);
                match OpenAiCompatibleVisionCaptioner::try_new(cfg).await {
                    Ok(v) => {
                        let pipe = SopIngestionPipeline::new(
                            store,
                            v,
                            ResourceLimits::default(),
                            ChunkerConfig::default(),
                        );
                        pipe.ingest_document(req).await
                    }
                    Err(e) => Err(e),
                }
            } else {
                let pipe = SopIngestionPipeline::new(
                    store,
                    NoopVisionCaptioner,
                    ResourceLimits::default(),
                    ChunkerConfig::default(),
                );
                pipe.ingest_document(req).await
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
