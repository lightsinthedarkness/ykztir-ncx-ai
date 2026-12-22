//! Read sanitized JSONL on stdin. Use a read-only Qdrant credential.
//! cargo run -p triage-engine --example retrieval_recall -- --expected-cases 41 < golden.jsonl
//! Reports retriever-only diagnostics. No chat, SQL, gap writes or release decisions.
use clap::Parser;
use serde::Deserialize;
use serde_json::{json, Value};
use sop_core::{scrub_secrets, sha256_text, SopSegment};
use sop_memory_rag::{
    MatchStatus, PointFilter, QdrantGrpcTransport, QdrantTransport, SearchRequest, SearchResponse,
    SopMemoryConfig,
};
use std::{
    collections::{BTreeMap, HashSet},
    env, io,
    num::NonZeroU32,
    process::ExitCode,
};
use triage_engine::api::{
    build_retrieval_stack, BGE_MODEL_PATH_ENV, BGE_TOKENIZER_DIR_ENV, QDRANT_API_KEY_ENV,
    QDRANT_URL_ENV,
};

const ROLE: &str = "user_kantor";
const K: usize = 5;

#[derive(Parser)]
struct Args {
    /// Required size of the input set. The golden sop_qa manifest has 41 cases.
    #[arg(long, default_value_t = 41)]
    expected_cases: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    segment: SopSegment,
    query: String,
    expected_source_doc: String,
    min_version: NonZeroU32,
}

fn basename(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or_default()
}

impl Case {
    fn matches(&self, name: &str, version: u32, active: bool, segment: SopSegment) -> bool {
        active
            && (segment == self.segment || segment == SopSegment::General)
            && basename(name) == basename(&self.expected_source_doc)
            && version >= self.min_version.get()
    }
}

fn parse(input: &str, expected: usize) -> Result<Vec<Case>, &'static str> {
    let mut ids = HashSet::new();
    let mut cases = Vec::new();
    for line in input.lines() {
        let c: Case = serde_json::from_str(line).map_err(|_| "INVALID_JSONL")?;
        if c.id.is_empty()
            || c.id.len() > 128
            || !c
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            || !ids.insert(c.id.clone())
            || c.query.trim().is_empty()
            || basename(&c.expected_source_doc).trim().is_empty()
            || [&c.query, &c.id, &c.expected_source_doc]
                .iter()
                .any(|s| scrub_secrets(s) != **s)
        {
            return Err("INVALID_OR_UNSANITIZED_CASE");
        }
        cases.push(c);
    }
    if cases.is_empty() || cases.len() != expected {
        return Err("INCOMPLETE_DATASET");
    }
    Ok(cases)
}

fn required_env(get: impl Fn(&str) -> Option<String>) -> Result<SopMemoryConfig, &'static str> {
    let read = |key: &str| {
        get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let required = |key: &str| read(key).ok_or("REAL_RETRIEVER_REQUIRED");
    required(BGE_MODEL_PATH_ENV)?;
    required(BGE_TOKENIZER_DIR_ENV)?;
    let url = required(QDRANT_URL_ENV)?;
    triage_engine::http_client::validate_local_service_url(&url)
        .map_err(|_| "INVALID_QDRANT_URL")?;
    Ok(SopMemoryConfig {
        qdrant_url: url,
        api_key: read(QDRANT_API_KEY_ENV),
        ..Default::default()
    })
}

// A target missing from the top five can still be present. Check the ACL-filtered
// index independently before scoring any request, without retaining chunk text.
async fn presence(config: &SopMemoryConfig, cases: &[Case]) -> Result<Vec<bool>, &'static str> {
    let transport = QdrantGrpcTransport::connect(config).map_err(|_| "INDEX_UNAVAILABLE")?;
    let filter = PointFilter {
        is_active: Some(true),
        role_acl_contains: Some(ROLE.into()),
        ..Default::default()
    };
    let mut present = vec![false; cases.len()];
    let mut offset = None;
    loop {
        let page = transport
            .scroll_chunks_page(&config.collection, &filter, 128, offset.clone())
            .await
            .map_err(|_| "INDEX_UNAVAILABLE")?;
        for p in page.points {
            if !p.role_acl.iter().any(|role| role == ROLE) {
                continue;
            }
            for (c, found) in cases.iter().zip(&mut present) {
                *found |= c.matches(
                    &p.source_filename,
                    p.doc_version.get(),
                    p.is_active,
                    p.segment,
                );
            }
        }
        if page.next_offset.is_none() || present.iter().all(|b| *b) {
            break;
        }
        if page.next_offset == offset {
            return Err("INVALID_INDEX_CURSOR");
        }
        offset = page.next_offset;
    }
    Ok(present)
}

fn mismatch(cases: &[Case], present: &[bool]) -> Option<Value> {
    let missing: Vec<_> = cases
        .iter()
        .zip(present)
        .filter(|(_, ok)| !**ok)
        .map(|(c, _)| &c.id)
        .collect();
    (!missing.is_empty()).then(|| {
        json!({
            "status": "CORPUS_MISMATCH", "corpus_mismatch_count": missing.len(),
            "missing_ids": missing, "measured": 0, "recall_at_5": null,
            "mrr_at_5": null, "release_pass": false
        })
    })
}

fn rank(slots: impl IntoIterator<Item = bool>) -> Option<usize> {
    slots.into_iter().take(K).position(|hit| hit).map(|i| i + 1)
}

fn require_search<E>(result: Result<SearchResponse, E>) -> Result<SearchResponse, &'static str> {
    result.map_err(|_| "SEARCH_FAILED")
}

