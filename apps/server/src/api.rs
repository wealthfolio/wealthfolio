use std::sync::Arc;

use crate::{
    auth,
    config::Config,
    main_lib::AppState,
    models::{Account, AccountUpdate, NewAccount},
};
use axum::middleware;
use axum::{
    body::Body,
    http::{
        header::{self, HeaderName, HeaderValue},
        Method, Request,
    },
    middleware::Next,
    response::Response,
    routing::get,
    Json, Router,
};
use tower_http::{
    cors::{AllowHeaders, AllowMethods, Any, CorsLayer, ExposeHeaders},
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::{DefaultOnRequest, DefaultOnResponse, TraceLayer},
};
use tracing::Level;
use utoipa::OpenApi;
use wealthfolio_http::timeouts::request_timeout;

mod accounts;
mod activities;
mod addon_network;
mod addon_redirects;
mod addons;
mod agent_access;
mod ai_chat;
mod ai_providers;
mod allocation_targets;
mod alternative_assets;
mod assets;
#[cfg(any(feature = "connect-sync", feature = "device-sync"))]
pub(crate) mod cloud_backups;
#[cfg(any(feature = "connect-sync", feature = "device-sync"))]
pub mod connect;
mod custom_providers;
mod data_exports;
mod database_backups;
#[cfg(feature = "device-sync")]
mod device_sync;
#[cfg(feature = "device-sync")]
pub(crate) mod device_sync_engine;
mod entity_images;
mod exchange_rates;
mod goals;
mod health;
mod holdings;
mod institutions;
mod limits;
mod market_data;
mod net_worth;
mod performance;
pub(crate) mod portable_backups;
mod portfolio;
mod portfolios;
mod secrets;
mod settings;
pub mod shared;
mod spending;
#[cfg(feature = "device-sync")]
mod sync_crypto;
mod taxonomies;

#[utoipa::path(get, path = "/api/v1/healthz", responses((status = 200, description = "Health")))]
pub async fn healthz() -> &'static str {
    "ok"
}

#[utoipa::path(get, path = "/api/v1/readyz", responses((status = 200, description = "Ready")))]
pub async fn readyz() -> &'static str {
    "ok"
}

#[derive(OpenApi)]
#[openapi(
    paths(healthz, readyz, accounts::list_accounts, accounts::create_account, accounts::update_account, accounts::delete_account),
    components(schemas(Account, NewAccount, AccountUpdate)),
    tags((name="wealthfolio"))
)]
pub struct ApiDoc;

// Keep the addon bootstrap hash as well as the application's inline theme script.
const SERVER_CSP: &str = "default-src 'self'; script-src 'self' 'sha256-D1v4ywjanIFjwd0sc3hfrECnF+RP8rCRJUbNae2k1+s=' 'sha256-s/UhdlprnzFxx+iXOtDj2n/Jk+MSRz1g/1lyBtFatVw=' 'wasm-unsafe-eval' blob:; style-src 'self' 'unsafe-inline' blob:; img-src 'self' data: blob: https:; font-src 'self' data: blob:; media-src 'self' data: blob:; connect-src 'self' https://wealthfolio.app https://auth.wealthfolio.app https://connect.wealthfolio.app https://connect-staging.wealthfolio.app; frame-src 'none'; child-src 'self' blob: about:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'; worker-src 'self' blob:";
const ADDON_SANDBOX_CSP: &str = "default-src 'none'; script-src 'sha256-s/UhdlprnzFxx+iXOtDj2n/Jk+MSRz1g/1lyBtFatVw=' 'wasm-unsafe-eval' blob:; style-src 'unsafe-inline' blob:; img-src data: blob:; font-src data: blob:; media-src data: blob:; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";

// Match the configured Connect issuer without granting access to arbitrary HTTPS hosts.
fn application_csp(auth_url: Option<&str>) -> HeaderValue {
    let Some(origin) = auth_url
        .and_then(|value| reqwest::Url::parse(value).ok())
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str().is_some_and(|host| {
                    host.bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b".-:[]".contains(&byte))
                })
                && url.username().is_empty()
                && url.password().is_none()
        })
        .map(|url| url.origin().ascii_serialization())
    else {
        return HeaderValue::from_static(SERVER_CSP);
    };
    let policy = SERVER_CSP.replacen(
        "connect-src 'self'",
        &format!("connect-src 'self' {origin}"),
        1,
    );
    HeaderValue::from_str(&policy).unwrap_or_else(|_| HeaderValue::from_static(SERVER_CSP))
}

