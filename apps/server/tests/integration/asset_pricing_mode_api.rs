#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! #3161: saving an activity or a holdings snapshot sets the pricing mode of an
//! asset it creates, and never changes the mode of one already stored.
use std::{net::SocketAddr, time::Duration};

use axum::{
    body::{to_bytes, Body},
    http::Request,
    Router,
};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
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

async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> Value {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    assert!(status.is_success(), "{method} {uri}: {status} {value}");
    value
}

/// An app with every market data provider off, so no test asks one, and an
/// account with the given tracking mode.
async fn app_with_account(tracking_mode: &str) -> (Router, String, TempDir) {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();
    let providers = send(&app, "GET", "/api/v1/providers/settings", None).await;
    for provider in providers.as_array().unwrap() {
        let setting = json!({
            "providerId": provider["id"], "priority": provider["priority"], "enabled": false
        });
        send(&app, "PUT", "/api/v1/providers/settings", Some(setting)).await;
    }
    let account = send(
        &app,
        "POST",
        "/api/v1/accounts",
        Some(json!({
            "name": "Pricing modes", "accountType": "SECURITIES", "currency": "USD",
            "isDefault": false, "isActive": true, "trackingMode": tracking_mode
        })),
    )
    .await;
    let account_id = account["id"].as_str().unwrap().to_string();
    (app, account_id, temp_dir)
}

async fn create_asset(app: &Router, symbol: &str, instrument_type: &str, mode: &str) -> String {
    let asset = send(
        app,
        "POST",
        "/api/v1/assets",
        Some(json!({
            "kind": "INVESTMENT", "name": format!("Synthetic {symbol}"),
            "instrumentSymbol": symbol, "instrumentType": instrument_type,
            "quoteCcy": "USD", "quoteMode": mode
        })),
    )
    .await;
    asset["id"].as_str().unwrap().to_string()
}

async fn stored_mode(app: &Router, asset_id: &str) -> String {
    let assets = send(app, "GET", "/api/v1/assets", None).await;
    let asset = assets
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["id"] == asset_id)
        .unwrap_or_else(|| panic!("asset {asset_id} not stored"));
    asset["quoteMode"].as_str().unwrap().to_string()
}

