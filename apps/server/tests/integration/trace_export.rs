#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Runs the real server against a collector in this process.

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{body::Bytes, extract::State, response::Redirect, routing::post, Router};
use opentelemetry_proto::tonic::{
    collector::trace::v1::ExportTraceServiceRequest, trace::v1::Span,
};
use prost::Message;
use serde_json::{json, Value};
use tempfile::TempDir;

type Exports = Arc<Mutex<Vec<Bytes>>>;

/// Stops the server also when a test fails.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    process: Process,
    url: String,
    _data: TempDir,
}

impl Server {
    async fn start(collector: Option<&str>) -> Self {
        let data = tempfile::tempdir().unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_wealthfolio-server"));
        command
            .env_clear()
            .env("WF_LISTEN_ADDR", "127.0.0.1:0")
            .env("WF_DB_PATH", data.path().join("app.db"))
            .env("WF_SECRET_KEY", "!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!")
            .env("WF_AUTH_REQUIRED", "false")
            // A long delay, so that only the flush on stop can deliver.
            .env("OTEL_BSP_SCHEDULE_DELAY", "600000")
            .current_dir(data.path())
            .stdout(Stdio::piped());
        if let Some(collector) = collector {
            command.env("OTEL_EXPORTER_OTLP_ENDPOINT", collector);
        }
        let mut process = Process(command.spawn().unwrap());
        let mut lines = BufReader::new(process.0.stdout.take().unwrap()).lines();
        let address = lines
            .find_map(|line| Some(line.unwrap().split_once("Listening on ")?.1.to_string()))
            .expect("the server must start");
        // Keep reading, or a full pipe would block the server.
        std::thread::spawn(move || lines.for_each(drop));
        Self {
            process,
            url: format!("http://{}/api/v1", address.trim()),
            _data: data,
        }
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let response = reqwest::Client::new()
            .post(format!("{}{path}", self.url))
            .header(
                "traceparent",
                "00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01",
            )
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{path}: {response:?}");
        response.json().await.unwrap()
    }

    /// Sends SIGTERM and returns the exit code and how long stopping took.
    async fn stop(mut self) -> (Option<i32>, Duration) {
        let started = Instant::now();
        let id = self.process.0.id().to_string();
        assert!(Command::new("kill").arg(id).status().unwrap().success());
        let status = tokio::task::spawn_blocking(move || self.process.0.wait().unwrap())
            .await
            .unwrap();
        (status.code(), started.elapsed())
    }
}

/// A collector that keeps what it receives.
async fn collector() -> (String, Exports) {
    let exports = Exports::default();
    let router = Router::new()
        .route(
            "/v1/traces",
            post(|State(exports): State<Exports>, body: Bytes| async move {
                exports.lock().unwrap().push(body);
            }),
        )
        .with_state(exports.clone());
    (serve(router).await, exports)
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

fn account(name: &str) -> Value {
    json!({
        "name": name, "accountType": "SECURITIES", "currency": "USD",
        "isDefault": false, "isActive": true, "isArchived": false,
        "trackingMode": "TRANSACTIONS"
    })
}

#[tokio::test]
async fn stopping_sends_the_spans_of_requests_without_their_data() {
    let (collector, exports) = collector().await;
    let server = Server::start(Some(&collector)).await;
    let created = server.post("/accounts", account("Secret Savings")).await;
    let id = created["id"].as_str().unwrap().to_string();
    let filter = json!({ "filter": { "type": "account", "accountId": id } });
    server.post("/holdings/list/query", filter.clone()).await;
    server.post("/allocations/query", filter).await;
    let (code, _) = server.stop().await;
    assert_eq!(code, Some(143), "stops as SIGTERM would have");

    let exports = exports.lock().unwrap();
    let spans: Vec<Span> = exports
        .iter()
        .map(|body| ExportTraceServiceRequest::decode(body.clone()).unwrap())
        .flat_map(|request| request.resource_spans)
        .flat_map(|resource| resource.scope_spans)
        .flat_map(|scope| scope.spans)
        .collect();
    let names: Vec<&str> = spans.iter().map(|span| span.name.as_str()).collect();
    let find = |name: &str| {
        spans
            .iter()
            .find(|span| span.name == name)
            .unwrap_or_else(|| panic!("no {name} in {names:?}"))
    };

    // Work on the blocking pool and on the database writer stays in the trace.
    let http = find("POST /api/v1/holdings/list/query");
    assert_eq!(
        hex::encode(&http.trace_id),
        "0af7651916cd43dd8448eb211c80319c"
    );
    assert_eq!(hex::encode(&http.parent_span_id), "b7ad6b7169203331");
    let load = spans
        .iter()
        .find(|span| span.name == "holdings.load" && span.parent_span_id == http.span_id)
        .unwrap_or_else(|| panic!("{names:?}"));
    assert!(spans
        .iter()
        .any(|span| { span.parent_span_id == load.span_id && span.name.starts_with("SELECT ") }));
    let insert = find("INSERT accounts");
    let write = spans
        .iter()
        .find(|span| span.span_id == insert.parent_span_id)
        .unwrap();
    assert_eq!(write.name, "db.write");
    assert_eq!(write.parent_span_id, find("POST /api/v1/accounts").span_id);

    for body in exports.iter() {
        let text = String::from_utf8_lossy(body);
        for value in ["Secret", id.as_str(), "binds", "PRAGMA key"] {
            assert!(!text.contains(value), "{value} was exported");
        }
    }
}

#[tokio::test]
async fn traces_do_not_follow_a_redirect_to_another_host() {
    let (elsewhere, exports) = collector().await;
    let asked = Arc::new(Mutex::new(0));
    let redirect = Router::new().route(
        "/v1/traces",
        post({
            let asked = asked.clone();
            move || async move {
                *asked.lock().unwrap() += 1;
                Redirect::temporary(&format!("{elsewhere}/v1/traces"))
            }
        }),
    );
    let server = Server::start(Some(&serve(redirect).await)).await;
    server.post("/accounts", account("Plain")).await;
    let (code, _) = server.stop().await;
    assert_eq!(code, Some(143));
    assert!(*asked.lock().unwrap() > 0, "the collector was not asked");
    assert!(exports.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_collector_that_never_answers_delays_neither_requests_nor_stopping() {
    // Accepts connections and says nothing.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let collector = format!("http://{}", silent.local_addr().unwrap());
    let server = Server::start(Some(&collector)).await;
    let started = Instant::now();
    for index in 0..20 {
        server
            .post("/accounts", account(&format!("Account {index}")))
            .await;
    }
    assert!(started.elapsed() < Duration::from_secs(8));
    let (code, stopping) = server.stop().await;
    assert_eq!(code, Some(143));
    // The three-second limit, and time for the process to end.
    assert!(stopping < Duration::from_secs(5), "{stopping:?}");
}

#[tokio::test]
async fn without_an_endpoint_signals_keep_their_default_effect() {
    let server = Server::start(None).await;
    server.post("/accounts", account("Plain")).await;
    let (code, _) = server.stop().await;
    assert_eq!(code, None, "killed by the signal");
}