pub async fn security_headers(request: Request<Body>, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
    let auth_url = connect::connect_auth_url();
    #[cfg(not(any(feature = "connect-sync", feature = "device-sync")))]
    let auth_url: Option<String> = None;
    let csp = if path.ends_with("/addon-sandbox.html") {
        HeaderValue::from_static(ADDON_SANDBOX_CSP)
    } else {
        application_csp(auth_url.as_deref())
    };
    headers.insert(HeaderName::from_static("content-security-policy"), csp);
    if !path.starts_with("/api/") && !path.starts_with("/mcp") {
        headers.insert(
            HeaderName::from_static("access-control-allow-origin"),
            HeaderValue::from_static("*"),
        );
    }
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        HeaderName::from_static("referrer-policy"),
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Methods the web adapter uses cross-origin. tower-http defaults
/// `AllowMethods` to `Const(None)`, which makes every preflight omit
/// `Access-Control-Allow-Methods` and the browser block the request.
fn allowed_methods() -> AllowMethods {
    // Explicit list: `AllowMethods::Any` combined with
    // `.allow_credentials(true)` panics at startup in tower-http 0.6
    // ("Cannot combine Access-Control-Allow-Credentials: true with
    // Access-Control-Allow-Methods: *"), so the methods must be named.
    AllowMethods::list([
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::PATCH,
        Method::DELETE,
        Method::HEAD,
        Method::OPTIONS,
    ])
}

/// Non-safelisted headers the web adapter sends cross-origin. Without these
/// the preflight omits `Access-Control-Allow-Headers` and the browser blocks
/// JSON login POSTs (`content-type`) and profile-scoped calls
/// (`x-wf-profile-scope`). Sourced from `apps/frontend/src/adapters/web/`
/// and `features/profiles/`: `Content-Type` (JSON bodies),
/// `X-Client-Timezone` (health checks), `x-wf-profile-scope` (profile
/// commands), `X-WF-Profile-Id` (MCP client config),
/// `X-Wealthfolio-Backup` (settings backup import), `Authorization`
/// (Bearer-token session, see `auth::TOKEN_SESSION_REQUEST_HEADER`),
/// `x-wf-token-session` (login asks for the session token in the body).
fn allowed_headers() -> AllowHeaders {
    AllowHeaders::list([
        header::AUTHORIZATION,
        header::CONTENT_TYPE,
        HeaderName::from_static("x-client-timezone"),
        HeaderName::from_static("x-wf-profile-scope"),
        HeaderName::from_static("x-wf-profile-id"),
        HeaderName::from_static("x-wf-token-session"),
        HeaderName::from_static("x-wealthfolio-backup"),
    ])
}

/// Response headers the frontend may read cross-origin: the refreshed
/// session token for Bearer clients (see
/// `auth::SESSION_TOKEN_RESPONSE_HEADER`). Without this, `fetch` hides the
/// header from the web adapter and a sliding refresh is lost.
fn exposed_headers() -> ExposeHeaders {
    ExposeHeaders::list([HeaderName::from_static(
        crate::auth::SESSION_TOKEN_RESPONSE_HEADER,
    )])
}

pub(crate) fn cors_layer(config: &Config) -> anyhow::Result<CorsLayer> {
    if config.cors_allow.iter().any(|o| o == "*") {
        Ok(CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(allowed_methods())
            .allow_headers(allowed_headers())
            .expose_headers(exposed_headers())
            .max_age(std::time::Duration::from_secs(600)))
    } else {
        let origins = config
            .cors_allow
            .iter()
            .map(|origin| origin.parse::<HeaderValue>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| anyhow::anyhow!("Invalid header value in WF_CORS_ALLOW_ORIGINS"))?;
        Ok(CorsLayer::new()
            .allow_origin(origins)
            .allow_credentials(true)
            .allow_methods(allowed_methods())
            .allow_headers(allowed_headers())
            .expose_headers(exposed_headers())
            .max_age(std::time::Duration::from_secs(600)))
    }
}

#[allow(deprecated)]
pub fn app_router(state: Arc<AppState>, config: &Config) -> anyhow::Result<Router> {
    let profiles = crate::profiles::WebProfiles::new(state.clone(), config)?;
    app_router_with_profiles(
        profiles,
        auth::AuthState {
            auth: state.auth.clone(),
            oidc: state.oidc.clone(),
        },
        config,
    )
}

pub async fn app_router_from_config(config: &Config) -> anyhow::Result<Router> {
    let profiles = crate::profiles::WebProfiles::open(config).await?;
    let auth = profiles.auth_state();
    app_router_with_profiles(profiles, auth, config)
}

fn app_router_with_profiles(
    profiles: Arc<crate::profiles::WebProfiles>,
    auth_state: auth::AuthState,
    config: &Config,
) -> anyhow::Result<Router> {
    let cors = cors_layer(config)?;
    profiles.start_connected_profiles();

    let openapi = ApiDoc::openapi();

    // Compose all protected routes from individual modules
    #[allow(unused_mut)]
    let mut protected_api = Router::new()
        .merge(accounts::router())
        .merge(portfolios::router())
        .merge(settings::router())
        .merge(data_exports::router())
        .merge(database_backups::router())
        .merge(portfolio::router())
        .merge(holdings::router())
        .merge(performance::router())
        .merge(activities::router())
        .merge(goals::router())
        .merge(exchange_rates::router())
        .merge(market_data::router())
        .merge(assets::router())
        .merge(entity_images::router())
        .merge(institutions::router())
        .merge(secrets::router())
        .merge(addon_network::router())
        .merge(addon_redirects::router())
        .merge(limits::router())
        .merge(addons::router())
        .merge(taxonomies::router())
        .merge(net_worth::router())
        .merge(alternative_assets::router())
        .merge(ai_providers::router())
        .merge(ai_chat::router())
        .merge(health::router())
        .merge(custom_providers::router())
        .merge(spending::router())
        .merge(allocation_targets::router())
        .merge(agent_access::router());

    #[cfg(feature = "device-sync")]
    {
        protected_api = protected_api
            .merge(device_sync::router())
            .merge(sync_crypto::router());
    }

    #[cfg(any(feature = "connect-sync", feature = "device-sync"))]
    {
        protected_api = protected_api
            .merge(connect::router())
            .merge(cloud_backups::router());
    }

    let protected_api = protected_api.route(
        "/openapi.json",
        get({
            let openapi = openapi.clone();
            move || async { Json(openapi) }
        }),
    );

    let protected_api = protected_api
        .layer(middleware::from_fn_with_state(
            profiles.clone(),
            crate::profiles::admit,
        ))
        .merge(crate::profiles::router(profiles.clone()))
        .merge(addon_redirects::callback_router(profiles.clone()))
        .layer(middleware::from_fn_with_state(
            auth_state.auth.clone(),
            auth::require_backup_session,
        ));

    let api = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .merge(auth::router(auth_state))
        .merge(protected_api)
        .with_state(());

    // Timeout wraps only the /api/v1 subtree: /mcp serves long-lived SSE
    // streams that a request timeout would sever.
    let mut router = Router::new()
        .nest("/api/v1", api)
        .layer(middleware::from_fn_with_state(
            profiles.clone(),
            crate::profiles::instance_logout,
        ))
        .with_state(())
        .layer(middleware::from_fn({
            let ordinary_timeout = config.request_timeout;
            move |request, next| with_request_timeout(request, next, ordinary_timeout)
        }));

    if config.mcp_enabled {
        router = router.route(
            "/mcp",
            axum::routing::any(crate::profiles::mcp).with_state(profiles),
        );
    }

    Ok(router
        .layer(cors)
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &axum::http::Request<_>| {
                    tracing::info_span!(
                        "http_request",
                        method = %request.method(),
                        path = %request.uri().path(),
                    )
                })
                .on_request(DefaultOnRequest::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        ))
}

