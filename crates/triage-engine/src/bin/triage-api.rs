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
    if trimmed.is_empty() {
        return Err("password from stdin must not be empty".to_string());
    }
    let hash = triage_engine::Argon2Config::production()
        .hash_password(trimmed)
        .map_err(|err| err.to_string())?;
    println!("{hash}");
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

    triage_engine::init_logging();
    if let Err(error) = triage_engine::run_api().await {
        eprintln!("triage-api: {error}");
        std::process::exit(1);
    }
}
