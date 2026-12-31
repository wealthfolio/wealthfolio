#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::Request,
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
        addon_network_private_hosts: Default::default(),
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

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> Value {
    let request = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(
        status.is_success(),
        "{method} {path}: {status} {}",
        String::from_utf8_lossy(&bytes)
    );
    if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    }
}

/// The payee the transaction shows, once the background run has written it.
async fn wait_for_payee(app: &Router, activity_id: &str, expected: Option<&str>) {
    for _ in 0..100 {
        let rows = call(app, "GET", "/spending/cash-activities", None).await;
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == activity_id)
            .unwrap()
            .clone();
        if row["payee"]["id"].as_str() == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the transaction's payee never became {expected:?}");
}

/// Deleting a rule that set a payee starts a run of the rules, which takes the
/// payee away: no rule sets it any more.
#[tokio::test]
async fn deleting_a_rule_takes_away_the_payee_it_set() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let account = call(
        &app,
        "POST",
        "/accounts",
        Some(json!({
            "name": "Bank",
            "accountType": "CASH",
            "currency": "USD",
            "group": null,
            "isDefault": false,
            "isActive": true,
            "isArchived": false,
            "trackingMode": "TRANSACTIONS",
        })),
    )
    .await;
    let account_id = account["id"].as_str().unwrap();
    call(
        &app,
        "PUT",
        "/spending/settings",
        Some(json!({ "enabled": true, "accountIds": [account_id] })),
    )
    .await;
    let activity = call(
        &app,
        "POST",
        "/activities",
        Some(json!({
            "accountId": account_id,
            "activityType": "WITHDRAWAL",
            "activityDate": "2026-11-02T12:00:00Z",
            "amount": 12,
            "currency": "USD",
            "fee": 0,
            "needsReview": false,
            "notes": "CORNER CAFE 0042",
        })),
    )
    .await;
    let activity_id = activity["id"].as_str().unwrap();
    let payee = call(
        &app,
        "POST",
        "/spending/payees",
        Some(json!({ "name": "Corner Cafe" })),
    )
    .await;
    let payee_id = payee["id"].as_str().unwrap();
    let rule = call(
        &app,
        "POST",
        "/spending/rules",
        Some(json!({
            "name": "Corner Cafe",
            "pattern": "CORNER CAFE",
            "matchType": "contains",
            "payeeId": payee_id,
            "matchPayeeId": null,
            "taxonomyId": null,
            "categoryId": null,
            "activityType": null,
            "amountOp": null,
            "amountValue": null,
            "amountValue2": null,
            "priority": 0,
            "isGlobal": true,
            "accountId": null,
        })),
    )
    .await;
    wait_for_payee(&app, activity_id, Some(payee_id)).await;

    let rule_id = rule["id"].as_str().unwrap();
    call(&app, "DELETE", &format!("/spending/rules/{rule_id}"), None).await;
    wait_for_payee(&app, activity_id, None).await;
}