async fn with_request_timeout(
    request: axum::extract::Request,
    next: Next,
    ordinary_timeout: std::time::Duration,
) -> Response {
    use axum::response::IntoResponse;
    let timeout = request_timeout(request.uri().path(), ordinary_timeout);
    tokio::time::timeout(timeout, next.run(request))
        .await
        .unwrap_or_else(|_| axum::http::StatusCode::REQUEST_TIMEOUT.into_response())
}

#[cfg(test)]
mod request_timeout_tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test(start_paused = true)]
    async fn middleware_returns_408_but_does_not_apply_the_routine_limit_to_imports() {
        for (path, expected) in [
            ("/api/v1/accounts", 408),
            ("/api/v1/activities/import/parse", 200),
            ("/api/v1/activities/import/assets/preview", 200),
            ("/api/v1/activities/import/check", 200),
            ("/api/v1/snapshots/import/check", 200),
            ("/api/v1/activities/import", 200),
            ("/api/v1/snapshots/import", 200),
            ("/api/v1/valuations/history/query", 200),
            ("/api/v1/connect/device/trigger-cycle", 200),
            ("/api/v1/taxonomies/migration/run", 200),
            ("/api/v1/sync/team/reset", 200),
        ] {
            let router = Router::new()
                .route(
                    path,
                    get(|| async {
                        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                        "finished"
                    }),
                )
                .layer(middleware::from_fn(|request, next| {
                    with_request_timeout(request, next, std::time::Duration::from_millis(1))
                }));
            let response = router
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), expected, "{path}");
        }
    }
    #[test]
    fn transfer_routes_include_preparation_time_without_changing_ordinary_routes() {
        let ordinary = std::time::Duration::from_secs(300);
        let transfer = std::time::Duration::from_secs(
            wealthfolio_device_sync::limits::BACKUP_TRANSFER_TIMEOUT_SECONDS,
        );
        for path in [
            "/cloud-backups/capture",
            "/cloud-backups/id/package",
            "/connect/device/generate-snapshot",
            "/sync/pairing/complete-with-transfer",
        ] {
            assert!(request_timeout(path, ordinary) > transfer);
            assert_eq!(
                request_timeout(path, ordinary),
                request_timeout(&format!("/api/v1{path}"), ordinary)
            );
        }
        for path in ["/api/v1/accounts", "/api/v1/connect/device/status"] {
            assert_eq!(request_timeout(path, ordinary), ordinary);
        }
        assert_eq!(
            request_timeout("/api/v1/cloud-backups/action", ordinary),
            std::time::Duration::from_secs(270),
        );
    }
}

