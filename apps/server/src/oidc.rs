//! Optional OIDC SSO for the web/server build.
//!
//! OIDC is *authentication only*: a successful Authorization-Code + PKCE flow
//! converges on the exact same `wf_session` JWT cookie that password login mints
//! (see [`crate::auth::AuthManager::issue_session_cookie`]). Everything past the
//! cookie (`require_jwt`, sliding refresh, the frontend `AuthGate`) is unchanged.
//!
//! The per-login transaction state (PKCE verifier, nonce, CSRF token) is kept in
//! a short-lived **encrypted** cookie rather than server memory, so the flow is
//! stateless and survives restarts.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use axum::{
    extract::{Query, State},
    http::{
        header::{COOKIE, SET_COOKIE},
        HeaderMap, HeaderValue,
    },
    response::{IntoResponse, Redirect, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
use openidconnect::{
    core::{CoreAuthenticationFlow, CoreClient, CoreIdTokenClaims, CoreProviderMetadata},
    AsyncHttpClient, AuthorizationCode, ClaimsVerificationError, ClientId, ClientSecret, CsrfToken,
    HttpClientError, HttpRequest, HttpResponse, IssuerUrl, Nonce as OidcNonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use rand::{rand_core::UnwrapErr, rngs::SysRng, Rng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::auth::{AuthError, AuthState, LoginResponse};

const TX_COOKIE_NAME: &str = "wf_oidc_tx";
const TX_COOKIE_PATH: &str = "/api/v1/auth/oidc";
const TX_COOKIE_TTL_SECS: u64 = 300;

/// Holds the encrypted ID token so logout can send it as `id_token_hint` for
/// RP-Initiated Logout. Scoped to the OIDC routes only.
const ID_COOKIE_NAME: &str = "wf_oidc_id";
const ID_COOKIE_PATH: &str = "/api/v1/auth/oidc";
/// Cap the encrypted id-token cookie value so the whole cookie stays under the
/// ~4 KB per-cookie limit browsers enforce; oversized tokens fall back to local
/// logout rather than being silently dropped.
const ID_COOKIE_MAX_VALUE_LEN: usize = 3500;
/// Lifetime of the `wf_oidc_id` logout-hint cookie. Decoupled from the session
/// TTL on purpose: `wf_session` slides (it is re-issued past 50% of its TTL in
/// `require_jwt`), but this cookie is set only once at the callback. Pinning it
/// to the initial session TTL would let it expire under an actively-refreshed
/// session, after which logout would silently degrade to local-only. A long
/// fixed lifetime keeps the `id_token_hint` available for the life of the
/// session; an expired hint is still accepted by IdPs for RP-Initiated Logout.
const ID_COOKIE_TTL_SECS: u64 = 30 * 24 * 60 * 60; // 30 days

/// Lifetime of a minted one-time session code. Short on purpose: the code is
/// bearer-equivalent to the session JWT, and the deep-link round trip takes
/// seconds. Single-use (see [`OidcManager::redeem_session_code`]).
const OIDC_CODE_TTL_SECS: u64 = 120;

/// A minted one-time code for handing a session to a client that cannot
/// receive the cookie (the Tauri shell's OIDC return, see
/// [`oidc_callback`]). The code maps to the already-minted session JWT; it
/// is not a second credential — redeeming it returns that same token.
struct OidcCode {
    token: String,
    challenge: String,
    expires_at: Instant,
}

/// Outstanding one-time session codes. Kept separate from [`OidcManager`] so
/// the mint/redeem rules are unit-testable without OIDC discovery.
#[derive(Default)]
struct SessionCodeStore {
    codes: RwLock<HashMap<String, OidcCode>>,
}

impl SessionCodeStore {
    /// Mint a one-time code for an already-minted session JWT. The code is
    /// 256-bit random, single-use, and expires after the given TTL; it is
    /// returned to the client through the deep-link redirect, which the
    /// browser never sees as a cookie (see [`oidc_callback`]).
    fn mint(&self, token: String, challenge: String, ttl: Duration) -> String {
        let mut bytes = [0u8; 32];
        UnwrapErr(SysRng).fill_bytes(&mut bytes);
        let code = BASE64URL.encode(bytes);
        let mut codes = self.codes.write().unwrap_or_else(|e| e.into_inner());
        codes.retain(|_, entry| entry.expires_at > Instant::now());
        codes.insert(
            code.clone(),
            OidcCode {
                token,
                challenge,
                expires_at: Instant::now() + ttl,
            },
        );
        code
    }

    /// Verify the app's proof before consuming the code.
    fn redeem(&self, code: &str, verifier: &str) -> Option<String> {
        if !valid_handoff_value(verifier) {
            return None;
        }
        let mut codes = self.codes.write().unwrap_or_else(|e| e.into_inner());
        let entry = codes.get(code)?;
        let challenge = handoff_challenge(verifier);
        if entry.expires_at <= Instant::now()
            || !constant_time_eq(entry.challenge.as_bytes(), challenge.as_bytes())
        {
            return None;
        }
        codes.remove(code).map(|entry| entry.token)
    }
}
#[derive(Clone, Debug)]
pub struct OidcConfig {
    pub issuer_url: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_url: String,
    pub scopes: Vec<String>,
    pub allowed_emails: Vec<String>,
    pub allowed_subs: Vec<String>,
    /// Where the IdP returns the browser after RP-Initiated Logout. Must be
    /// registered with the IdP. When `None`, the param is omitted (the IdP shows
    /// its own post-logout page), which maximizes provider compatibility.
    pub post_logout_redirect_url: Option<String>,
    /// Whether to perform RP-Initiated Logout when the IdP supports it.
    /// Default `true`; set `WF_OIDC_RP_LOGOUT=false` to force local-only logout.
    pub rp_logout: bool,
    /// Optional PEM bundle (`WF_OIDC_CA_FILE`) of extra root certificates trusted
    /// for OIDC traffic only, for IdPs behind a private CA (step-ca, internal PKI).
    /// The bundled Mozilla roots stay trusted; this only adds to them.
    pub ca_file: Option<String>,
}

impl OidcConfig {
    /// Reads `WF_OIDC_*` from the environment. Returns `None` when OIDC is not
    /// configured. Returns an error for incomplete or unsafe configuration.
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let issuer_url = env_nonempty("WF_OIDC_ISSUER_URL");
        let client_id = env_nonempty("WF_OIDC_CLIENT_ID");

        match (issuer_url, client_id) {
            (None, None) => Ok(None),
            (Some(issuer_url), Some(client_id)) => {
                let redirect_url = env_nonempty("WF_OIDC_REDIRECT_URL").ok_or_else(|| {
                    anyhow::anyhow!(
                        "WF_OIDC_REDIRECT_URL must be set when OIDC is enabled, \
                         e.g. https://your.host/api/v1/auth/oidc/callback"
                    )
                })?;
                let scopes = env_nonempty("WF_OIDC_SCOPES")
                    .map(|s| s.split_whitespace().map(str::to_string).collect::<Vec<_>>())
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec!["openid".into(), "email".into(), "profile".into()]);
                let allowed_emails = csv_list("WF_OIDC_ALLOWED_EMAILS");
                let allowed_subs = csv_list("WF_OIDC_ALLOWED_SUBS");

                // Fail closed: an empty allowlist grants every user the IdP
                // authenticates full access to this instance, which is dangerous
                // on a shared / multi-tenant / self-signup IdP. Require an explicit
                // opt-in so a missing allowlist can never silently mean "open".
                let allow_any = env_nonempty("WF_OIDC_ALLOW_ANY")
                    .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
                    .unwrap_or(false);
                if allowed_emails.is_empty() && allowed_subs.is_empty() && !allow_any {
                    anyhow::bail!(
                        "OIDC is enabled without an allowlist. Set WF_OIDC_ALLOWED_EMAILS \
                         and/or WF_OIDC_ALLOWED_SUBS to restrict who may sign in. To \
                         intentionally allow ANY user your IdP authenticates (only safe on \
                         a dedicated single-user IdP), set WF_OIDC_ALLOW_ANY=true."
                    );
                }
                // The "running with an open allowlist" warning is emitted in
                // `OidcManager::discover`, not here: `from_env` runs before
                // `init_tracing()` in `main`, so a warning logged here would be
                // dropped (no subscriber installed yet).

                // Default true; only "false"/"0"/"no" disable RP-initiated logout.
                let rp_logout = env_nonempty("WF_OIDC_RP_LOGOUT")
                    .map(|v| !matches!(v.to_ascii_lowercase().as_str(), "false" | "0" | "no"))
                    .unwrap_or(true);

                Ok(Some(Self {
                    issuer_url,
                    client_id,
                    client_secret: env_nonempty("WF_OIDC_CLIENT_SECRET"),
                    redirect_url,
                    scopes,
                    allowed_emails,
                    allowed_subs,
                    post_logout_redirect_url: env_nonempty("WF_OIDC_POST_LOGOUT_REDIRECT_URL"),
                    rp_logout,
                    ca_file: env_nonempty("WF_OIDC_CA_FILE"),
                }))
            }
            _ => anyhow::bail!(
                "OIDC is partially configured: set BOTH WF_OIDC_ISSUER_URL and \
                 WF_OIDC_CLIENT_ID, or neither."
            ),
        }
    }
}

/// Holds the discovered provider metadata and the parameters needed to rebuild a
/// `CoreClient` per request (rebuilding is cheap and avoids storing the client's
/// verbose typestate generics in a struct field).
pub struct OidcManager {
    /// Discovered provider metadata, JWKS included. Behind a lock so it can be
    /// re-fetched when the IdP rotates its signing keys (see
    /// [`Self::refresh_provider_metadata`]).
    provider_metadata: RwLock<CoreProviderMetadata>,
    /// Kept for re-discovery.
    issuer_url: IssuerUrl,
    client_id: ClientId,
    /// Raw client id string, used for the `client_id` logout parameter.
    client_id_str: String,
    client_secret: Option<ClientSecret>,
    redirect_url: RedirectUrl,
    scopes: Vec<String>,
    /// Lowercased for case-insensitive comparison.
    allowed_emails: Vec<String>,
    allowed_subs: Vec<String>,
    /// `end_session_endpoint` from discovery, if the IdP advertises one.
    end_session_endpoint: Option<String>,
    post_logout_redirect_url: Option<String>,
    rp_logout: bool,
    http_client: OidcHttpClient,
    encryption_key: [u8; 32],
    /// Outstanding one-time session codes (see [`Self::mint_session_code`]).
    codes: SessionCodeStore,
}

/// openidconnect's HTTP transport on the workspace reqwest. openidconnect 4 only
/// ships a client for reqwest 0.12; this is the same code (oauth2's
/// `reqwest_client.rs`, also published as `oauth2-reqwest`) for our version.
struct OidcHttpClient(reqwest::Client);

impl<'c> AsyncHttpClient<'c> for OidcHttpClient {
    type Error = HttpClientError<reqwest::Error>;
    type Future =
        Pin<Box<dyn Future<Output = Result<HttpResponse, Self::Error>> + Send + Sync + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        Box::pin(async move {
            let response = self
                .0
                .execute(request.try_into().map_err(Box::new)?)
                .await
                .map_err(Box::new)?;

            let mut builder = openidconnect::http::Response::builder()
                .status(response.status())
                .version(response.version());
            for (name, value) in response.headers() {
                builder = builder.header(name, value);
            }

            builder
                .body(response.bytes().await.map_err(Box::new)?.to_vec())
                .map_err(HttpClientError::Http)
        })
    }
}

