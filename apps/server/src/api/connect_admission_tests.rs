use crate::{
    auth::BackupSession,
    config::Config,
    main_lib::AppState,
    profiles::{admit, router, WebProfiles},
};
use axum::{
    body::Body,
    http::{Request, StatusCode},
    middleware::Next,
    Extension, Router,
};
use serde_json::{json, Value};
use std::sync::Arc;
use wealthfolio_core::profiles::{ProfileSession, PROFILE_SCOPE_HEADER};

async fn connect_test_app() -> (
    tempfile::TempDir,
    Arc<WebProfiles>,
    Arc<AppState>,
    ProfileSession,
    Router,
) {
    let directory = tempfile::tempdir().unwrap();
    let config = Config {
        listen_addr: "127.0.0.1:0".parse().unwrap(),
        db_path: directory
            .path()
            .join("app.db")
            .to_string_lossy()
            .into_owned(),
        cors_allow: vec![],
        request_timeout: std::time::Duration::from_secs(30),
        static_dir: "dist".into(),
        addons_root: directory.path().to_string_lossy().into_owned(),
        raw_secret_key: vec![7; 32],
        secrets_encryption_key: [7; 32],
        database_key: [9; 32],
        db_encryption_required: false,
        auth: None,
        oidc: None,
        mcp_enabled: false,
        mcp_audit_enabled: false,
        mcp_allowed_hosts: None,
    };
    let state = crate::build_state(&config).await.unwrap();
    let root = WebProfiles::new(state.clone(), &config).unwrap();
    let grant = root
        .registry
        .sessions
        .issue("browser", root.registry.default_id().unwrap(), false, None)
        .unwrap();
    let app = Router::new()
        .merge(crate::api::holdings::router())
        .merge(crate::api::performance::router())
        .merge(crate::api::settings::router())
        .merge(crate::api::accounts::router())
        .merge(crate::api::institutions::router());
    #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
    let app = app.merge(crate::api::connect::router());
    #[cfg(feature = "device-sync")]
    let app = app.merge(crate::api::device_sync::router());
    let app = app
        .layer(axum::middleware::from_fn_with_state(root.clone(), admit))
        .merge(router(root.clone()))
        .layer(Extension(BackupSession("browser".into())));
    (directory, root, state, grant, app)
}

