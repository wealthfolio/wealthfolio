#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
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

async fn send(app: &Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}

/// The route saves the choice, and the installed list the settings page reads
/// shows it with the repository it applies to.
#[tokio::test]
async fn the_update_check_is_saved_and_listed() {
    let temp_dir = tempdir().unwrap();
    let path = |name: &str| temp_dir.path().join(name).to_string_lossy().into_owned();
    let config = test_config(path("app.db"), path("addons"));
    let state = build_state(&config).await.unwrap();
    let app = app_router(state, &config).unwrap();

    for (id, repository) in [
        ("community", Some("https://github.com/someone/community")),
        ("other", None),
    ] {
        let addon_dir = temp_dir.path().join("addons/addons").join(id);
        std::fs::create_dir_all(&addon_dir).unwrap();
        let manifest = json!({
            "id": id, "name": id, "version": "1.0.0", "main": "addon.js",
            "repository": repository,
        });
        std::fs::write(addon_dir.join("manifest.json"), manifest.to_string()).unwrap();
    }

    let turn_on = |id: &str| json!({ "addonId": id, "enabled": true });
    let uri = "/api/v1/addons/update-check";
    let (status, manifest) = send(&app, "POST", uri, turn_on("community")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(manifest["updateCheckEnabled"], true);
    let (status, _) = send(&app, "POST", uri, turn_on("other")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let (_, addons) = send(&app, "GET", "/api/v1/addons/installed", Value::Null).await;
    let addons = addons.as_array().unwrap();
    let find = |id: &str| {
        addons
            .iter()
            .find(|addon| addon["metadata"]["id"] == id)
            .unwrap()
    };
    assert_eq!(
        find("community")["updateCheckRepository"],
        "someone/community"
    );
    assert_eq!(find("community")["metadata"]["updateCheckEnabled"], true);
    assert!(find("other").get("updateCheckRepository").is_none());
    assert!(find("other")["metadata"]
        .get("updateCheckEnabled")
        .is_none());
}