impl OidcManager {
    /// Performs OIDC discovery against the issuer. Called once at startup.
    pub async fn discover(config: &OidcConfig, encryption_key: [u8; 32]) -> anyhow::Result<Self> {
        // Disallow redirects: discovery and token endpoints must be hit directly.
        // Bounded timeouts so a slow/unreachable IdP can't hang startup discovery
        // or tie up a worker during the token exchange in `oidc_callback`.
        // The bundled roots every client uses; `WF_OIDC_CA_FILE` adds to them.
        let mut builder = wealthfolio_http::client_builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10));
        if let Some(path) = config.ca_file.as_deref() {
            builder = builder.tls_certs_merge(load_extra_roots(path)?);
        }
        // `load_extra_roots` only splits the PEM blocks; the certificates inside
        // are parsed here, so a corrupt one surfaces as a build error.
        let http_client = builder
            .build()
            .map_err(|e| match config.ca_file.as_deref() {
                Some(path) => anyhow::anyhow!(
                    "Invalid certificate in WF_OIDC_CA_FILE {path}: {}",
                    error_chain(&e)
                ),
                None => e.into(),
            })?;
        let http_client = OidcHttpClient(http_client);

        let issuer = IssuerUrl::new(config.issuer_url.clone())
            .map_err(|e| anyhow::anyhow!("Invalid WF_OIDC_ISSUER_URL: {e}"))?;
        let provider_metadata = CoreProviderMetadata::discover_async(issuer.clone(), &http_client)
            .await
            .map_err(|e| anyhow::anyhow!("OIDC discovery failed: {}", error_chain(&e)))?;
        let redirect_url = RedirectUrl::new(config.redirect_url.clone())
            .map_err(|e| anyhow::anyhow!("Invalid WF_OIDC_REDIRECT_URL: {e}"))?;

        // Reachable only when WF_OIDC_ALLOW_ANY=true (otherwise `from_env` refuses
        // to start with an empty allowlist). Logged here, not in `from_env`, which
        // runs before tracing is initialized in `main` and would drop the warning.
        if config.allowed_emails.is_empty() && config.allowed_subs.is_empty() {
            tracing::warn!(
                "OIDC allowlist is disabled (WF_OIDC_ALLOW_ANY=true): ANY user your IdP \
                 authenticates will be granted full access to this instance. Set \
                 WF_OIDC_ALLOWED_EMAILS or WF_OIDC_ALLOWED_SUBS to restrict access."
            );
        }

        // `end_session_endpoint` belongs to the RP-Initiated Logout spec and is
        // not part of CoreProviderMetadata, so read it from the discovery doc
        // directly. Best-effort: absence just means logout stays local-only.
        let end_session_endpoint = if config.rp_logout {
            fetch_end_session_endpoint(&http_client.0, &config.issuer_url).await
        } else {
            None
        };

        Ok(Self {
            provider_metadata: RwLock::new(provider_metadata),
            issuer_url: issuer,
            client_id: ClientId::new(config.client_id.clone()),
            client_id_str: config.client_id.clone(),
            client_secret: config.client_secret.clone().map(ClientSecret::new),
            redirect_url,
            scopes: config.scopes.clone(),
            allowed_emails: config
                .allowed_emails
                .iter()
                .map(|e| e.to_ascii_lowercase())
                .collect(),
            allowed_subs: config.allowed_subs.clone(),
            end_session_endpoint,
            post_logout_redirect_url: config.post_logout_redirect_url.clone(),
            rp_logout: config.rp_logout,
            http_client,
            encryption_key,
            codes: SessionCodeStore::default(),
        })
    }

    fn client(
        &self,
    ) -> openidconnect::core::CoreClient<
        openidconnect::EndpointSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointNotSet,
        openidconnect::EndpointMaybeSet,
        openidconnect::EndpointMaybeSet,
    > {
        let provider_metadata = self
            .provider_metadata
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        CoreClient::from_provider_metadata(
            provider_metadata,
            self.client_id.clone(),
            self.client_secret.clone(),
        )
        .set_redirect_uri(self.redirect_url.clone())
    }

    /// Re-runs discovery so the next [`Self::client`] verifies against the
    /// IdP's current JWKS. Called when ID-token signature verification fails:
    /// the metadata cached at startup goes stale when the IdP rotates its
    /// signing keys, which would otherwise fail every login until a restart.
    async fn refresh_provider_metadata(&self) -> anyhow::Result<()> {
        let fresh =
            CoreProviderMetadata::discover_async(self.issuer_url.clone(), &self.http_client)
                .await
                .map_err(|e| anyhow::anyhow!("OIDC re-discovery failed: {}", error_chain(&e)))?;
        *self
            .provider_metadata
            .write()
            .unwrap_or_else(|e| e.into_inner()) = fresh;
        Ok(())
    }

    /// Whether the authenticated subject/email is permitted. Extracts the claim
    /// primitives and delegates to [`check_allowlist`] (kept pure for testing).
    fn is_allowed(&self, claims: &CoreIdTokenClaims) -> bool {
        check_allowlist(
            &self.allowed_emails,
            &self.allowed_subs,
            claims.subject().as_str(),
            claims.email().map(|e| e.as_str()),
            claims.email_verified(),
        )
    }

    /// Mint a one-time code for an already-minted session JWT. The code is
    /// 256-bit random, single-use, and expires after [`OIDC_CODE_TTL_SECS`];
    /// it is returned to the client through the deep-link redirect, which
    /// the browser never sees as a cookie (see [`oidc_callback`]).
    fn mint_session_code(&self, token: String, challenge: String) -> String {
        self.codes
            .mint(token, challenge, Duration::from_secs(OIDC_CODE_TTL_SECS))
    }

    /// Redeem a code once, with proof from the app that started sign-in.
    fn redeem_session_code(&self, code: &str, verifier: &str) -> Option<String> {
        self.codes.redeem(code, verifier)
    }
}

