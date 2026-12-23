//! Exercise the real batch processor against an isolated local OTLP receiver.
//! Keep this test in its own process because init_telemetry installs a global provider.

use opentelemetry::trace::{Span, Tracer};
use triage_engine::telemetry::{init_telemetry, TelemetryConfig};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telemetry_delivers_a_protobuf_span_on_shutdown() {
    let receiver = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/traces"))
        .and(header("content-type", "application/x-protobuf"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&receiver)
        .await;
    let guard = init_telemetry(&TelemetryConfig {
        otlp_endpoint: Some(format!("{}/v1/traces", receiver.uri())),
        ..TelemetryConfig::default()
    })
    .expect("local OTLP exporter");
    opentelemetry::global::tracer("triage-engine")
        .start("triage.turn")
        .end();
    tokio::task::spawn_blocking(move || drop(guard))
        .await
        .expect("flush worker");
    let requests = receiver.received_requests().await.expect("recorded posts");
    assert_eq!(requests.len(), 1);
    assert!(requests[0]
        .body
        .windows(b"triage.turn".len())
        .any(|w| w == b"triage.turn"));
}