#[cfg(test)]
mod security_header_tests {
    use super::*;
    use axum::{routing::get, Router};
    use tower::ServiceExt;

    #[test]
    fn configured_auth_issuer_is_allowed_only_as_an_exact_connect_origin() {
        let csp = application_csp(Some("https://vvalcadcvxqwligwzxaw.supabase.co/auth/v1/"));
        let csp = csp.to_str().unwrap();
        let connect = csp
            .split(';')
            .find(|d| d.trim_start().starts_with("connect-src "))
            .unwrap();
        assert!(connect
            .split_whitespace()
            .any(|s| s == "https://vvalcadcvxqwligwzxaw.supabase.co"));
        assert!(!connect
            .split_whitespace()
            .any(|s| s == "https:" || s == "*"));
        assert!(!csp.contains("/auth/v1/"));
        assert!(csp.contains("frame-src 'none'"));
        assert!(csp.contains("object-src 'none'"));
        assert!(!csp
            .split(';')
            .find(|d| d.trim_start().starts_with("script-src "))
            .unwrap()
            .contains("supabase"));
    }

    #[test]
    fn invalid_auth_issuers_cannot_inject_or_expand_the_csp() {
        for value in [
            None,
            Some("invalid"),
            Some("https://user:password@example.com"),
            Some("http://example.com"),
            Some("javascript:alert(1)"),
            Some("https://example.com; script-src *"),
            Some("https://example.com;object-src"),
            Some("https://*.example.com"),
        ] {
            assert_eq!(application_csp(value), HeaderValue::from_static(SERVER_CSP));
        }
    }

    #[tokio::test]
    async fn application_csp_allows_inline_theme_initialization() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use sha2::{Digest, Sha256};