/// Allowlist policy, split from claim extraction so it is unit-testable.
///
/// - No allowlist configured → any authenticated subject is allowed.
/// - `sub` match → allowed (stable, issuer-scoped; the strong control).
/// - `email` match → allowed **only** when the IdP asserts `email_verified`,
///   since an unverified email can be attacker-chosen on multi-tenant or
///   self-signup IdPs. `allowed_emails` is expected already lowercased.
fn check_allowlist(
    allowed_emails: &[String],
    allowed_subs: &[String],
    sub: &str,
    email: Option<&str>,
    email_verified: Option<bool>,
) -> bool {
    if allowed_emails.is_empty() && allowed_subs.is_empty() {
        return true;
    }
    if !allowed_subs.is_empty() && allowed_subs.iter().any(|s| s == sub) {
        return true;
    }
    if !allowed_emails.is_empty() {
        if email_verified == Some(true) {
            if let Some(email) = email {
                let email = email.to_ascii_lowercase();
                if allowed_emails.iter().any(|e| e == &email) {
                    return true;
                }
            }
        } else if email.is_some() {
            tracing::warn!(
                "OIDC: ignoring an unverified `email` claim for the allowlist. \
                 Prefer WF_OIDC_ALLOWED_SUBS, or use an IdP that sets email_verified."
            );
        }
    }
    false
}

/// Per-login transaction state stored (encrypted) in the `wf_oidc_tx` cookie.
#[derive(Serialize, Deserialize)]
struct OidcTx {
    pkce_verifier: String,
    nonce: String,
    csrf: String,
    /// SHA-256 challenge binding a native handoff to the app that initiated it.
    #[serde(default)]
    handoff_challenge: Option<String>,
}

#[derive(Deserialize)]
pub struct LoginQuery {
    token_session: Option<String>,
    handoff_challenge: Option<String>,
}