/// The dates and sources of the asset's stored quotes, oldest first.
async fn quotes_of(app: &Router, asset_id: &str) -> Vec<(String, String)> {
    let uri = format!("/api/v1/market-data/quotes/history?symbol={asset_id}");
    let quotes = send(app, "GET", &uri, None).await;
    let mut dated: Vec<_> = quotes
        .as_array()
        .unwrap()
        .iter()
        .map(|quote| {
            (
                quote["timestamp"].as_str().unwrap()[..10].to_string(),
                quote["dataSource"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    dated.sort();
    dated
}

fn trade(account_id: &str, activity_type: &str, date: &str, asset: Value) -> Value {
    json!({
        "accountId": account_id, "activityType": activity_type,
        "activityDate": format!("{date}T12:00:00Z"), "currency": "USD",
        "quantity": "3", "unitPrice": "128", "asset": asset
    })
}

#[tokio::test]
async fn activity_saves_never_change_a_stored_assets_pricing_mode() {
    let (app, account_id, _dir) = app_with_account("TRANSACTIONS").await;

    for (symbol, instrument_type, mode, other) in [
        ("ZZMANUAL", "EQUITY", "MANUAL", "MARKET"),
        ("ZZMARKET", "EQUITY", "MARKET", "MANUAL"),
        // The Sell form sends MANUAL for every bond.
        ("ZZBOND", "BOND", "MARKET", "MANUAL"),
    ] {
        let asset_id = create_asset(&app, symbol, instrument_type, mode).await;
        let by_symbol = json!({
            "id": asset_id, "symbol": symbol, "instrumentType": instrument_type,
            "quoteCcy": "USD", "quoteMode": other
        });
        let by_id = json!({ "id": asset_id, "quoteMode": other });

        let created = send(
            &app,
            "POST",
            "/api/v1/activities",
            Some(trade(&account_id, "BUY", "2026-08-03", by_symbol.clone())),
        )
        .await;
        assert_eq!(created["assetId"], asset_id, "{created}");
        assert_eq!(stored_mode(&app, &asset_id).await, mode, "{symbol} created");

        let by_id_only = send(
            &app,
            "POST",
            "/api/v1/activities",
            Some(trade(&account_id, "BUY", "2026-08-04", by_id)),
        )
        .await;
        assert_eq!(by_id_only["assetId"], asset_id, "{by_id_only}");
        assert_eq!(stored_mode(&app, &asset_id).await, mode, "{symbol} by id");

        let mut update = trade(&account_id, "BUY", "2026-08-05", by_symbol.clone());
        update["id"] = created["id"].clone();
        send(&app, "PUT", "/api/v1/activities", Some(update)).await;
        assert_eq!(stored_mode(&app, &asset_id).await, mode, "{symbol} edited");

        let mut sale = trade(&account_id, "SELL", "2026-08-06", by_symbol);
        sale["id"] = json!("temp-1");
        let bulk = send(
            &app,
            "POST",
            "/api/v1/activities/bulk",
            Some(json!({ "creates": [sale], "updates": [], "deleteIds": [] })),
        )
        .await;
        assert_eq!(bulk["created"].as_array().unwrap().len(), 1, "{bulk}");
        assert_eq!(stored_mode(&app, &asset_id).await, mode, "{symbol} in bulk");

        // Only a manual asset takes the trade price as its price for the day: a
        // manual price would hide a market one.
        let dates = quotes_of(&app, &asset_id).await;
        if mode == "MANUAL" {
            let expected = ["2026-08-03", "2026-08-04", "2026-08-05", "2026-08-06"]
                .map(|date| (date.to_string(), "MANUAL".to_string()));
            assert_eq!(dates, expected, "{symbol}");
        } else {
            assert!(dates.is_empty(), "{symbol}: {dates:?}");
        }
    }
}

#[tokio::test]
async fn an_activity_that_creates_its_asset_sets_the_pricing_mode() {
    let (app, account_id, _dir) = app_with_account("TRANSACTIONS").await;
    let first = send(
        &app,
        "POST",
        "/api/v1/activities",
        Some(json!({
            "accountId": account_id, "activityType": "DEPOSIT", "currency": "USD",
            "activityDate": "2026-08-01T12:00:00Z", "amount": "1000"
        })),
    )
    .await;

    // The mode is read in any letter case.
    for (symbol, requested, stored) in [
        ("ZZNEWMANUAL", "MANUAL", "MANUAL"),
        ("ZZNEWLOWER", "manual", "MANUAL"),
        ("ZZNEWMARKET", "MARKET", "MARKET"),
    ] {
        let asset = |symbol: String| {
            json!({
                "symbol": symbol, "exchangeMic": "XNAS", "instrumentType": "EQUITY",
                "quoteCcy": "USD", "quoteMode": requested
            })
        };
        let created = send(
            &app,
            "POST",
            "/api/v1/activities",
            Some(trade(
                &account_id,
                "BUY",
                "2026-08-03",
                asset(symbol.to_string()),
            )),
        )
        .await;
        let asset_id = created["assetId"].as_str().unwrap();
        assert_eq!(stored_mode(&app, asset_id).await, stored, "{requested}");
        assert_eq!(
            quotes_of(&app, asset_id).await.len(),
            usize::from(stored == "MANUAL"),
            "{requested}"
        );

        // An edit that names an asset not stored yet creates it the same way.
        let mut update = trade(
            &account_id,
            "BUY",
            "2026-08-03",
            asset(format!("{symbol}E")),
        );
        update["id"] = first["id"].clone();
        let edited = send(&app, "PUT", "/api/v1/activities", Some(update)).await;
        let edited_id = edited["assetId"].as_str().unwrap();
        assert_ne!(edited_id, asset_id);
        assert_eq!(stored_mode(&app, edited_id).await, stored, "{requested}");
    }
}

#[tokio::test]
async fn a_holdings_save_never_changes_a_stored_assets_pricing_mode() {
    let (app, account_id, _dir) = app_with_account("HOLDINGS").await;
    let market = create_asset(&app, "ZZMARKET", "EQUITY", "MARKET").await;
    let manual = create_asset(&app, "ZZMANUAL", "EQUITY", "MANUAL").await;
    let holding = |symbol: &str, data_source: Option<&str>| {
        json!({
            "symbol": symbol, "quantity": "10", "currency": "USD", "averageCost": "12.5",
            "instrumentType": "EQUITY", "quoteCcy": "USD", "dataSource": data_source
        })
    };

    send(
        &app,
        "POST",
        "/api/v1/snapshots",
        Some(json!({
            "accountId": account_id, "cashBalances": {}, "snapshotDate": "2026-01-15",
            "holdings": [
                holding("ZZMARKET", Some("MANUAL")),
                holding("ZZMANUAL", None),
                holding("ZZCUSTOM", Some("MANUAL"))
            ]
        })),
    )
    .await;

    assert_eq!(stored_mode(&app, &market).await, "MARKET");
    assert!(quotes_of(&app, &market).await.is_empty());
    let priced = [("2026-01-15".to_string(), "MANUAL".to_string())];
    assert_eq!(stored_mode(&app, &manual).await, "MANUAL");
    assert_eq!(quotes_of(&app, &manual).await, priced);

    // A custom asset the save creates is priced by hand, from its average cost.
    let assets = send(&app, "GET", "/api/v1/assets", None).await;
    let custom = assets
        .as_array()
        .unwrap()
        .iter()
        .find(|asset| asset["instrumentSymbol"] == "ZZCUSTOM")
        .unwrap();
    assert_eq!(custom["quoteMode"], "MANUAL", "{custom}");
    assert_eq!(
        quotes_of(&app, custom["id"].as_str().unwrap()).await,
        priced
    );
}