fn profile_request(grant: &ProfileSession, path: &str, method: &str, body: Value) -> Request<Body> {
    Request::builder()
        .uri(path)
        .method(method)
        .header("content-type", "application/json")
        .header(PROFILE_SCOPE_HEADER, grant.scope_id.to_string())
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn connect_lock_blocks_connect_routes_and_mixed_writes_but_not_local_data() {
    use tower::ServiceExt;
    let (_directory, root, state, grant, app) = connect_test_app().await;
    let transition = state.connect_transition.clone().write_owned().await;
    let mut requests = vec![
        (
            "/holdings/list/query",
            "POST",
            json!({"filter": {"type": "all"}}),
            StatusCode::OK,
        ),
        ("/settings", "PUT", json!({"theme": "dark"}), StatusCode::OK),
        (
            "/settings",
            "PUT",
            json!({"syncEnabled": true}),
            StatusCode::FORBIDDEN,
        ),
        (
            "/accounts",
            "POST",
            json!({
                "name": "Linked", "accountType": "SECURITIES", "currency": "USD",
                "isDefault": false, "isActive": true, "provider": "test-broker"
            }),
            StatusCode::FORBIDDEN,
        ),
        (
            "/profiles/get_profile_sync_identity",
            "POST",
            json!({}),
            StatusCode::NOT_FOUND,
        ),
        (
            "/profiles/update_profile_sync_identity",
            "POST",
            json!({}),
            StatusCode::NOT_FOUND,
        ),
        (
            "/sync/crypto/generate-root-key",
            "POST",
            json!({}),
            StatusCode::NOT_FOUND,
        ),
    ];
    #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
    requests.push((
        "/connect/session/status",
        "GET",
        json!({}),
        StatusCode::SERVICE_UNAVAILABLE,
    ));
    #[cfg(feature = "device-sync")]
    requests.push((
        "/sync/identity/status",
        "GET",
        json!({}),
        StatusCode::SERVICE_UNAVAILABLE,
    ));
    #[cfg(feature = "device-sync")]
    requests.push((
        "/sync/restore/cancel",
        "POST",
        json!({"operationId": "test"}),
        StatusCode::SERVICE_UNAVAILABLE,
    ));
    for (path, method, body, expected) in requests {
        let response = app
            .clone()
            .oneshot(profile_request(&grant, path, method, body))
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{path}");
        assert!(root
            .registry
            .sessions
            .admit("browser", grant.scope_id)
            .is_ok());
    }
    drop(transition);
    #[cfg(feature = "device-sync")]
    {
        let response = app
            .clone()
            .oneshot(profile_request(
                &grant,
                "/sync/identity/status",
                "GET",
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .unwrap();
        let text = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(!text.contains("rootKey"));
        assert!(!text.contains("deviceNonce"));
        assert!(!text.contains("deviceSecretKey"));
    }
    root.registry.sessions.revoke("browser").unwrap();
    let response = app
        .oneshot(profile_request(
            &grant,
            "/holdings/list/query",
            "POST",
            json!({"filter": {"type": "all"}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::LOCKED);
}

/// Runs in every build, so it also covers one with both sync features off.
#[tokio::test]
async fn institutions_are_created_and_listed_behind_the_connect_guard() {
    use tower::ServiceExt;
    let (_directory, _root, state, grant, app) = connect_test_app().await;
    let send = |method: &'static str, body: Value| {
        app.clone()
            .oneshot(profile_request(&grant, "/institutions", method, body))
    };

    let transition = state.connect_transition.clone().write_owned().await;
    let response = send("GET", json!({})).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    drop(transition);

    // A broker can send a slug without an external id.
    state
        .connect_sync_service
        .sync_connections(vec![serde_json::from_value(json!({
            "id": "connection", "disabled": false,
            "brokerage": {"slug": "SLUG_ONLY", "name": "Slug Only"}
        }))
        .unwrap()])
        .await
        .unwrap();

    let mut bodies = Vec::new();
    for (method, body) in [("POST", json!({"name": "My Bank"})), ("GET", json!({}))] {
        let response = send(method, body).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{method}");
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        bodies.push(serde_json::from_slice::<Value>(&bytes).unwrap());
    }
    assert_eq!(bodies[0]["name"], "My Bank");
    assert!(bodies[1]
        .as_array()
        .unwrap()
        .iter()
        .any(|platform| platform["id"] == bodies[0]["id"]));
    // Connect's platforms are listed only where Connect is built in.
    assert_eq!(
        bodies[1]
            .as_array()
            .unwrap()
            .iter()
            .any(|platform| platform["id"] == "SLUG_ONLY"),
        crate::features::connect_sync_enabled()
    );
}

#[tokio::test]
async fn admitted_holdings_does_not_block_a_connect_transition() {
    use tower::ServiceExt;
    let (_directory, root, state, grant, _app) = connect_test_app().await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    // Pause inside the admitted holdings route, before the real handler runs.
    let app = crate::api::holdings::router()
        .route_layer(axum::middleware::from_fn({
            let entered = entered.clone();
            let release = release.clone();
            move |request: Request<Body>, next: Next| {
                let entered = entered.clone();
                let release = release.clone();
                async move {
                    entered.notify_one();
                    release.notified().await;
                    next.run(request).await
                }
            }
        }))
        .layer(axum::middleware::from_fn_with_state(root, admit))
        .layer(Extension(BackupSession("browser".into())));
    let request = tokio::spawn(app.oneshot(profile_request(
        &grant,
        "/holdings/list/query",
        "POST",
        json!({"filter": {"type": "all"}}),
    )));
    entered.notified().await;
    let transition = state
        .connect_transition
        .clone()
        .try_write_owned()
        .expect("An admitted holdings request must not hold the Connect guard");
    release.notify_one();
    assert_eq!(request.await.unwrap().unwrap().status(), StatusCode::OK);
    drop(transition);
}

#[cfg(any(feature = "connect-sync", feature = "device-sync"))]
#[tokio::test]
async fn waiting_web_login_rechecks_revoked_profile_before_changing_credentials() {
    use tower::ServiceExt;
    let (_directory, root, state, grant, _app) = connect_test_app().await;
    // Inspect the handler's own rejection: outer response revocation must not
    // hide a missing pre-mutation check after the wait.
    let app = crate::api::connect::router()
        .layer(Extension(crate::profiles::ProfileAccess {
            owner: "browser".into(),
            session: grant.clone(),
        }))
        .layer(Extension(root.clone()))
        .layer(Extension(state.clone()));
    let request = state.connect_transition.clone().read_owned().await;
    let mut login = Box::pin(app.oneshot(profile_request(
        &grant,
        "/connect/session",
        "POST",
        json!({"refreshToken": "candidate", "confirmRebind": true}),
    )));
    assert!(futures::poll!(login.as_mut()).is_pending());
    root.registry.sessions.revoke("browser").unwrap();
    drop(request);
    let response = login.await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(error["errorCode"], "PROFILE_LOCKED");
    assert!(state
        .secret_store
        .get_secret(wealthfolio_core::secrets::CLOUD_REFRESH_TOKEN_KEY)
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn tracking_mode_subscription_denial_emits_no_broker_progress_or_error() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (_directory, _root, state, _grant, _app) = connect_test_app().await;
    for code in ["SUBSCRIPTION_CANCELED", "PLAN_UPGRADE_REQUIRED"] {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let cloud = Router::new().route(
            "/api/v1/sync/brokerage/connections",
            axum::routing::get(move || async move {
                counted.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::FORBIDDEN,
                    axum::Json(json!({
                        "code": code, "message": "Subscription required"
                    })),
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, cloud).await.unwrap() });
        let client = wealthfolio_connect::ConnectApiClient::new(&url, "synthetic-token").unwrap();
        let mut events = state.event_bus.subscribe();
        let result = crate::domain_events::perform_broker_sync_with_client(
            state.connect_sync_service.clone(),
            state.event_bus.clone(),
            &client,
        )
        .await;
        server.abort();
        assert!(wealthfolio_connect::is_subscription_denial(
            &result.unwrap_err()
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(
                event.name,
                crate::events::BROKER_SYNC_START | crate::events::BROKER_SYNC_ERROR
            ));
        }
    }
}

#[tokio::test]
async fn instance_logout_clears_active_pairing_session() {
    use tower::ServiceExt;

    let directory = tempfile::tempdir().unwrap();
    let config = Config {
        listen_addr: "127.0.0.1:0".parse().unwrap(),
        db_path: directory
            .path()
            .join("app.db")
            .to_string_lossy()
            .into_owned(),
        cors_allow: vec![],
        request_timeout: std::time::Duration::from_secs(30),
        static_dir: "dist".into(),
        addons_root: directory.path().to_string_lossy().into_owned(),
        raw_secret_key: vec![7; 32],
        secrets_encryption_key: [7; 32],
        database_key: [9; 32],
        db_encryption_required: false,
        auth: Some(crate::auth::AuthConfig {
            password_hash: None,
            jwt_secret: vec![5; 32],
            access_token_ttl: std::time::Duration::from_secs(3600),
            cookie_secure: crate::auth::CookieSecurePolicy::Auto,
        }),
        oidc: None,
        mcp_enabled: false,
        mcp_audit_enabled: false,
        mcp_allowed_hosts: None,
    };
    let state = crate::build_state(&config).await.unwrap();
    let root = WebProfiles::new(state.clone(), &config).unwrap();
    let auth = root.auth_state().auth.expect("auth manager");
    let token = auth.issue_token().unwrap();
    let claims = auth.validate_token(&token).unwrap();
    let owner = claims.sid;

    root.registry
        .sessions
        .issue(&owner, root.registry.default_id().unwrap(), false, None)
        .unwrap();

    let gen_before = state.device_sync_runtime.pairing_generation().unwrap();

    let app = Router::new()
        .route(
            "/api/v1/auth/logout",
            axum::routing::post(|| async { StatusCode::OK }),
        )
        .layer(axum::middleware::from_fn_with_state(
            root.clone(),
            crate::profiles::instance_logout,
        ));

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/logout")
                .method("POST")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        state.device_sync_runtime.pairing_generation().unwrap() > gen_before,
        "instance_logout must clear/invalidate active pairing sessions on the owner's runtime"
    );
    assert!(root.registry.sessions.current(&owner).unwrap().is_none());
}

#[cfg(feature = "device-sync")]
#[tokio::test]
async fn pairing_restore_with_invalid_handle_returns_reviewed_control_code() {
    use tower::ServiceExt;
    let (_directory, _root, _state, grant, app) = connect_test_app().await;
    let response = app
        .oneshot(profile_request(
            &grant,
            "/sync/pairing/begin-restore",
            "POST",
            json!({ "handleId": "nonexistent-handle" }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        error["errorCode"],
        wealthfolio_core::errors::SYNC_PAIRING_SESSION_INVALID
    );
}

#[tokio::test]
async fn expired_protected_grant_clears_pairing_session_on_rejected_admit() {
    use tower::ServiceExt;
    let (_directory, root, state, _grant, app) = connect_test_app().await;
    let profile_id = root.registry.default_id().unwrap();
    let protected_grant = root
        .registry
        .sessions
        .issue("browser", profile_id, true, None)
        .unwrap();

    let gen_before = state.device_sync_runtime.pairing_generation().unwrap();

    // Simulate idle/auto-lock expiry removing the protected grant before the next request.
    assert!(root
        .registry
        .sessions
        .revoke_for_auto_lock("browser")
        .unwrap());
    assert!(root.registry.sessions.current("browser").unwrap().is_none());

    let response = app
        .oneshot(profile_request(
            &protected_grant,
            "/holdings/list/query",
            "POST",
            json!({"filter": {"type": "all"}}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::LOCKED);
    assert!(
        state.device_sync_runtime.pairing_generation().unwrap() > gen_before,
        "expired protected grant must still clear pairing sessions on the cached runtime"
    );
}

#[tokio::test]
async fn cpi_rejects_implicit_profiles_and_cross_site_requests() {
    use tower::ServiceExt;
    let (_directory, _root, state, grant, app) = connect_test_app().await;
    // Even a regression must not contact FRED during this test.
    for provider in state.quote_service.get_providers_info().await.unwrap() {
        state
            .quote_service
            .update_provider_settings(&provider.id, provider.priority, false)
            .await
            .unwrap();
    }
    let path = "/performance/us-cpi";
    let implicit = Request::builder().uri(path).body(Body::empty()).unwrap();
    let mut cross_site = profile_request(&grant, path, "GET", Value::Null);
    cross_site
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    for request in [implicit, cross_site] {
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
