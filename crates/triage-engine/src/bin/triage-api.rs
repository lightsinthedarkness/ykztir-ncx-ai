//! Thin HTTP entry point plus air-gapped `--hash-password` CLI helper (F13 P0-2 / P1-12).

use std::io::{self, BufRead};

fn run_hash_password() -> Result<(), String> {
    let stdin = io::stdin();
    let mut line = String::new();
    stdin
        .lock()
        .read_line(&mut line)
        .map_err(|err| format!("failed to read password from stdin: {err}"))?;
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if trimmed.chars().count() < 8 {
        return Err("password from stdin must be at least 8 characters".to_string());
    }
    let hash = triage_engine::Argon2Config::production()
        .hash_password(trimmed)
        .map_err(|err| err.to_string())?;
    println!("{hash}");
    Ok(())
}

async fn run_migrate_only() -> Result<(), String> {
    let url = std::env::var("TRIAGE_DATABASE_URL")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("DATABASE_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .ok_or_else(|| "TRIAGE_DATABASE_URL or DATABASE_URL is required".to_string())?;
    let db = triage_engine::Database::connect(
        &url,
        2,
        triage_engine::db::pool::DEFAULT_ACQUIRE_TIMEOUT_MS,
    )
    .await
    .map_err(|err| err.to_string())?;
    db.run_migrations().await.map_err(|err| err.to_string())?;
    println!("migrations applied");
    Ok(())
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--hash-password") {
        if let Err(error) = run_hash_password() {
            eprintln!("triage-api --hash-password: {error}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--migrate-only") {
        if let Err(error) = run_migrate_only().await {
            eprintln!("triage-api --migrate-only: {error}");
            std::process::exit(1);
        }
        return;
    }

    triage_engine::init_logging();
    if let Err(error) = triage_engine::run_api().await {
        eprintln!("triage-api: {error}");
        std::process::exit(1);
    }
}