#[derive(Default)]
struct Scores {
    n: usize,
    hits: usize,
    rr: f64,
}
impl Scores {
    fn add(&mut self, r: Option<usize>) {
        self.n += 1;
        if let Some(i) = r {
            self.hits += 1;
            self.rr += 1.0 / i as f64;
        }
    }
    fn summary(&self) -> Value {
        json!({
            "measured": self.n, "hits_at_5": self.hits,
            "recall_at_5": self.hits as f64 / self.n as f64,
            "mrr_at_5": self.rr / self.n as f64
        })
    }
}

async fn evaluate(cases: &[Case], config: &SopMemoryConfig) -> Result<Value, &'static str> {
    if let Some(report) = mismatch(cases, &presence(config, cases).await?) {
        return Ok(report);
    }
    let (retriever, _) = build_retrieval_stack().map_err(|_| "REAL_RETRIEVER_UNAVAILABLE")?;
    let mut total = Scores::default();
    let mut segments = BTreeMap::<String, Scores>::new();
    let mut rows = Vec::new();
    for c in cases {
        let req = SearchRequest {
            segment: Some(c.segment),
            top_k: K,
            include_general: true,
            include_inactive: false,
            ..SearchRequest::new(&c.query, ROLE)
        };
        let response = require_search(retriever.search(req).await)?;
        let r = match response.status {
            MatchStatus::NoSopMatch => None,
            MatchStatus::Matched => rank(response.hits.iter().map(|h| {
                c.matches(
                    &h.source_filename,
                    h.doc_version.get(),
                    h.is_active,
                    h.segment,
                )
            })),
        };
        total.add(r);
        segments
            .entry(format!("{:?}", c.segment).to_uppercase())
            .or_default()
            .add(r);
        rows.push(json!({"id":c.id,"rank":r,"hit_at_5":r.is_some(),"status":response.status}));
    }
    let mut report = total.summary();
    report["by_segment"] = Value::Object(
        segments
            .into_iter()
            .map(|(k, v)| (k, v.summary()))
            .collect(),
    );
    report["cases"] = json!(rows);
    report["status"] = json!("MEASURED");
    report["corpus_mismatch_count"] = json!(0);
    Ok(report)
}

async fn run() -> Result<Value, &'static str> {
    let args = Args::parse();
    let config = required_env(|k| env::var(k).ok())?;
    let input = io::read_to_string(io::stdin()).map_err(|_| "INPUT_ERROR")?;
    let cases = parse(&input, args.expected_cases)?;
    let mut report = evaluate(&cases, &config).await?;
    report["expected"] = json!(cases.len());
    report["input_sha256"] = json!(sha256_text(&input));
    report["role"] = json!(ROLE);
    report["release_pass"] = json!(false);
    Ok(report)
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(status) => {
            println!("{}", json!({"status":status,"release_pass":false}));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case() -> Case {
        serde_json::from_str(r#"{"id":"a","segment":"EBIS","query":"cek gejala","expected_source_doc":"manual.md","min_version":2}"#).unwrap()
    }

    #[test]
    fn only_first_five_slots_count() {
        let slots = [false, false, false, false, true, false];
        assert_eq!(rank(slots), Some(5));
        assert_eq!(rank([false, false, false, false, false, true]), None);
        assert_eq!(rank([]), None);
    }

    #[test]
    fn active_visible_version_required() {
        let c = case();
        assert!(!c.matches("manual.md", 1, true, SopSegment::Ebis));
        assert!(!c.matches("manual.md", 2, false, SopSegment::Ebis));
        assert!(!c.matches("manual.md", 3, true, SopSegment::Retail));
        assert!(c.matches("dir/manual.md", 3, true, SopSegment::General));
        assert!(c.matches(r"dir\manual.md", 2, true, SopSegment::Ebis));
    }

    #[test]
    fn missing_target_is_not_a_measured_miss() {
        let result = mismatch(&[case()], &[false]).unwrap();
        assert_eq!(result["status"], "CORPUS_MISMATCH");
        assert_eq!(result["corpus_mismatch_count"], 1);
        assert!(result["recall_at_5"].is_null());
        assert!(result["mrr_at_5"].is_null());
        assert_eq!(result["release_pass"], false);
        assert!(mismatch(&[case()], &[true]).is_none());
    }

    #[test]
    fn refuses_static_and_partial_stack() {
        assert!(required_env(|_| None).is_err());
        assert!(required_env(|key| Some(
            if key == BGE_MODEL_PATH_ENV {
                " "
            } else {
                "configured"
            }
            .into()
        ))
        .is_err());
    }

    #[test]
    fn transport_failure_invalidates_measurement() {
        assert_eq!(require_search(Err(())).unwrap_err(), "SEARCH_FAILED");
    }

    #[test]
    fn counts_misses_in_both_denominators() {
        let mut scores = Scores::default();
        scores.add(Some(5));
        scores.add(None);
        assert_eq!(scores.summary()["recall_at_5"], 0.5);
        assert_eq!(scores.summary()["mrr_at_5"], 0.1);
    }

    #[test]
    fn rejects_duplicates_incomplete_input_and_pii() {
        let line = r#"{"id":"a","segment":"GENERAL","query":"cek","expected_source_doc":"a.md","min_version":1}"#;
        assert!(parse(line, 1).is_ok());
        assert!(parse(line, 2).is_err());
        assert!(parse(&format!("{line}\n{line}"), 2).is_err());
        assert!(parse(&line.replace("cek", "a@example.invalid"), 1).is_err());
    }

    #[tokio::test]
    async fn unavailable_index_is_not_a_corpus_mismatch() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = SopMemoryConfig {
            qdrant_url: format!("http://{}", socket.local_addr().unwrap()),
            query_timeout_ms: 100,
            ..Default::default()
        };
        drop(socket);
        assert_eq!(
            evaluate(&[case()], &config).await.unwrap_err(),
            "INDEX_UNAVAILABLE"
        );
    }
}
