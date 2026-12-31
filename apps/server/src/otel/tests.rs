use super::*;
use axum::{body::Body, routing::get, Router};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SpanData};
use tower::ServiceExt;
use tracing_subscriber::prelude::*;

fn requested_with(vars: &[(&str, &str)]) -> Result<bool, String> {
    requested(|name| {
        vars.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.to_string())
    })
}

#[test]
fn export_needs_an_endpoint() {
    let endpoint = ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://collector:4318");
    let traces = ("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "http://collector/x");
    assert_eq!(requested_with(&[]), Ok(false));
    assert_eq!(
        requested_with(&[("OTEL_TRACES_EXPORTER", "otlp"), ("OTEL_SERVICE_NAME", "x")]),
        Ok(false)
    );
    assert_eq!(requested_with(&[(endpoint.0, " ")]), Ok(false));
    assert_eq!(requested_with(&[endpoint]), Ok(true));
    assert_eq!(requested_with(&[traces]), Ok(true));
    assert_eq!(
        requested_with(&[endpoint, ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf")]),
        Ok(true)
    );
    for off in [
        ("OTEL_SDK_DISABLED", "TRUE"),
        ("OTEL_TRACES_EXPORTER", "none"),
    ] {
        assert_eq!(requested_with(&[endpoint, off]), Ok(false));
    }
    for unsupported in [
        ("OTEL_EXPORTER_OTLP_PROTOCOL", "grpc"),
        ("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL", "http/json"),
        ("OTEL_TRACES_EXPORTER", "zipkin"),
    ] {
        assert!(requested_with(&[endpoint, unsupported]).is_err());
    }
}

#[test]
fn the_send_timeout_follows_the_standard_variables() {
    let all = ("OTEL_EXPORTER_OTLP_TIMEOUT", "2000");
    let traces = ("OTEL_EXPORTER_OTLP_TRACES_TIMEOUT", "500");
    let invalid = ("OTEL_EXPORTER_OTLP_TRACES_TIMEOUT", "soon");
    for (vars, expected) in [
        (vec![], 10_000),
        (vec![all], 2000),
        (vec![all, traces], 500),
        (vec![all, invalid], 2000),
    ] {
        let timeout = send_timeout(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        });
        assert_eq!(timeout, Duration::from_millis(expected), "{vars:?}");
    }
}

#[test]
fn flushing_does_not_wait_for_a_busy_blocking_pool() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    let (release, busy) = std::sync::mpsc::channel::<()>();
    runtime.spawn_blocking(move || busy.recv());
    let provider = SdkTracerProvider::builder()
        .with_batch_exporter(InMemorySpanExporter::default())
        .build();
    let flushed = runtime
        .block_on(async { tokio::time::timeout(FLUSH_TIMEOUT / 2, flush(provider.clone())).await });
    drop(release);
    assert!(flushed.is_ok());
    assert!(provider.shutdown().is_err(), "already shut down");
}

/// The spans exported for one request to a small router.
async fn exported(request: Request) -> Vec<SpanData> {
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    // The log output turns every span on, as it can in production.
    let subscriber = tracing_subscriber::registry()
        .with(layer(&provider))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::sink));
    let _default = tracing::subscriber::set_default(subscriber);

    let router = Router::new()
        .route(
            "/api/v1/accounts/{id}",
            get(|| async {
                tracing::info!("log line with a secret-value");
                tracing::info_span!("library", path = "secret-value")
                    .in_scope(|| tracing::error!("secret-value"));
                let _step = wealthfolio_core::child_span!("step", count = 3).entered();
            }),
        )
        .route(
            "/api/v1/fails",
            get(|| async { axum::http::StatusCode::INTERNAL_SERVER_ERROR }),
        )
        .route("/api/v1/healthz", get(|| async {}))
        .layer(axum::middleware::from_fn(trace_request));
    router.oneshot(request).await.unwrap();
    exporter.get_finished_spans().unwrap()
}

fn request(uri: &str) -> axum::http::request::Builder {
    Request::builder().uri(uri)
}

fn attribute(span: &SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key.as_str() == key)
        .map(|attribute| attribute.value.to_string())
}

#[tokio::test]
async fn a_request_exports_its_route_and_steps_but_no_values() {
    let spans = exported(
        request("/api/v1/accounts/secret-value?token=secret-value")
            .header("cookie", "secret-value")
            .header("authorization", "Bearer secret-value")
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    let [step, http] = spans.as_slice() else {
        panic!("{spans:?}");
    };
    assert_eq!(http.name, "GET /api/v1/accounts/{id}");
    assert_eq!(
        attribute(http, "http.route").as_deref(),
        Some("/api/v1/accounts/{id}")
    );
    assert_eq!(
        attribute(http, "http.response.status_code").as_deref(),
        Some("200")
    );
    assert_eq!(step.name, "step");
    assert_eq!(step.parent_span_id, http.span_context.span_id());
    assert!(!format!("{spans:?}").contains("secret-value"));
}

#[tokio::test]
async fn a_request_joins_the_callers_trace() {
    let spans = exported(
        request("/api/v1/accounts/1")
            .header(
                "traceparent",
                "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
            )
            .header("tracestate", "vendor=secret-value")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let http = spans.last().unwrap();
    assert_eq!(
        http.span_context.trace_id().to_string(),
        "0af7651916cd43dd8448eb211c80319c"
    );
    assert_eq!(http.parent_span_id.to_string(), "b7ad6b7169203331");
    assert!(!format!("{spans:?}").contains("secret-value"));
}

#[tokio::test]
async fn an_invalid_traceparent_starts_a_new_trace() {
    let spans = exported(
        request("/api/v1/accounts/1")
            .header("traceparent", "00-secret-value")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    let http = spans.last().unwrap();
    assert!(http.span_context.is_valid());
    assert_eq!(http.parent_span_id, opentelemetry::SpanId::INVALID);
}

#[tokio::test]
async fn server_errors_are_marked_and_probes_are_skipped() {
    let failed = exported(request("/api/v1/fails").body(Body::empty()).unwrap()).await;
    assert!(matches!(
        failed[0].status,
        opentelemetry::trace::Status::Error { .. }
    ));
    let probe = exported(request("/api/v1/healthz").body(Body::empty()).unwrap()).await;
    assert!(probe.is_empty());
}
