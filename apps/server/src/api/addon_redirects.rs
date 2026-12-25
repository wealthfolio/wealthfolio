//! Sign-in redirects of addons on the web build (`navigation.startRedirectFlow`).
//!
//! The tab where the addon waits registers its flow, then polls it. The
//! provider sends the user back to the callback page in a new tab, which posts
//! the query string here. Like the Connect callback, that page calls the server
//! from the app's own origin, so the session cookie always comes with it.
//!
//! Callbacks carry an authorization code: nothing here logs a request body, and
//! every refusal is the same response.

use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
use wealthfolio_core::addons::redirect_flows::{AddonRedirectCallback, AddonRedirectError};

use crate::{
    auth::BackupSession,
    error::{ApiError, ApiResult},
    profiles::{ProfileAccess, WebProfiles},
};

fn api_error(error: AddonRedirectError) -> ApiError {
    match error {
        AddonRedirectError::Invalid => ApiError::BadRequest(error.to_string()),
        AddonRedirectError::NotFound => ApiError::NotFound,
        AddonRedirectError::Full | AddonRedirectError::Unavailable => {
            ApiError::Internal(error.to_string())
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartBody {
    addon_id: String,
    state: String,
}

async fn start_flow(
    Extension(root): Extension<Arc<WebProfiles>>,
    Extension(access): Extension<ProfileAccess>,
    Json(body): Json<StartBody>,
) -> ApiResult<Json<Value>> {
    let flow_id = root
        .addon_redirects
        .start(
            &access.owner,
            &body.addon_id,
            &body.state,
            access.session.scope_id,
        )
        .map_err(api_error)?;
    Ok(Json(json!({ "flowId": flow_id })))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum FlowStatus {
    Pending,
    Completed { result: AddonRedirectCallback },
}

async fn poll_flow(
    Extension(root): Extension<Arc<WebProfiles>>,
    Extension(access): Extension<ProfileAccess>,
    Path(flow_id): Path<Uuid>,
) -> ApiResult<impl IntoResponse> {
    let callback = root
        .addon_redirects
        .poll(&access.owner, access.session.scope_id, flow_id)
        .map_err(api_error)?;
    let status = match callback {
        Some(result) => FlowStatus::Completed { result },
        None => FlowStatus::Pending,
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(status)))
}

async fn cancel_flow(
    Extension(root): Extension<Arc<WebProfiles>>,
    Extension(access): Extension<ProfileAccess>,
    Path(flow_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    root.addon_redirects
        .cancel(&access.owner, flow_id)
        .map_err(api_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Flow routes, for the tab where the addon waits. Mounted behind profile
/// admission, which provides the owner and the profile session.
pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/addon-redirect-flows", post(start_flow))
        .route(
            "/addon-redirect-flows/{flow_id}",
            get(poll_flow).delete(cancel_flow),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallbackBody {
    addon_id: String,
    query: String,
}

async fn deliver_callback(
    State(root): State<Arc<WebProfiles>>,
    Extension(owner): Extension<BackupSession>,
    headers: HeaderMap,
    Json(body): Json<CallbackBody>,
) -> StatusCode {
    // The callback page posts from the app's own origin, like profile commands.
    if !root.allows_profile_origin(&headers) {
        return StatusCode::FORBIDDEN;
    }
    // The callback tab sends no profile scope: check the owner's current
    // profile session here, as admission would.
    let delivered =
        root.addon_redirects
            .complete(&owner.0, &body.addon_id, &body.query, |scope_id| {
                root.registry
                    .sessions
                    .current(&owner.0)
                    .ok()
                    .flatten()
                    .is_some_and(|session| session.scope_id == scope_id)
            });
    match delivered {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(_) => StatusCode::NOT_FOUND,
    }
}

/// Callback route, for the tab the provider sent back. Mounted behind session
/// authentication but outside profile admission, like the profile commands.
pub fn callback_router<S: Clone + Send + Sync + 'static>(root: Arc<WebProfiles>) -> Router<S> {
    Router::new()
        .route("/addon-redirect-callbacks", post(deliver_callback))
        .with_state(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth::AuthManager, config::Config, profiles::admit};
    use axum::{body::Body, http::Request, middleware};
    use tower::ServiceExt;
    use wealthfolio_core::profiles::PROFILE_SCOPE_HEADER;

    const STATE: &str = "0123456789abcdef-state";
    const CODE: &str = "secret-authorization-code";

    struct TestApp {
        _directory: tempfile::TempDir,
        root: Arc<WebProfiles>,
        auth: Arc<AuthManager>,
        app: Router,
    }

    fn auth_manager() -> Arc<AuthManager> {
        Arc::new(
            AuthManager::new(&crate::auth::AuthConfig {
                password_hash: None,
                jwt_secret: vec![3u8; 32],
                access_token_ttl: std::time::Duration::from_secs(3600),
                cookie_secure: crate::auth::CookieSecurePolicy::Auto,
            })
            .unwrap(),
        )
    }

    /// The routes as `api.rs` assembles them, with instance authentication on.
    async fn test_app() -> TestApp {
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
            addon_network_private_hosts: Default::default(),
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
        let root = WebProfiles::new(state, &config).unwrap();
        let auth = auth_manager();
        let app = router()
            .layer(middleware::from_fn_with_state(root.clone(), admit))
            .merge(callback_router(root.clone()))
            .layer(middleware::from_fn_with_state(
                Some(auth.clone()),
                crate::auth::require_backup_session,
            ));
        TestApp {
            _directory: directory,
            root,
            auth,
            app,
        }
    }

    /// A signed-in browser with an unlocked profile.
    struct Browser {
        cookie: String,
        owner: String,
        scope: Uuid,
    }

    fn sign_in(test: &TestApp) -> Browser {
        let token = test.auth.issue_token().unwrap();
        let owner = test.auth.validate_token(&token).unwrap().sid;
        let scope = test
            .root
            .registry
            .sessions
            .issue(
                &owner,
                test.root.registry.default_id().unwrap(),
                false,
                None,
            )
            .unwrap()
            .scope_id;
        Browser {
            cookie: format!("wf_session={token}"),
            owner,
            scope,
        }
    }

    async fn send(test: &TestApp, request: Request<Body>) -> (StatusCode, String) {
        let response = test.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = format!("{:?}", response.headers());
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            format!("{headers}\n{}", String::from_utf8_lossy(&body)),
        )
    }

    fn flow_request(browser: &Browser, method: &str, path: &str, body: Value) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(path)
            .header("cookie", &browser.cookie)
            .header(PROFILE_SCOPE_HEADER, browser.scope.to_string())
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn callback_request(cookie: Option<&str>, addon_id: &str, query: &str) -> Request<Body> {
        let mut request = Request::builder()
            .method("POST")
            .uri("/addon-redirect-callbacks")
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin");
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        request
            .body(Body::from(
                json!({ "addonId": addon_id, "query": query }).to_string(),
            ))
            .unwrap()
    }

    fn callback_query(state: &str) -> String {
        format!("code={CODE}&state={state}")
    }

    async fn start(test: &TestApp, browser: &Browser, addon_id: &str) -> String {
        let (status, body) = send(
            test,
            flow_request(
                browser,
                "POST",
                "/addon-redirect-flows",
                json!({ "addonId": addon_id, "state": STATE }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let json: Value = serde_json::from_str(body.lines().last().unwrap()).unwrap();
        json["flowId"].as_str().unwrap().to_string()
    }

    async fn poll(test: &TestApp, browser: &Browser, flow_id: &str) -> (StatusCode, String) {
        send(
            test,
            flow_request(
                browser,
                "GET",
                &format!("/addon-redirect-flows/{flow_id}"),
                Value::Null,
            ),
        )
        .await
    }

    /// No refusal may echo the code, the state or the query string.
    fn assert_secret_free(body: &str) {
        assert!(!body.contains(CODE), "{body}");
        assert!(!body.contains(STATE), "{body}");
        assert!(!body.contains("state="), "{body}");
    }

    #[tokio::test]
    async fn delivers_the_callback_once_to_the_tab_that_started_the_flow() {
        let test = test_app().await;
        let browser = sign_in(&test);
        let flow_id = start(&test, &browser, "bank-sync").await;
        let (status, body) = poll(&test, &browser, &flow_id).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.ends_with(r#"{"status":"pending"}"#), "{body}");
        assert!(body.contains(r#""cache-control": "no-store""#), "{body}");

        let (status, body) = send(
            &test,
            callback_request(Some(&browser.cookie), "bank-sync", &callback_query(STATE)),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_secret_free(&body);

        // A second callback is refused the same way as any other.
        let (status, body) = send(
            &test,
            callback_request(Some(&browser.cookie), "bank-sync", &callback_query(STATE)),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_secret_free(&body);

        let (status, body) = poll(&test, &browser, &flow_id).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#""cache-control": "no-store""#), "{body}");
        let json: Value = serde_json::from_str(body.lines().last().unwrap()).unwrap();
        assert_eq!(
            json,
            json!({ "status": "completed", "result": { "code": CODE, "state": STATE } })
        );
        // Handed out once.
        let (status, body) = poll(&test, &browser, &flow_id).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_secret_free(&body);
    }

    #[tokio::test]
    async fn refuses_callbacks_that_do_not_belong_to_the_waiting_flow() {
        let test = test_app().await;
        let browser = sign_in(&test);
        let other_browser = sign_in(&test);
        let flow_id = start(&test, &browser, "bank-sync").await;

        let wrong_state = callback_query("0123456789abcdef-wrong");
        let right_state = callback_query(STATE);
        for (name, request) in [
            (
                "no cookie",
                callback_request(None, "bank-sync", &right_state),
            ),
            (
                "invalid cookie",
                callback_request(Some("wf_session=forged"), "bank-sync", &right_state),
            ),
            (
                "wrong state",
                callback_request(Some(&browser.cookie), "bank-sync", &wrong_state),
            ),
            (
                "other web session",
                callback_request(Some(&other_browser.cookie), "bank-sync", &right_state),
            ),
            (
                "other addon",
                callback_request(Some(&browser.cookie), "other-addon", &right_state),
            ),
        ] {
            let (status, body) = send(&test, request).await;
            assert!(
                status == StatusCode::NOT_FOUND || status == StatusCode::UNAUTHORIZED,
                "{name}: {status}"
            );
            assert_secret_free(&body);
        }

        // A cross-site post is refused before anything is checked.
        let mut cross_site = callback_request(Some(&browser.cookie), "bank-sync", &right_state);
        cross_site
            .headers_mut()
            .insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert_eq!(send(&test, cross_site).await.0, StatusCode::FORBIDDEN);

        // None of the refusals ended the flow.
        let (_, body) = poll(&test, &browser, &flow_id).await;
        assert!(body.ends_with(r#"{"status":"pending"}"#), "{body}");
        // And another web session cannot read or cancel it.
        assert_eq!(
            poll(&test, &other_browser, &flow_id).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn a_locked_or_changed_profile_session_ends_the_flow() {
        let test = test_app().await;
        let mut browser = sign_in(&test);
        let profile = test.root.registry.default_id().unwrap();
        let sessions = &test.root.registry.sessions;

        for change in ["revoked", "reissued"] {
            start(&test, &browser, "bank-sync").await;
            if change == "revoked" {
                sessions.revoke(&browser.owner).unwrap();
            } else {
                sessions
                    .issue(&browser.owner, profile, false, None)
                    .unwrap();
            }
            let (status, body) = send(
                &test,
                callback_request(Some(&browser.cookie), "bank-sync", &callback_query(STATE)),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{change}");
            assert_secret_free(&body);

            // The flow is gone, even for a later callback with a live session.
            browser.scope = sessions
                .issue(&browser.owner, profile, false, None)
                .unwrap()
                .scope_id;
            let (status, _) = send(
                &test,
                callback_request(Some(&browser.cookie), "bank-sync", &callback_query(STATE)),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{change}");
        }
    }

    #[tokio::test]
    async fn flow_routes_need_the_profile_scope_and_cancel_ends_the_flow() {
        let test = test_app().await;
        let browser = sign_in(&test);
        let flow_id = start(&test, &browser, "bank-sync").await;

        let mut stale_scope = flow_request(
            &browser,
            "GET",
            &format!("/addon-redirect-flows/{flow_id}"),
            Value::Null,
        );
        stale_scope.headers_mut().insert(
            PROFILE_SCOPE_HEADER,
            Uuid::new_v4().to_string().parse().unwrap(),
        );
        assert_ne!(send(&test, stale_scope).await.0, StatusCode::OK);

        let (status, _) = send(
            &test,
            flow_request(
                &browser,
                "DELETE",
                &format!("/addon-redirect-flows/{flow_id}"),
                Value::Null,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(
            send(
                &test,
                callback_request(Some(&browser.cookie), "bank-sync", &callback_query(STATE)),
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            poll(&test, &browser, &flow_id).await.0,
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn start_refuses_an_invalid_state_without_echoing_it() {
        let test = test_app().await;
        let browser = sign_in(&test);
        let (status, body) = send(
            &test,
            flow_request(
                &browser,
                "POST",
                "/addon-redirect-flows",
                json!({ "addonId": "bank-sync", "state": "short secret" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!body.contains("short secret"), "{body}");
    }
}
