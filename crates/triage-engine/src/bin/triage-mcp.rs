//! Thin stdio MCP entry point; configuration, principal and tools live in the library.

#[tokio::main]
async fn main() {
    if let Err(error) = triage_engine::mcp::run_mcp().await {
        eprintln!("triage-mcp: {error}");
        std::process::exit(1);
    }
}
