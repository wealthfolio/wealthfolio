#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Bulk budget target writes (`POST /api/v1/spending/budget/targets/bulk` and
//! `/bulk-delete`): a refused batch is a client error and changes nothing.
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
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
    }
}

async fn send(app: &Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn set_targets(app: &Router, period: &str, targets: Value) -> (StatusCode, Value) {
    send(
        app,
        "/api/v1/spending/budget/targets/bulk",
        json!({ "periodKey": period, "targets": targets }),
    )
    .await
}

/// The targets stored for a period, as `(categoryId, amount)` pairs.
async fn stored(app: &Router, period: &str) -> Vec<(Value, Value)> {
    let (status, targets) = set_targets(app, period, json!([])).await;
    assert_eq!(status, StatusCode::OK, "{targets}");
    let mut pairs: Vec<_> = targets
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (t["categoryId"].clone(), t["amount"].clone()))
        .collect();
    pairs.sort_by_key(|(category, _)| category.to_string());
    pairs
}

async fn saved_id(app: &Router, period: &str, category: &str, amount: &str) -> String {
    let (status, targets) = set_targets(
        app,
        period,
        json!([{ "targetType": "category", "categoryId": category, "amount": amount }]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{targets}");
    targets[0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn deleting_a_target_of_another_month_is_a_bad_request_and_deletes_nothing() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let october = saved_id(&app, "2026-10", "cat_housing", "1200").await;
    let november = saved_id(&app, "2026-11", "cat_housing", "1250").await;

    let (status, body) = send(
        &app,
        "/api/v1/spending/budget/targets/bulk-delete",
        json!({ "periodKey": "2026-10", "ids": [october, november] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(stored(&app, "2026-10").await.len(), 1);
    assert_eq!(stored(&app, "2026-11").await.len(), 1);

    let (status, body) = send(
        &app,
        "/api/v1/spending/budget/targets/bulk-delete",
        json!({ "periodKey": "2026-10", "ids": [october] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(stored(&app, "2026-10").await.is_empty());
}

#[tokio::test]
async fn a_target_with_fields_of_the_other_type_rejects_the_whole_batch() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    saved_id(&app, "2026-10", "cat_housing", "1200").await;
    let before = stored(&app, "2026-10").await;

    for conflicting in [
        json!({ "targetType": "category", "categoryId": "cat_housing",
                "groupId": "any-group", "amount": "900" }),
        json!({ "targetType": "group_buffer", "groupId": "any-group",
                "categoryId": "cat_housing", "amount": "50" }),
        json!({ "targetType": "group_buffer", "groupId": "any-group",
                "taxonomyId": "spending_categories", "amount": "50" }),
    ] {
        let (status, body) = set_targets(
            &app,
            "2026-10",
            json!([
                { "targetType": "category", "categoryId": "cat_groceries", "amount": "300" },
                conflicting,
            ]),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(stored(&app, "2026-10").await, before);
    }
}
