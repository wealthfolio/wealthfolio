//! Opt-in trace export for the operator of this server.
//!
//! This is not usage telemetry: nothing is sent unless the operator names their
//! own OTLP collector in `OTEL_EXPORTER_OTLP_ENDPOINT`, and nothing is ever sent
//! to the Wealthfolio project. See `docs/self-host/tracing.md`.

use std::time::Duration;

use axum::{
    extract::{MatchedPath, Request},
    http::{HeaderMap, Method},
    middleware::Next,
    response::Response,
};
use opentelemetry::{
    propagation::TextMapPropagator,
    trace::{TraceContextExt, TracerProvider},
    Context, Key,
};
use opentelemetry_http::HeaderExtractor;
use opentelemetry_sdk::{
    propagation::TraceContextPropagator,
    trace::{SdkTracerProvider, Tracer},
    Resource,
};
use tracing::{debug_span, field, span_enabled, Instrument, Level, Metadata, Subscriber};
use tracing_opentelemetry::{OpenTelemetryLayer, OpenTelemetrySpanExt};
use tracing_subscriber::{
    filter::{filter_fn, FilterExt, LevelFilter},
    registry::LookupSpan,
    Layer,
};
use wealthfolio_core::trace::TRACE_TARGET;

const DEFAULT_SERVICE_NAME: &str = "wealthfolio-server";
/// Longest that stopping the server waits for the collector.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(3);

/// The configured exporter, or why there is none.
pub(crate) enum Export {
    Off,
    /// Asked for, but the settings can't be used. The server runs without it.
    Invalid(String),
    On(SdkTracerProvider),
}

/// Reads the standard `OTEL_*` variables. The SDK reads the rest itself:
/// headers, timeout, sampler, batch and resource settings.
pub(crate) fn export_from_env() -> Export {
    if let Some(reason) = match requested(|name| std::env::var(name).ok()) {
        Ok(true) => None,
        Ok(false) => return Export::Off,
        Err(reason) => Some(reason),
    } {
        return Export::Invalid(reason);
    }
    match opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .build()
    {
        Ok(exporter) => Export::On(
            SdkTracerProvider::builder()
                .with_batch_exporter(exporter)
                .with_resource(resource())
                .build(),
        ),
        Err(error) => Export::Invalid(error.to_string()),
    }
}

fn requested(var: impl Fn(&str) -> Option<String>) -> Result<bool, String> {
    let var = |name: &str| {
        var(name)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let endpoint =
        var("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT").or_else(|| var("OTEL_EXPORTER_OTLP_ENDPOINT"));
    if endpoint.is_none()
        || var("OTEL_SDK_DISABLED").is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        return Ok(false);
    }
    match var("OTEL_TRACES_EXPORTER").as_deref() {
        None | Some("otlp") => {}
        Some("none") => return Ok(false),
        Some(_) => return Err("OTEL_TRACES_EXPORTER supports only otlp and none".into()),
    }
    match var("OTEL_EXPORTER_OTLP_TRACES_PROTOCOL")
        .or_else(|| var("OTEL_EXPORTER_OTLP_PROTOCOL"))
        .as_deref()
    {
        None | Some("http/protobuf") => Ok(true),
        Some(_) => Err("OTEL_EXPORTER_OTLP_PROTOCOL supports only http/protobuf".into()),
    }
}

fn resource() -> Resource {
    let version = opentelemetry::KeyValue::new("service.version", env!("CARGO_PKG_VERSION"));
    let from_env = Resource::builder().with_attribute(version.clone()).build();
    let named = from_env
        .get(&Key::from_static_str("service.name"))
        .is_some_and(|name| !name.as_str().starts_with("unknown_service"));
    if named {
        return from_env;
    }
    Resource::builder()
        .with_attribute(version)
        .with_service_name(DEFAULT_SERVICE_NAME)
        .build()
}

/// Sends spans marked for export, and nothing else: not log lines, and not the
/// spans of libraries, whose fields this project doesn't control.
pub(crate) fn layer<S>(provider: &SdkTracerProvider) -> impl Layer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    let layer: OpenTelemetryLayer<S, Tracer> =
        tracing_opentelemetry::layer().with_tracer(provider.tracer(DEFAULT_SERVICE_NAME));
    layer
        .with_location(false)
        .with_threads(false)
        .with_target(false)
        .with_tracked_inactivity(false)
        .with_filter(filter_fn(is_exported).and(LevelFilter::TRACE))
}

fn is_exported(metadata: &Metadata<'_>) -> bool {
    metadata.is_span() && metadata.target() == TRACE_TARGET
}

/// Traces one API request. The span ends when the response starts, so event
/// streams don't stay open.
pub(crate) async fn trace_request(request: Request, next: Next) -> Response {
    if !span_enabled!(target: TRACE_TARGET, Level::DEBUG) {
        return next.run(request).await;
    }
    // The route template, never the path: paths carry identifiers.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_string());
    if route.as_deref().is_some_and(is_probe) {
        return next.run(request).await;
    }
    let method = method_name(request.method());
    let span = debug_span!(
        target: TRACE_TARGET,
        "http.request",
        otel.name = match &route {
            Some(route) => format!("{method} {route}"),
            None => method.to_string(),
        },
        otel.kind = "server",
        otel.status_code = field::Empty,
        http.request.method = method,
        http.route = route,
        http.response.status_code = field::Empty,
    );
    if let Some(parent) = remote_parent(request.headers()) {
        // Fails only without an export layer, when there is nothing to link.
        let _ = span.set_parent(parent);
    }
    let response = next.run(request).instrument(span.clone()).await;
    let status = response.status();
    span.record("http.response.status_code", i64::from(status.as_u16()));
    if status.is_server_error() {
        span.record("otel.status_code", "ERROR");
    }
    response
}

/// Health checks run every few seconds and would bury the requests of interest.
fn is_probe(route: &str) -> bool {
    matches!(route, "/api/v1/healthz" | "/api/v1/readyz")
}

/// A client can send any word as the method.
fn method_name(method: &Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => "_OTHER",
    }
}

/// The caller's span, from a W3C `traceparent` header.
fn remote_parent(headers: &HeaderMap) -> Option<Context> {
    let context = TraceContextPropagator::new()
        .extract_with_context(&Context::new(), &HeaderExtractor(headers));
    let valid = context.span().span_context().is_valid();
    valid.then_some(context)
}

/// Resolves when the process is asked to stop, with the exit code to use.
pub(crate) async fn stop_signal() -> i32 {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            return tokio::select! {
                _ = terminate.recv() => 128 + 15,
                _ = tokio::signal::ctrl_c() => 128 + 2,
            };
        }
    }
    if tokio::signal::ctrl_c().await.is_err() {
        // No handler was installed, so the signal still stops the process.
        std::future::pending::<()>().await;
    }
    128 + 2
}

/// Sends the spans still queued, waiting at most [`FLUSH_TIMEOUT`].
pub(crate) async fn flush(provider: SdkTracerProvider) {
    let stopped =
        tokio::task::spawn_blocking(move || provider.shutdown_with_timeout(FLUSH_TIMEOUT)).await;
    if !matches!(stopped, Ok(Ok(()))) {
        tracing::warn!("Some traces were not sent before stopping");
    }
}

/// Ends the process as the signal would have, without exit handlers: those race
/// database connections that are still open on other threads.
pub(crate) fn exit(code: i32) -> ! {
    #[cfg(unix)]
    signal_hook::low_level::exit(code);
    #[cfg(not(unix))]
    std::process::exit(code)
}

#[cfg(test)]
mod tests;