fn valid_handoff_value(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn handoff_challenge(verifier: &str) -> String {
    hex::encode(Sha256::digest(verifier.as_bytes()))
}

/// Where the callback sends the browser after a successful login. Plain
/// browsers land back on the app at `/`; a client that asked for a token
/// session (the Tauri shell, `?token_session=1`) is sent to the app's deep
/// link with a one-time code, because the WebView's navigation to the
/// server origin has no Tauri IPC and the cookie does not survive there.
fn oidc_success_target(challenge: Option<&str>, code: Option<&str>) -> String {
    match (challenge, code) {
        (Some(challenge), Some(code)) => {
            format!("wealthfolio://oidc-callback?code={code}&state={challenge}")
        }
        _ => "/".to_string(),
    }
}

/// Where the callback sends a token-session client when the flow fails after
/// the transaction was recovered. Plain browsers keep the `/?oidc_error=`
/// page; a token-session client gets the same code on its deep link so the
/// app can surface it instead of stranding the WebView on the server origin.
fn oidc_error_target(challenge: Option<&str>, code: &str) -> String {
    if let Some(challenge) = challenge {
        format!("wealthfolio://oidc-callback?error={code}&state={challenge}")
    } else {
        format!("/?oidc_error={code}")
    }
}

/// `GET /api/v1/auth/oidc/login` — start the flow: build the authorize URL and
/// stash PKCE/nonce/CSRF in an encrypted cookie, then redirect to the IdP.
/// `?token_session=1` marks a client that cannot receive the session cookie
/// (the Tauri shell): the callback returns it a one-time code on its deep
/// link instead of landing it on the server origin.
pub async fn oidc_login(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<LoginQuery>,
) -> Response {
    let Some(oidc) = state.oidc.clone() else {
        return error_redirect("oidc_not_configured");
    };

    let handoff_challenge = if query.token_session.as_deref() == Some("1") {
        let Some(challenge) = query
            .handoff_challenge
            .filter(|challenge| valid_handoff_value(challenge))
        else {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                "Invalid native sign-in challenge",
            )
                .into_response();
        };
        Some(challenge)
    } else {
        None
    };

    let (pkce_challenge, pkce_verifier) = PkceCodeChallenge::new_random_sha256();
    let client = oidc.client();
    let mut authorize = client.authorize_url(
        CoreAuthenticationFlow::AuthorizationCode,
        CsrfToken::new_random,
        OidcNonce::new_random,
    );
    // `openid` is added by the AuthorizationCode flow; add the rest.
    for scope in &oidc.scopes {
        if scope != "openid" {
            authorize = authorize.add_scope(Scope::new(scope.clone()));
        }
    }
    let (auth_url, csrf, nonce) = authorize.set_pkce_challenge(pkce_challenge).url();

    let tx = OidcTx {
        pkce_verifier: pkce_verifier.secret().clone(),
        nonce: nonce.secret().clone(),
        csrf: csrf.secret().clone(),
        handoff_challenge,
    };
    let Ok(encrypted) = encrypt_tx(&oidc.encryption_key, &tx) else {
        return error_redirect("oidc_internal");
    };
    let cookie = build_tx_cookie(
        &encrypted,
        TX_COOKIE_TTL_SECS,
        cookie_secure(&state, &headers),
    );

    let mut response = Redirect::to(auth_url.as_str()).into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().insert(SET_COOKIE, val);
    }
    response
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// `GET /api/v1/auth/oidc/callback` — finish the flow: verify state, exchange the
/// code, validate the ID token, enforce the allowlist, then mint `wf_session`.
pub async fn oidc_callback(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<CallbackQuery>,
) -> Response {
    let Some(oidc) = state.oidc.clone() else {
        return error_redirect("oidc_not_configured");
    };

    if query.code.is_none() && query.error.is_none() {
        return error_redirect("oidc_missing_params");
    }
    // Recover the transaction before returning to a native attempt, and verify
    // the IdP state even when the provider returns an error instead of a code.
    let Some(tx_cookie) = read_cookie(&headers, TX_COOKIE_NAME) else {
        return error_redirect("oidc_expired");
    };
    let Ok(tx) = decrypt_tx(&oidc.encryption_key, &tx_cookie) else {
        return error_redirect("oidc_expired");
    };
    let challenge = tx.handoff_challenge.as_deref();
    let Some(returned_state) = query.state else {
        return error_redirect("oidc_missing_params");
    };
    if !constant_time_eq(tx.csrf.as_bytes(), returned_state.as_bytes()) {
        return error_redirect("oidc_state_mismatch");
    }
    if let Some(err) = query.error {
        tracing::warn!("OIDC provider returned an error: {err}");
        return error_redirect_for(challenge, "oidc_provider_error");
    }
    let Some(code) = query.code else {
        return error_redirect_for(challenge, "oidc_missing_params");
    };

    let client = oidc.client();
    let exchange = match client.exchange_code(AuthorizationCode::new(code)) {
        Ok(req) => req,
        Err(e) => {
            tracing::warn!("OIDC token endpoint unavailable: {e}");
            return error_redirect_for(challenge, "oidc_exchange_failed");
        }
    };
    let token_response = match exchange
        .set_pkce_verifier(PkceCodeVerifier::new(tx.pkce_verifier))
        .request_async(&oidc.http_client)
        .await
    {
        Ok(tr) => tr,
        Err(e) => {
            tracing::warn!("OIDC token exchange failed: {e}");
            return error_redirect_for(challenge, "oidc_exchange_failed");
        }
    };

    let Some(id_token) = token_response.id_token() else {
        return error_redirect_for(challenge, "oidc_no_id_token");
    };
    let verifier = client.id_token_verifier();
    let nonce = OidcNonce::new(tx.nonce);
    let claims = match id_token.claims(&verifier, &nonce) {
        Ok(claims) => claims,
        Err(ClaimsVerificationError::SignatureVerification(e)) => {
            // The JWKS cached at startup goes stale when the IdP rotates its
            // signing keys; re-discover and retry once. Only reachable after a
            // successful PKCE-verified code exchange, so unauthenticated
            // traffic cannot drive re-discovery load against the IdP.
            tracing::warn!(
                "OIDC ID token signature verification failed ({e}); refreshing \
                 provider metadata and retrying"
            );
            if let Err(e) = oidc.refresh_provider_metadata().await {
                tracing::warn!("{e}");
                return error_redirect_for(challenge, "oidc_invalid_token");
            }
            let refreshed_client = oidc.client();
            let refreshed_verifier = refreshed_client.id_token_verifier();
            match id_token.claims(&refreshed_verifier, &nonce) {
                Ok(claims) => claims,
                Err(e) => {
                    tracing::warn!("OIDC ID token verification failed after JWKS refresh: {e}");
                    return error_redirect_for(challenge, "oidc_invalid_token");
                }
            }
        }
        Err(e) => {
            tracing::warn!("OIDC ID token verification failed: {e}");
            return error_redirect_for(challenge, "oidc_invalid_token");
        }
    };

    if !oidc.is_allowed(claims) {
        tracing::warn!("OIDC login denied: subject not in allowlist");
        return error_redirect_for(challenge, "oidc_forbidden");
    }

    // Capture the raw ID token JWT now, for RP-Initiated Logout (id_token_hint).
    let id_token_str = id_token.to_string();

    // Mint the shared session cookie. `auth` is always present when OIDC is on.
    let Some(auth) = state.auth.clone() else {
        return error_redirect_for(challenge, "oidc_internal");
    };
    let secure = cookie_secure(&state, &headers);
    let Ok((token, session_cookie, _ttl_secs)) = auth.issue_session_cookie(&headers) else {
        return error_redirect_for(challenge, "oidc_internal");
    };

    let code = challenge.map(|challenge| oidc.mint_session_code(token, challenge.to_owned()));
    let mut response =
        Redirect::to(&oidc_success_target(challenge, code.as_deref())).into_response();
    let out = response.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&clear_tx_cookie()) {
        out.append(SET_COOKIE, val);
    }
    if challenge.is_some() {
        // The system browser only hosts the IdP flow for this attempt.
        return response;
    }
    if let Ok(val) = HeaderValue::from_str(&session_cookie) {
        out.append(SET_COOKIE, val);
    }
    // Persist the encrypted ID token only when RP-Initiated Logout can use it,
    // and only when it fits in a cookie. Oversized tokens (e.g. many group
    // claims) would be silently dropped by the browser, so degrade to local
    // logout intentionally instead.
    if oidc.rp_logout && oidc.end_session_endpoint.is_some() {
        match encrypt_bytes(&oidc.encryption_key, id_token_str.as_bytes()) {
            Ok(encrypted_id) if encrypted_id.len() <= ID_COOKIE_MAX_VALUE_LEN => {
                if let Ok(val) = HeaderValue::from_str(&build_id_cookie(
                    &encrypted_id,
                    ID_COOKIE_TTL_SECS,
                    secure,
                )) {
                    out.append(SET_COOKIE, val);
                }
            }
            Ok(_) => tracing::warn!(
                "OIDC id_token is too large to store in a cookie; logout will fall \
                 back to local-only for this session."
            ),
            Err(_) => {}
        }
    }
    response
}

