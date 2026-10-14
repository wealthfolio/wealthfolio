#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use tempfile::tempdir;
use tower::ServiceExt;
use wealthfolio_server::{api::app_router, build_state, config::Config};

fn test_config(db_path: String, addons_root: String) -> Config {
    Config {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        db_path,
        cors_allow: vec!["*".to_string()],
        request_timeout: Duration::from_secs(30),
        static_dir: "dist".to_string(),
        addons_root,
        raw_secret_key: vec![7; 32],
        secrets_encryption_key: [7; 32],
        database_key: [9; 32],
        db_encryption_required: false,
        auth: None,
        oidc: None,
        mcp_enabled: false,
        mcp_audit_enabled: true,
        mcp_allowed_hosts: None,
        addon_network_private_hosts: Default::default(),
    }
}

/// A CSV import sends all rows in one request. A few thousand rows exceed
/// axum's 2 MB default body limit, which used to reject the whole import.
#[tokio::test]
async fn import_check_accepts_bodies_larger_than_the_default_limit() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let row = r#"{"date":"2024-01-02","symbol":"","activityType":"DEPOSIT","currency":"EUR","amount":"10","accountId":"missing","isDraft":false,"isValid":true,"comment":"PADDING"}"#
        .replace("PADDING", &"x".repeat(1000));
    let rows = vec![row; 3_000].join(",");
    let body = format!(r#"{{"activities":[{rows}]}}"#);
    assert!(body.len() > 2 * 1024 * 1024);

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/activities/import/check")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_ne!(
        response.status(),
        413,
        "import body was rejected as too large"
    );
}

/// The web runtime uploads the statement as a multipart file, as it does for
/// `parse_statement`, so a file over the default limit reaches the interpreter.
#[tokio::test]
async fn interpret_statement_reads_a_multipart_statement() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let row = format!("2026-01-15,Deposit,100.50,{}\n", "x".repeat(1000));
    let csv = format!("Date,Type,Amount,Memo\n{}", row.repeat(3_000));
    assert!(csv.len() > 2 * 1024 * 1024);
    let request = r#"{"parseConfig":{"delimiter":","},"mapping":{"fieldMappings":{"date":"Date","activityType":"Type","amount":"Amount"},"activityMappings":{"DEPOSIT":["Deposit"]}},"timezone":"UTC"}"#;
    let boundary = "wf-test-boundary";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"statement.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"request\"\r\n\r\n{request}\r\n\
         --{boundary}--\r\n"
    );

    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/activities/import/interpret")
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let result: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let activities = result["activities"].as_array().unwrap();
    assert_eq!(activities.len(), 3_000);
    assert_eq!(activities[0]["activityType"], "DEPOSIT");
    assert_eq!(activities[0]["amount"], "100.50");
    assert_eq!(activities[0]["date"], "2026-01-15T00:00:00.000Z");
}
