#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! The holdings form's save (`POST /api/v1/snapshots`): what it stores, and
//! the status and error code of each refusal.
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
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

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, value)
}

fn holding(quantity: &str, average_cost: &str) -> serde_json::Value {
    // A hand-priced custom asset, so saving never calls a market data provider.
    serde_json::json!({
        "symbol": "PRIVCO", "name": "Private Co", "quantity": quantity,
        "currency": "USD", "averageCost": average_cost,
        "dataSource": "MANUAL", "assetKind": "OTHER"
    })
}

#[tokio::test]
async fn manual_holdings_save_stores_the_snapshot_and_refuses_bad_text() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let (status, account) = send(
        &app,
        "POST",
        "/api/v1/accounts",
        Some(serde_json::json!({
            "name": "Manual holdings", "accountType": "SECURITIES", "currency": "USD",
            "isDefault": false, "isActive": true, "trackingMode": "HOLDINGS"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{account}");
    let account_id = account["id"].as_str().unwrap().to_string();
    let save = |holdings: serde_json::Value, cash: serde_json::Value, date: &str| {
        serde_json::json!({
            "accountId": account_id, "holdings": holdings,
            "cashBalances": cash, "snapshotDate": date
        })
    };

    let (status, body) = send(
        &app,
        "POST",
        "/api/v1/snapshots",
        Some(save(
            serde_json::json!([holding("10", "12.5")]),
            serde_json::json!({ "USD": "250.5", "EUR": "0" }),
            "2026-01-15",
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, snapshots) = send(
        &app,
        "GET",
        &format!("/api/v1/snapshots?accountId={account_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{snapshots}");
    let snapshot = snapshots
        .as_array()
        .unwrap()
        .iter()
        .find(|snapshot| snapshot["snapshotDate"] == "2026-01-15")
        .unwrap_or_else(|| panic!("no snapshot on 2026-01-15: {snapshots}"));
    assert_eq!(snapshot["source"], "MANUAL_ENTRY");
    assert_eq!(snapshot["positionCount"], 1);
    // The zero EUR balance is left out.
    assert_eq!(snapshot["cashCurrencyCount"], 1);

    // Each refusal answers as a server failure with the public internal
    // error, never the parse detail (the core tests pin those texts).
    for (holdings, cash, date) in [
        (
            serde_json::json!([holding("ten", "")]),
            serde_json::json!({}),
            "2026-01-16",
        ),
        (
            serde_json::json!([holding("1", "x")]),
            serde_json::json!({}),
            "2026-01-16",
        ),
        (
            serde_json::json!([]),
            serde_json::json!({ "USD": "lots" }),
            "2026-01-16",
        ),
        (serde_json::json!([]), serde_json::json!({}), "16/01/2026"),
        (
            serde_json::json!([holding("1", "")]),
            serde_json::json!({}),
            "2999-01-01",
        ),
    ] {
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/snapshots",
            Some(save(holdings, cash, date)),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
        assert_eq!(body["errorCode"], "internal_error", "{date}: {body}");
        assert_eq!(
            body["message"], "The operation could not be completed.",
            "{date}: {body}"
        );
    }
    let (_, after) = send(
        &app,
        "GET",
        &format!("/api/v1/snapshots?accountId={account_id}"),
        None,
    )
    .await;
    assert_eq!(after, snapshots, "a refused save stores nothing");
}

#[tokio::test]
async fn asset_holdings_leave_out_excluded_accounts_only_from_an_all_scope() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    let mut account_ids = Vec::new();
    for (name, meta) in [
        ("Counted", serde_json::Value::Null),
        (
            "Left out",
            serde_json::json!(r#"{"includeIn":{"investments":false}}"#),
        ),
    ] {
        let (status, account) = send(
            &app,
            "POST",
            "/api/v1/accounts",
            Some(serde_json::json!({
                "name": name, "accountType": "SECURITIES", "currency": "USD",
                "isDefault": false, "isActive": true, "trackingMode": "HOLDINGS",
                "meta": meta
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{account}");
        let account_id = account["id"].as_str().unwrap().to_string();
        let (status, body) = send(
            &app,
            "POST",
            "/api/v1/snapshots",
            Some(serde_json::json!({
                "accountId": account_id, "holdings": [holding("10", "12.5")],
                "cashBalances": {}, "snapshotDate": "2026-01-15"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        account_ids.push(account_id);
    }

    let mut asset_ids = Vec::new();
    for account_id in &account_ids {
        let (status, holdings) = send(
            &app,
            "GET",
            &format!("/api/v1/holdings?accountId={account_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{holdings}");
        let asset_id = holdings
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["instrument"]["symbol"] == "PRIVCO")
            .find_map(|h| h["instrument"]["id"].as_str())
            .unwrap_or_else(|| panic!("no PRIVCO holding: {holdings}"))
            .to_string();
        asset_ids.push(asset_id);
    }
    // Both accounts hold the same asset, so only the flag tells them apart.
    assert_eq!(asset_ids[0], asset_ids[1]);
    let asset_id = &asset_ids[0];

    // An All scope is an aggregate and leaves the excluded account out. The
    // unscoped request lists every account holding the asset: the asset page's
    // per-account breakdown and option-expiry recording rely on it.
    let (status, unscoped) = send(
        &app,
        "GET",
        &format!("/api/v1/holdings/by-asset?assetId={asset_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{unscoped}");
    let (status, all) = send(
        &app,
        "POST",
        "/api/v1/holdings/by-asset/query",
        Some(serde_json::json!({ "assetId": asset_id, "filter": { "type": "all" } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    let accounts = |body: &serde_json::Value| -> Vec<String> {
        let mut ids: Vec<String> = body["holdings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|h| h["accountId"].as_str().map(str::to_string))
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(accounts(&all), vec![account_ids[0].clone()], "{all}");
    let mut every = account_ids.clone();
    every.sort();
    assert_eq!(accounts(&unscoped), every, "{unscoped}");
}
