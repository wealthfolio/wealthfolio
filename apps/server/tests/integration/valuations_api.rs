#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use serde_json::{json, Value};
use tempfile::tempdir;
use tower::ServiceExt;
use wealthfolio_core::{
    portfolio::coordinator::{PortfolioJobRequest, SilentObserver},
    quotes::MarketSyncMode,
};
use wealthfolio_server::{api::app_router, build_state, config::Config};

async fn send(app: &axum::Router, method: &str, uri: &str, body: Value) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1{uri}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(
        status.is_success(),
        "{uri}: {status} {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

/// Investment screens and add-ons read valuations without credit cards; only a
/// caller that asks for liabilities gets a card's balance.
#[tokio::test]
async fn credit_card_balances_are_read_only_on_request() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = Config {
        listen_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        db_path: path("app.db"),
        cors_allow: vec!["*".to_string()],
        request_timeout: Duration::from_secs(30),
        static_dir: "dist".to_string(),
        addons_root: path("addons"),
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
    };
    let state = build_state(&config).await.unwrap();
    let app = app_router(state.clone(), &config).unwrap();

    send(&app, "PUT", "/settings", json!({ "baseCurrency": "USD" })).await;
    let account = send(
        &app,
        "POST",
        "/accounts",
        json!({
            "name": "Card", "accountType": "CREDIT_CARD", "currency": "USD",
            "isDefault": false, "isActive": true, "isArchived": false,
            "trackingMode": "TRANSACTIONS"
        }),
    )
    .await;
    let id = account["id"].as_str().unwrap();
    send(
        &app,
        "POST",
        "/activities",
        json!({
            "accountId": id, "activityType": "WITHDRAWAL", "activityDate": "2026-01-05",
            "amount": "120.50", "currency": "USD"
        }),
    )
    .await;
    let report = state
        .portfolio_coordinator
        .run_job(
            PortfolioJobRequest {
                market_sync: MarketSyncMode::None,
                ..Default::default()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);

    let latest = format!("/valuations/latest?accountIds[]={id}");
    let history = json!({ "filter": { "type": "account", "accountId": id } });
    assert_eq!(send(&app, "GET", &latest, Value::Null).await, json!([]));
    assert_eq!(
        send(&app, "POST", "/valuations/history/query", history.clone()).await,
        json!([])
    );

    let mut history = history;
    history["includeLiabilities"] = json!(true);
    let latest = format!("{latest}&includeLiabilities=true");
    for rows in [
        send(&app, "GET", &latest, Value::Null).await,
        send(&app, "POST", "/valuations/history/query", history).await,
    ] {
        let last = rows.as_array().and_then(|rows| rows.last()).unwrap();
        assert_eq!(last["totalValue"].to_string().trim_matches('"'), "-120.5");
    }
}