/// `POST /api/v1/auth/oidc/code` — redeem a one-time code from the deep-link
/// return for its session JWT (see [`OidcManager::mint_session_code`]).
/// The code is single-use and short-lived; an unknown, replayed, or expired
/// code is a plain 401 that reveals nothing about which case it was. The
/// token is re-validated before it is returned, so a session that has since
/// expired cannot be revived through the code.
#[derive(Deserialize)]
pub struct RedeemCodeRequest {
    code: String,
    verifier: String,
}

pub async fn oidc_redeem_code(
    State(state): State<AuthState>,
    Json(payload): Json<RedeemCodeRequest>,
) -> Result<Json<LoginResponse>, AuthError> {
    let Some(oidc) = state.oidc.clone() else {
        return Err(AuthError::Unauthorized);
    };
    let Some(token) = oidc.redeem_session_code(&payload.code, &payload.verifier) else {
        return Err(AuthError::Unauthorized);
    };
    let Some(auth) = state.auth.clone() else {
        return Err(AuthError::Unauthorized);
    };
    auth.validate_token(&token)?;
    Ok(Json(LoginResponse {
        authenticated: true,
        expires_in: auth.expires_in().as_secs(),
        token: Some(token),
    }))
}

/// `GET /api/v1/auth/oidc/logout` — always clears the local session, and when
/// the IdP advertises `end_session_endpoint` AND this browser has an OIDC
/// session (the encrypted ID-token cookie), redirects to the provider for
/// RP-Initiated Logout. Otherwise redirects locally to `/`. Password sessions
/// (no ID-token cookie) therefore only get a local logout.
pub async fn oidc_logout(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let secure = cookie_secure(&state, &headers);

    let target = state
        .oidc
        .as_ref()
        .filter(|oidc| oidc.rp_logout)
        .and_then(|oidc| {
            let end_session = oidc.end_session_endpoint.as_ref()?;
            // Only redirect to the IdP when this browser actually signed in via OIDC.
            let id_token_hint = read_cookie(&headers, ID_COOKIE_NAME)
                .and_then(|c| decrypt_bytes(&oidc.encryption_key, &c).ok())
                .and_then(|bytes| String::from_utf8(bytes).ok())?;
            Some(build_end_session_url(
                end_session,
                &oidc.client_id_str,
                Some(&id_token_hint),
                oidc.post_logout_redirect_url.as_deref(),
            ))
        })
        .unwrap_or_else(|| "/".to_string());

    let mut response = Redirect::to(&target).into_response();
    let out = response.headers_mut();
    if let Ok(val) = HeaderValue::from_str(&crate::auth::clear_session_cookie(secure)) {
        out.append(SET_COOKIE, val);
    }
    if let Ok(val) = HeaderValue::from_str(&clear_id_cookie()) {
        out.append(SET_COOKIE, val);
    }
    response
}

/// Best-effort read of `end_session_endpoint` from the discovery document.
/// `end_session_endpoint` is part of the RP-Initiated Logout spec (not core
/// discovery), so it is fetched separately; absence keeps logout local-only.
async fn fetch_end_session_endpoint(client: &reqwest::Client, issuer_url: &str) -> Option<String> {
    let base = issuer_url.trim_end_matches('/');
    let url = format!("{base}/.well-known/openid-configuration");
    let doc = client
        .get(url)
        .send()
        .await
        .ok()?
        .json::<serde_json::Value>()
        .await
        .ok()?;
    let endpoint = doc
        .get("end_session_endpoint")?
        .as_str()?
        .trim()
        .to_string();
    (!endpoint.is_empty()).then_some(endpoint)
}

/// Builds the RP-Initiated Logout URL (OpenID Connect RP-Initiated Logout 1.0).
fn build_end_session_url(
    end_session_endpoint: &str,
    client_id: &str,
    id_token_hint: Option<&str>,
    post_logout_redirect_uri: Option<&str>,
) -> String {
    let mut params: Vec<(&str, &str)> = vec![("client_id", client_id)];
    if let Some(hint) = id_token_hint {
        params.push(("id_token_hint", hint));
    }
    if let Some(redirect) = post_logout_redirect_uri {
        params.push(("post_logout_redirect_uri", redirect));
    }
    let query = serde_urlencoded::to_string(&params).unwrap_or_default();
    if query.is_empty() {
        end_session_endpoint.to_string()
    } else {
        let sep = if end_session_endpoint.contains('?') {
            '&'
        } else {
            '?'
        };
        format!("{end_session_endpoint}{sep}{query}")
    }
}

fn encrypt_bytes(key: &[u8; 32], plaintext: &[u8]) -> anyhow::Result<String> {
    let mut nonce_bytes = [0u8; 12];
    UnwrapErr(SysRng).fill_bytes(&mut nonce_bytes);
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    let ciphertext = cipher
        .encrypt(&Nonce::from(nonce_bytes), plaintext)
        .map_err(|_| anyhow::anyhow!("failed to encrypt"))?;
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(BASE64URL.encode(out))
}

fn decrypt_bytes(key: &[u8; 32], value: &str) -> anyhow::Result<Vec<u8>> {
    let raw = BASE64URL.decode(value)?;
    if raw.len() < 12 {
        anyhow::bail!("ciphertext too short");
    }
    let (nonce_bytes, ciphertext) = raw.split_at(12);
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .decrypt(&Nonce::try_from(nonce_bytes)?, ciphertext)
        .map_err(|_| anyhow::anyhow!("failed to decrypt"))
}

fn encrypt_tx(key: &[u8; 32], tx: &OidcTx) -> anyhow::Result<String> {
    encrypt_bytes(key, &serde_json::to_vec(tx)?)
}

