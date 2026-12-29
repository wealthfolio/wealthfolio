//! Personal Access Token authentication for the `/mcp` endpoint.
//!
//! Token format: `wfp_` + 43-char base64url (no padding) of 32 OS-random
//! bytes. Lookup uses the first 12 chars after the prefix; verification is
//! a constant-time comparison of the SHA-256 hex of the full presented
//! string against stored hashes. Raw tokens are never stored or logged.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use subtle::ConstantTimeEq;
use wealthfolio_agent_tools::AgentScopeSet;
use wealthfolio_mcp::{ActorKind, McpAuthContext};
use wealthfolio_storage_sqlite::agent::PatRepository;

// Token format primitives are shared with the embedded Tauri server. Re-export
// so existing imports (`crate::mcp::auth::{generate_token, hash_token,
// token_prefix}`) keep working.
pub use wealthfolio_mcp::pat::{generate_token, hash_token, token_prefix};

/// Minimum interval between `last_used_at` writes per token.
const TOUCH_INTERVAL: Duration = Duration::from_secs(60);

/// Shared middleware state: repository handle plus a per-token throttle
/// for `last_used_at` writes.
#[derive(Clone)]
pub struct PatAuthState(Arc<Inner>);

struct Inner {
    repo: Arc<PatRepository>,
    last_touch: Mutex<HashMap<String, Instant>>,
}

impl PatAuthState {
    pub(crate) fn new(repo: Arc<PatRepository>) -> Self {
        Self(Arc::new(Inner {
            repo,
            last_touch: Mutex::new(HashMap::new()),
        }))
    }
}

/// Rejects requests without a valid, unrevoked, unexpired PAT. On success
/// injects the [`McpAuthContext`] the MCP handler requires.
pub async fn require_pat(
    State(auth): State<PatAuthState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    let Some(presented) = bearer_pat(req.headers()) else {
        return unauthorized();
    };
    let context = match authenticate(&auth.0, presented) {
        Ok(Some(context)) => context,
        Ok(None) => return unauthorized(),
        Err(error) => {
            tracing::error!("Could not check an MCP access token: {error}");
            return unavailable();
        }
    };

    req.extensions_mut().insert(context);
    next.run(req).await
}

/// The bearer token, if it has the PAT shape. Only shape is checked here, so
/// `/mcp` can reject requests that cannot authenticate before it opens a
/// profile; [`require_pat`] still verifies the token.
pub(crate) fn bearer_pat(headers: &HeaderMap) -> Option<&str> {
    let presented = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?;
    token_prefix(presented).map(|_| presented)
}

/// Validates the presented token and returns the auth context to inject:
/// `None` for a token that is not valid, an error when it could not be looked
/// up.
fn authenticate(
    inner: &Inner,
    presented: &str,
) -> wealthfolio_core::Result<Option<McpAuthContext>> {
    let Some(prefix) = token_prefix(presented) else {
        return Ok(None);
    };
    let presented_hash = hash_token(presented);
    let candidates = inner.repo.find_by_prefix(prefix)?;

    let now = chrono::Utc::now();
    let Some(matched) = candidates.into_iter().find(|candidate| {
        let stored = candidate.token_hash.as_bytes();
        let received = presented_hash.as_bytes();
        received.len() == stored.len() && bool::from(received.ct_eq(stored))
    }) else {
        return Ok(None);
    };

    if matched.revoked_at.is_some() {
        return Ok(None);
    }
    if let Some(expires_at) = &matched.expires_at {
        // Unparseable expiry fails closed.
        match chrono::DateTime::parse_from_rfc3339(expires_at) {
            Ok(expiry) if expiry >= now => {}
            _ => return Ok(None),
        }
    }

    touch_last_used(inner, &matched.id);

    let scopes: Vec<String> = serde_json::from_str(&matched.scopes_json).unwrap_or_default();
    Ok(Some(McpAuthContext {
        actor_kind: ActorKind::Pat,
        actor_fingerprint: format!("sha256:{}", &presented_hash[..16]),
        granted_scopes: AgentScopeSet::from_strs(scopes.iter().map(String::as_str)),
    }))
}

