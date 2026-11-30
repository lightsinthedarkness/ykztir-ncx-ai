//! Thin HTTP entry point; configuration, telemetry and the router live in the library.

#[tokio::main]
async fn main() {
    if let Err(error) = triage_engine::run_api().await {
        eprintln!("triage-api: {error}");
        std::process::exit(1);
    }
}