fn decrypt_tx(key: &[u8; 32], value: &str) -> anyhow::Result<OidcTx> {
    Ok(serde_json::from_slice(&decrypt_bytes(key, value)?)?)
}

fn build_tx_cookie(value: &str, max_age: u64, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{TX_COOKIE_NAME}={value}; HttpOnly; SameSite=Lax; Path={TX_COOKIE_PATH}; Max-Age={max_age}{secure_attr}"
    )
}

fn clear_tx_cookie() -> String {
    format!("{TX_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path={TX_COOKIE_PATH}; Max-Age=0")
}

fn build_id_cookie(value: &str, max_age: u64, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{ID_COOKIE_NAME}={value}; HttpOnly; SameSite=Lax; Path={ID_COOKIE_PATH}; Max-Age={max_age}{secure_attr}"
    )
}

fn clear_id_cookie() -> String {
    format!("{ID_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path={ID_COOKIE_PATH}; Max-Age=0")
}

fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookie_header = headers.get(COOKIE)?.to_str().ok()?;
    for pair in cookie_header.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if k.trim() == name {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// Length-aware constant-time byte comparison. The length check can reveal a
/// size mismatch, which is irrelevant for fixed-length CSRF tokens.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn cookie_secure(state: &AuthState, headers: &HeaderMap) -> bool {
    state
        .auth
        .as_ref()
        .is_some_and(|auth| auth.should_secure_cookie(headers))
}

fn error_redirect(code: &str) -> Response {
    Redirect::to(&format!("/?oidc_error={code}")).into_response()
}

/// Error redirect for failures after the transaction was recovered: a
/// token-session client gets the code on its deep link (see
/// [`oidc_error_target`]) instead of a server-origin page it cannot act on.
fn error_redirect_for(challenge: Option<&str>, code: &str) -> Response {
    Redirect::to(&oidc_error_target(challenge, code)).into_response()
}

/// Reads the `WF_OIDC_CA_FILE` PEM bundle. Fails closed: an unreadable file or a
/// file without any certificate is a startup error, not a silent fallback.
fn load_extra_roots(path: &str) -> anyhow::Result<Vec<reqwest::Certificate>> {
    let pem = std::fs::read(path)
        .map_err(|e| anyhow::anyhow!("Cannot read WF_OIDC_CA_FILE {path}: {e}"))?;
    let certs = reqwest::Certificate::from_pem_bundle(&pem).map_err(|e| {
        anyhow::anyhow!("Invalid PEM in WF_OIDC_CA_FILE {path}: {}", error_chain(&e))
    })?;
    if certs.is_empty() {
        anyhow::bail!("WF_OIDC_CA_FILE {path} contains no certificates");
    }
    Ok(certs)
}