/// Updates `last_used_at` at most once per [`TOUCH_INTERVAL`] per token,
/// off the request path.
fn touch_last_used(inner: &Inner, token_id: &str) {
    let should_touch = {
        let mut map = match inner.last_touch.lock() {
            Ok(map) => map,
            Err(poisoned) => {
                let mut map = poisoned.into_inner();
                // Throttling is disposable; token validation never uses this cache.
                map.clear();
                inner.last_touch.clear_poison();
                tracing::warn!("Reset token usage timestamp cache after an internal error");
                map
            }
        };
        match map.get(token_id) {
            Some(last) if last.elapsed() < TOUCH_INTERVAL => false,
            _ => {
                map.insert(token_id.to_string(), Instant::now());
                true
            }
        }
    };
    if should_touch {
        let repo = inner.repo.clone();
        let token_id = token_id.to_string();
        tokio::spawn(async move {
            if let Err(err) = repo.touch_last_used(&token_id).await {
                tracing::warn!("Failed to update PAT last_used_at: {err}");
            }
        });
    }
}

/// 401 with a JSON-RPC-shaped body so MCP clients surface a useful error.
pub(crate) fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"jsonrpc":"2.0","error":{"code":-32000,"message":"Unauthorized: a valid personal access token is required"},"id":null}"#,
    )
        .into_response()
}

/// 503 when the token could not be looked up. The request did not reach a
/// tool, so sending it again is safe.
fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::RETRY_AFTER, "1"),
        ],
        r#"{"jsonrpc":"2.0","error":{"code":-32000,"message":"Server busy: the access token could not be checked and nothing was run. Try again."},"id":null}"#,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;
    use wealthfolio_storage_sqlite::{agent::NewPersonalAccessToken, db};

    #[tokio::test]
    async fn poisoned_timestamp_cache_is_reset_without_bypassing_authentication() {
        let dir = tempfile::tempdir().unwrap();
        let access = db::DbAccess::plaintext(dir.path().join("auth.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let (writer, task) =
            db::write_actor::spawn_writer_with_outbox_observer((*pool).clone(), Arc::new(|| {}))
                .unwrap();
        let repo = Arc::new(PatRepository::new(pool, writer.clone()));
        let token = generate_token();
        let row = repo
            .create(NewPersonalAccessToken {
                name: "test".into(),
                token_prefix: token_prefix(&token).unwrap().into(),
                token_hash: hash_token(&token),
                scopes_json: "[]".into(),
                expires_at: None,
            })
            .await
            .unwrap();
        let inner = Inner {
            repo,
            last_touch: Mutex::new(HashMap::new()),
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut cache = inner.last_touch.lock().unwrap();
            cache.insert("stale".into(), Instant::now());
            panic!("interrupted timestamp update");
        }));
        assert!(authenticate(&inner, "invalid").unwrap().is_none());
        assert!(authenticate(&inner, &token).unwrap().is_some());
        assert!(!inner.last_touch.is_poisoned());
        {
            let cache = inner.last_touch.lock().unwrap();
            assert_eq!(cache.len(), 1);
            assert!(cache.contains_key(&row.id));
        }
        writer.shutdown().await;
        task.join().await;
    }

    /// A lookup that fails says the server is busy, not that the token is
    /// wrong: a client drops a refused token but can send the call again.
    #[tokio::test]
    async fn a_failed_token_lookup_is_not_a_refused_token() {
        let dir = tempfile::tempdir().unwrap();
        let access = db::DbAccess::plaintext(dir.path().join("auth.db").to_str().unwrap());
        access.prepare().unwrap();
        // No migrations: the token table is missing, so every lookup fails.
        let pool = access.create_pool().unwrap();
        let (writer, task) =
            db::write_actor::spawn_writer_with_outbox_observer((*pool).clone(), Arc::new(|| {}))
                .unwrap();
        let auth = PatAuthState::new(Arc::new(PatRepository::new(pool, writer.clone())));
        let router = axum::Router::new()
            .route("/mcp", axum::routing::post(|| async { "reached" }))
            .layer(axum::middleware::from_fn_with_state(auth, require_pat));
        for (token, expected) in [
            (generate_token(), StatusCode::SERVICE_UNAVAILABLE),
            ("invalid".to_string(), StatusCode::UNAUTHORIZED),
        ] {
            let request = Request::post("/mcp")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), expected);
        }
        writer.shutdown().await;
        task.join().await;
    }
}