        let html = include_str!("../../frontend/index.html");
        let app = Router::new()
            .route("/", get(move || async move { html }))
            .layer(axum::middleware::from_fn(security_headers));
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        let script = html
            .split_once("<script>")
            .expect("theme initialization script")
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let hash = STANDARD.encode(Sha256::digest(script.as_bytes()));
        let script_src = csp
            .split(';')
            .find(|directive| directive.trim_start().starts_with("script-src "))
            .unwrap();
        assert!(script_src
            .split_whitespace()
            .any(|source| source == format!("'sha256-{hash}'")));
        assert!(!script_src.contains("'unsafe-inline'"));
    }

    #[tokio::test]
    async fn addon_sandbox_response_uses_network_free_csp() {
        let app = Router::new()
            .route("/addon-sandbox.html", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(security_headers));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/addon-sandbox.html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let csp = response
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();

        assert_eq!(csp, ADDON_SANDBOX_CSP);
        for forbidden in ["'self'", "http:", "https:", "tauri:", "asset:"] {
            assert!(
                !csp.contains(forbidden),
                "unexpected CSP source: {forbidden}"
            );
        }
    }

    #[tokio::test]
    async fn application_response_blocks_frame_navigation() {
        let app = Router::new()
            .route("/", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(security_headers));
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();

        let csp = response
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("frame-src 'none'"));
        assert!(csp.contains("'sha256-s/UhdlprnzFxx+iXOtDj2n/Jk+MSRz1g/1lyBtFatVw='"));
        assert!(csp.contains("style-src 'self' 'unsafe-inline' blob:"));
        assert!(csp.contains("font-src 'self' data: blob:"));
        assert!(csp.contains("media-src 'self' data: blob:"));
    }
}

#[cfg(test)]
mod connect_admission_tests;

#[cfg(test)]
mod cors_tests {
    use super::*;
    use axum::http::{header, StatusCode};
    use std::{net::SocketAddr, time::Duration};
    use tower::ServiceExt;

    fn test_config(cors_allow: Vec<String>) -> Config {
        Config {
            listen_addr: "127.0.0.1:8088".parse::<SocketAddr>().unwrap(),
            db_path: ":memory:".into(),
            cors_allow,
            request_timeout: Duration::from_secs(30),
            static_dir: "dist".into(),
            addons_root: "addons".into(),
            raw_secret_key: vec![],
            secrets_encryption_key: [0u8; 32],
            database_key: [0u8; 32],
            db_encryption_required: false,
            auth: None,
            oidc: None,
            mcp_enabled: false,
            mcp_audit_enabled: true,
            mcp_allowed_hosts: None,
        }
    }

    async fn preflight(layer: CorsLayer, origin: &str) -> Response {
        let app = Router::new()
            .route("/api/v1/auth/login", axum::routing::post(|| async { "ok" }))
            .layer(layer);
        let req = Request::builder()
            .method(Method::OPTIONS)
            .uri("/api/v1/auth/login")
            .header(header::ORIGIN, origin)
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
            .header(
                header::ACCESS_CONTROL_REQUEST_HEADERS,
                "content-type, x-wf-profile-scope",
            )
            .body(Body::empty())
            .unwrap();
        app.oneshot(req).await.unwrap()
    }

    #[tokio::test]
    async fn preflight_allows_methods_headers_and_credentials_for_configured_origin() {
        let config = test_config(vec!["https://tauri.localhost".into()]);
        let res = preflight(cors_layer(&config).unwrap(), "https://tauri.localhost").await;
        assert_eq!(res.status(), StatusCode::OK);
        let headers = res.headers();
        assert_eq!(
            headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "https://tauri.localhost"
        );
        assert_eq!(
            headers
                .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .unwrap(),
            "true"
        );
        let methods = headers
            .get(header::ACCESS_CONTROL_ALLOW_METHODS)
            .expect("preflight must carry Access-Control-Allow-Methods")
            .to_str()
            .unwrap();
        for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"] {
            assert!(
                methods.contains(method),
                "allow-methods missing {method}: {methods}"
            );
        }
        let allowed = headers
            .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
            .expect("preflight must carry Access-Control-Allow-Headers")
            .to_str()
            .unwrap()
            .to_ascii_lowercase();
        for name in [
            "authorization",
            "content-type",
            "x-wf-profile-scope",
            "x-client-timezone",
            "x-wf-profile-id",
            "x-wealthfolio-backup",
        ] {
            assert!(
                allowed.contains(name),
                "allow-headers missing {name}: {allowed}"
            );
        }
    }

    #[tokio::test]
    async fn preflight_unlisted_origin_gets_no_allow_origin() {
        let config = test_config(vec!["https://tauri.localhost".into()]);
        let res = preflight(cors_layer(&config).unwrap(), "https://evil.example.com").await;
        assert!(
            res.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "unlisted origin must not receive an Allow-Origin header"
        );
    }
}