/// Renders `err` and its `source()` chain as "outer: inner: …". `{err}` alone
/// drops the cause: discovery says only "Request failed" while the TLS error
/// sits further down. User info in a reqwest error's URL is removed, since that
/// URL comes from `WF_OIDC_ISSUER_URL` or the discovery document.
fn error_chain(err: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = Vec::new();
    let mut next = Some(err);
    while let Some(e) = next {
        let mut message = e.to_string();
        let url = e
            .downcast_ref::<reqwest::Error>()
            .or_else(|| e.downcast_ref::<Box<reqwest::Error>>().map(|b| b.as_ref()))
            .and_then(reqwest::Error::url);
        // A provider's URLs (such as its jwks_uri) can carry a token in the user
        // info or the query, so neither reaches the log.
        if let Some(url) = url
            .filter(|u| !u.username().is_empty() || u.password().is_some() || u.query().is_some())
        {
            let mut redacted = url.clone();
            // Only fails for URLs that cannot carry user info in the first place.
            let _ = redacted.set_username("");
            let _ = redacted.set_password(None);
            redacted.set_query(None);
            message = message.replace(url.as_str(), redacted.as_str());
        }
        parts.push(message);
        next = e.source();
    }
    parts.join(": ")
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn csv_list(key: &str) -> Vec<String> {
    env_nonempty(key)
        .map(|v| {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two throwaway self-signed P-256 CA certificates, used only to exercise
    // `WF_OIDC_CA_FILE` parsing.
    const TEST_CA_A: &str = "-----BEGIN CERTIFICATE-----\nMIIBhDCCASugAwIBAgIUemYmWyF+rKBBcl7hYyL0a6lMEU8wCgYIKoZIzj0EAwIw\nFzEVMBMGA1UEAwwMd2YtdGVzdC1jYS1hMCAXDTI2MTAyMzE1NDg0OVoYDzIxMjYw\nOTI5MTU0ODQ5WjAXMRUwEwYDVQQDDAx3Zi10ZXN0LWNhLWEwWTATBgcqhkjOPQIB\nBggqhkjOPQMBBwNCAATMxeVH0eP+0RGFQnjoMY3lk7u5ChGBloyHYaUoom8lF+T0\n6o7N25kCMDTZ9+3yPFAdfLymfA24huZdxiJAJdRDo1MwUTAdBgNVHQ4EFgQU5ERJ\nDwqnqGutt6uRcrVJcdu6LlowHwYDVR0jBBgwFoAU5ERJDwqnqGutt6uRcrVJcdu6\nLlowDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNHADBEAiAiIWf/Jr/KVnQe\nX6r5eXANdjwI11Q1o0z+6qMZsiyEGQIgGe/nVpJKgtNdN6aZ7neVkAvN5dCTH0sk\nFJPC0Ua/a6c=\n-----END CERTIFICATE-----";
    const TEST_CA_B: &str = "-----BEGIN CERTIFICATE-----\nMIIBhTCCASugAwIBAgIUOZL8Tau5seRhzqm/EjxL1CxkDx8wCgYIKoZIzj0EAwIw\nFzEVMBMGA1UEAwwMd2YtdGVzdC1jYS1iMCAXDTI2MTAyMzE1NDg0OVoYDzIxMjYw\nOTI5MTU0ODQ5WjAXMRUwEwYDVQQDDAx3Zi10ZXN0LWNhLWIwWTATBgcqhkjOPQIB\nBggqhkjOPQMBBwNCAARpruWklxw5+Grx5PajKRYm4Zfyoym1Ev7evb7o2R97N7mE\nXwcmX7q6hXq7tyVORj0YRg+nNqt1k4Bb+q55tXfeo1MwUTAdBgNVHQ4EFgQUjdpr\nVpn/w/geXfH6Vt0RcQr97o0wHwYDVR0jBBgwFoAUjdprVpn/w/geXfH6Vt0RcQr9\n7o0wDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNIADBFAiEAmJKr9xOIGU1P\nGEAkBwhFgQheKByrlTYOCM1YzChnR/oCICojQMFZs8yRA9i5sP4L3+fFBScUlhxB\nyHO5idlqsvOL\n-----END CERTIFICATE-----";

    fn write_temp(name: &str, contents: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("wf-oidc-{}-{name}", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn extra_roots_load_every_cert_in_bundle() {
        let path = write_temp("bundle.pem", &format!("{TEST_CA_A}\n{TEST_CA_B}\n"));
        let certs = load_extra_roots(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(certs.len(), 2);
    }

    #[test]
    fn extra_roots_reject_file_without_certificates() {
        let path = write_temp("empty.pem", "not a certificate\n");
        let err = load_extra_roots(path.to_str().unwrap()).unwrap_err();
        std::fs::remove_file(&path).ok();
        assert!(err.to_string().contains("WF_OIDC_CA_FILE"), "{err}");
    }

    #[test]
    fn extra_roots_reject_missing_file() {
        let err = load_extra_roots("/nonexistent/wf-oidc-ca.pem").unwrap_err();
        assert!(
            err.to_string().contains("Cannot read WF_OIDC_CA_FILE"),
            "{err}"
        );
    }

    // A well-formed PEM block whose body is not a certificate.
    const CORRUPT_CERT: &str = "-----BEGIN CERTIFICATE-----\nZm9vYmFy\n-----END CERTIFICATE-----\n";

    #[tokio::test]
    async fn corrupt_certificate_in_ca_file_names_setting_and_path() {
        let path = write_temp("corrupt.pem", CORRUPT_CERT);
        let path_str = path.to_str().unwrap().to_string();
        let config = OidcConfig {
            // Invalid on purpose: startup must stop before any request is sent.
            issuer_url: "not a url".into(),
            client_id: "wf".into(),
            client_secret: None,
            redirect_url: "http://127.0.0.1/api/v1/auth/oidc/callback".into(),
            scopes: vec!["openid".into()],
            allowed_emails: vec![],
            allowed_subs: vec![],
            post_logout_redirect_url: None,
            rp_logout: false,
            ca_file: Some(path_str.clone()),
        };
        let result = OidcManager::discover(&config, [0u8; 32]).await;
        std::fs::remove_file(&path).ok();
        let Err(err) = result else {
            panic!("a corrupt certificate must stop startup");
        };
        let message = err.to_string();
        assert!(
            message.starts_with(&format!(
                "Invalid certificate in WF_OIDC_CA_FILE {path_str}: "
            )),
            "{message}"
        );
        assert!(message.contains("BadEncoding"), "{message}");
    }

    #[test]
    fn discovery_error_message_includes_cause_without_url_credentials() {
        // A reqwest error whose rustls cause sits in `source()`, wrapped the way
        // `discover_async` returns transport failures.
        let cert = reqwest::Certificate::from_pem(CORRUPT_CERT.as_bytes()).unwrap();
        let transport = wealthfolio_http::client_builder()
            .tls_certs_merge([cert])
            .build()
            .unwrap_err()
            .with_url(
                "https://user:hunter2@idp.example/.well-known/openid-configuration"
                    .parse()
                    .unwrap(),
            );
        let err: openidconnect::DiscoveryError<openidconnect::HttpClientError<reqwest::Error>> =
            openidconnect::DiscoveryError::Request(openidconnect::HttpClientError::Reqwest(
                Box::new(transport),
            ));

        let message = error_chain(&err);
        assert!(message.starts_with("Request failed: "), "{message}");
        assert!(
            message.contains("(https://idp.example/.well-known/openid-configuration)"),
            "{message}"
        );
        assert!(message.ends_with("BadEncoding"), "{message}");
        assert!(!message.contains("hunter2"), "{message}");
        assert!(!message.contains("user"), "{message}");
    }

    #[test]
    fn error_message_drops_a_url_query() {
        let cert = reqwest::Certificate::from_pem(CORRUPT_CERT.as_bytes()).unwrap();
        let transport = wealthfolio_http::client_builder()
            .tls_certs_merge([cert])
            .build()
            .unwrap_err()
            .with_url("https://idp.example/jwks?token=s3cret".parse().unwrap());

        let message = error_chain(&transport);
        assert!(message.contains("(https://idp.example/jwks)"), "{message}");
        assert!(!message.contains("s3cret"), "{message}");
    }

    #[test]
    fn tx_cookie_roundtrips() {
        let key = [7u8; 32];
        let tx = OidcTx {
            pkce_verifier: "verifier-123".into(),
            nonce: "nonce-456".into(),
            csrf: "csrf-789".into(),
            handoff_challenge: None,
        };
        let encrypted = encrypt_tx(&key, &tx).unwrap();
        let decoded = decrypt_tx(&key, &encrypted).unwrap();
        assert_eq!(decoded.pkce_verifier, "verifier-123");
        assert_eq!(decoded.nonce, "nonce-456");
        assert_eq!(decoded.csrf, "csrf-789");
        assert_eq!(decoded.handoff_challenge, None);
    }

    #[test]
    fn tx_cookie_roundtrips_handoff_challenge() {
        let key = [7u8; 32];
        let tx = OidcTx {
            pkce_verifier: "verifier-123".into(),
            nonce: "nonce-456".into(),
            csrf: "csrf-789".into(),
            handoff_challenge: Some("a".repeat(64)),
        };
        let encrypted = encrypt_tx(&key, &tx).unwrap();
        assert_eq!(
            decrypt_tx(&key, &encrypted).unwrap().handoff_challenge,
            tx.handoff_challenge
        );
    }

    #[test]
    fn tx_cookie_rejects_tampering() {
        let key = [7u8; 32];
        let tx = OidcTx {
            pkce_verifier: "v".into(),
            nonce: "n".into(),
            csrf: "c".into(),
            handoff_challenge: None,
        };
        let mut encrypted = encrypt_tx(&key, &tx).unwrap();
        // Flip a character to corrupt the ciphertext/tag.
        encrypted.push('A');
        assert!(decrypt_tx(&key, &encrypted).is_err());
    }

    #[test]
    fn tx_cookie_rejects_wrong_key() {
        let tx = OidcTx {
            pkce_verifier: "v".into(),
            nonce: "n".into(),
            csrf: "c".into(),
            handoff_challenge: None,
        };
        let encrypted = encrypt_tx(&[1u8; 32], &tx).unwrap();
        assert!(decrypt_tx(&[2u8; 32], &encrypted).is_err());
    }

    #[test]
    fn golden_tx_cookie_still_decrypts() {
        // Made today with the key derived from a fixed synthetic WF_SECRET_KEY. Never
        // regenerate this cookie to make a dependency upgrade pass.
        let master =
            crate::auth::decode_secret_key("CzBVep/E6Q4zWH2ix+wRNluApcrvFDleg6jN8hc8YYY=").unwrap();
        let (_, key) = crate::auth::derive_keys(&master);
        let tx = decrypt_tx(
            &key,
            "d_k9lyUm_64lGYmHKIy_kp8hUHQheUQNjTdROutpCJtawx8p-IxgDrLnFmdPeiEswS2KxWrNHKjkpcxjdO50eS2d30RlAMjhZS6InRg9C7FE6NAJqdiBvKPa3cFcsCKVb3tRLYptudRu4dkY-ctczA",
        )
        .unwrap();
        assert_eq!(tx.pkce_verifier, "golden-pkce-verifier");
        assert_eq!(tx.nonce, "golden-nonce");
        assert_eq!(tx.csrf, "golden-csrf");
    }

    #[test]
    fn end_session_url_includes_hint_and_redirect() {
        let url = build_end_session_url(
            "https://idp.example.com/logout",
            "my-client",
            Some("the-id-token"),
            Some("https://app.example.com/"),
        );
        assert!(url.starts_with("https://idp.example.com/logout?"));
        assert!(url.contains("client_id=my-client"));
        assert!(url.contains("id_token_hint=the-id-token"));
        // post_logout_redirect_uri is URL-encoded.
        assert!(url.contains("post_logout_redirect_uri=https%3A%2F%2Fapp.example.com%2F"));
    }

    #[test]
    fn end_session_url_without_optionals_keeps_client_id() {
        let url = build_end_session_url("https://idp.example.com/logout", "my-client", None, None);
        assert_eq!(url, "https://idp.example.com/logout?client_id=my-client");
        assert!(!url.contains("id_token_hint"));
        assert!(!url.contains("post_logout_redirect_uri"));
    }

    #[test]
    fn allowlist_open_when_unconfigured() {
        // No allowlist configured -> any authenticated subject is allowed.
        assert!(check_allowlist(
            &[],
            &[],
            "sub-1",
            Some("a@b.com"),
            Some(true)
        ));
        assert!(check_allowlist(&[], &[], "sub-1", None, None));
    }

    #[test]
    fn allowlist_sub_matching() {
        let subs = vec!["sub-123".to_string()];
        assert!(check_allowlist(&[], &subs, "sub-123", None, None));
        assert!(!check_allowlist(&[], &subs, "sub-999", None, None));
    }

    #[test]
    fn allowlist_email_requires_verified() {
        let emails = vec!["owner@example.com".to_string()];
        // Verified + match -> allowed (case-insensitive).
        assert!(check_allowlist(
            &emails,
            &[],
            "s",
            Some("owner@example.com"),
            Some(true)
        ));
        assert!(check_allowlist(
            &emails,
            &[],
            "s",
            Some("Owner@Example.COM"),
            Some(true)
        ));
        // Unverified email is NOT trusted, even if it matches (the security fix).
        assert!(!check_allowlist(
            &emails,
            &[],
            "s",
            Some("owner@example.com"),
            Some(false)
        ));
        // Missing email_verified claim -> not trusted.
        assert!(!check_allowlist(
            &emails,
            &[],
            "s",
            Some("owner@example.com"),
            None
        ));
        // Verified but a different email -> denied.
        assert!(!check_allowlist(
            &emails,
            &[],
            "s",
            Some("attacker@example.com"),
            Some(true)
        ));
        // No email claim at all -> denied.
        assert!(!check_allowlist(&emails, &[], "s", None, Some(true)));
    }

    #[test]
    fn allowlist_sub_match_bypasses_email_rules() {
        let emails = vec!["owner@example.com".to_string()];
        let subs = vec!["sub-1".to_string()];
        // A sub match is sufficient regardless of email/verification state.
        assert!(check_allowlist(&emails, &subs, "sub-1", None, None));
        assert!(check_allowlist(
            &emails,
            &subs,
            "sub-1",
            Some("x@y.com"),
            Some(false)
        ));
        // Neither sub nor a verified email matches -> denied.
        assert!(!check_allowlist(
            &emails,
            &subs,
            "sub-2",
            Some("x@y.com"),
            Some(true)
        ));
    }

    #[test]
    fn constant_time_eq_matches_only_equal_inputs() {
        assert!(constant_time_eq(b"state-abc", b"state-abc"));
        assert!(!constant_time_eq(b"state-abc", b"state-abd"));
        assert!(!constant_time_eq(b"state-abc", b"state-ab"));
        assert!(!constant_time_eq(b"", b"x"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn end_session_url_appends_to_existing_query() {
        let url = build_end_session_url("https://idp.example.com/logout?foo=bar", "c", None, None);
        assert!(url.starts_with("https://idp.example.com/logout?foo=bar&"));
        assert!(url.contains("client_id=c"));
    }

    #[test]
    fn session_code_roundtrips_once() {
        let store = SessionCodeStore::default();
        let verifier = "a".repeat(64);
        let challenge = handoff_challenge(&verifier);
        let code = store.mint(
            "jwt-1".to_string(),
            challenge.clone(),
            Duration::from_secs(60),
        );
        assert_eq!(store.redeem(&code, &"b".repeat(64)), None);
        assert_eq!(store.redeem(&code, &verifier).as_deref(), Some("jwt-1"));
        // Single-use: a replay yields nothing.
        assert_eq!(store.redeem(&code, &verifier), None);
        // Unknown codes yield nothing and reveal nothing.
        assert_eq!(store.redeem("not-a-code", &verifier), None);
    }

    #[test]
    fn session_code_expires() {
        let store = SessionCodeStore::default();
        let verifier = "a".repeat(64);
        let challenge = handoff_challenge(&verifier);
        let code = store.mint("jwt-1".to_string(), challenge.clone(), Duration::ZERO);
        assert_eq!(store.redeem(&code, &verifier), None);
    }

    #[test]
    fn session_codes_are_unique_per_mint() {
        let store = SessionCodeStore::default();
        let verifier = "a".repeat(64);
        let challenge = handoff_challenge(&verifier);
        let first = store.mint(
            "jwt-1".to_string(),
            challenge.clone(),
            Duration::from_secs(60),
        );
        let second = store.mint(
            "jwt-1".to_string(),
            challenge.clone(),
            Duration::from_secs(60),
        );
        assert_ne!(first, second);
        assert_eq!(store.redeem(&second, &verifier).as_deref(), Some("jwt-1"));
        assert_eq!(store.redeem(&first, &verifier).as_deref(), Some("jwt-1"));
    }

    #[test]
    fn oidc_return_targets() {
        assert_eq!(oidc_success_target(None, None), "/");
        assert_eq!(
            oidc_success_target(Some("challenge"), Some("abc")),
            "wealthfolio://oidc-callback?code=abc&state=challenge"
        );
        // A token client without a code (must not happen) falls back to "/"
        // rather than emitting a deep link with no code.
        assert_eq!(oidc_success_target(Some("challenge"), None), "/");
        assert_eq!(
            oidc_error_target(Some("challenge"), "oidc_forbidden"),
            "wealthfolio://oidc-callback?error=oidc_forbidden&state=challenge"
        );
        assert_eq!(
            oidc_error_target(None, "oidc_forbidden"),
            "/?oidc_error=oidc_forbidden"
        );
    }
}
