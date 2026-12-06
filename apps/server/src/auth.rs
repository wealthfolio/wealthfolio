use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use argon2::{
    password_hash::{phc::PasswordHash, Error as PasswordHashError, PasswordVerifier},
    Argon2,
};
use axum::{
    body::Body,
    extract::State,
    http::{
        header::{AUTHORIZATION, COOKIE, SET_COOKIE},
        HeaderMap, HeaderName, HeaderValue, Request, StatusCode,
    },
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::main_lib::AppState;

/// Authentication survives database service replacement and holds no database handles.
#[derive(Clone)]
pub struct AuthState {
    pub auth: Option<Arc<AuthManager>>,
    pub oidc: Option<Arc<crate::oidc::OidcManager>>,
}

impl AuthState {
    pub(crate) async fn from_config(config: &crate::config::Config) -> anyhow::Result<Self> {
        let auth = config
            .auth
            .as_ref()
            .map(AuthManager::new)
            .transpose()?
            .map(Arc::new);
        let oidc = match config.oidc.as_ref() {
            Some(oidc) => Some(Arc::new(
                crate::oidc::OidcManager::discover(oidc, config.secrets_encryption_key).await?,
            )),
            None => None,
        };
        Ok(Self { auth, oidc })
    }
}

pub(crate) fn router<S: Clone + Send + Sync + 'static>(state: AuthState) -> axum::Router<S> {
    use crate::oidc;
    use axum::routing::get;
    use tower_governor::{governor::GovernorConfigBuilder, GovernorLayer};
    // Rate limit login: 5 requests per 60 seconds per peer IP
    let login_governor = GovernorConfigBuilder::default()
        .per_second(12) // replenish 1 token every 12s → 5 per 60s
        .burst_size(5)
        .finish()
        .expect("valid governor config");

    // Rate limit the OIDC start + callback the same way (per peer IP).
    let oidc_login_governor = GovernorConfigBuilder::default()
        .per_second(12)
        .burst_size(5)
        .finish()
        .expect("valid governor config");
    let oidc_governor = GovernorConfigBuilder::default()
        .per_second(12)
        .burst_size(5)
        .finish()
        .expect("valid governor config");
    // Rate limit the one-time code redemption the same way: codes are
    // 256-bit random, but a guessed-code spray costs nothing to refuse.
    let oidc_code_governor = GovernorConfigBuilder::default()
        .per_second(12)
        .burst_size(5)
        .finish()
        .expect("valid governor config");

    axum::Router::new()
        .route("/auth/status", get(auth_status))
        .route(
            "/auth/login",
            axum::routing::post(login).layer(GovernorLayer::new(login_governor)),
        )
        .route("/auth/logout", axum::routing::post(logout))
        .route("/auth/me", get(auth_me))
        .route(
            "/auth/oidc/login",
            get(oidc::oidc_login).layer(GovernorLayer::new(oidc_login_governor)),
        )
        .route("/auth/oidc/logout", get(oidc::oidc_logout))
        .route(
            "/auth/oidc/callback",
            get(oidc::oidc_callback).layer(GovernorLayer::new(oidc_governor)),
        )
        .route(
            "/auth/oidc/code",
            axum::routing::post(oidc::oidc_redeem_code)
                .layer(GovernorLayer::new(oidc_code_governor)),
        )
        .with_state(state)
}

/// Controls when the `Secure` attribute is set on session cookies.
///
/// - `Auto`: set `Secure` only when `X-Forwarded-Proto: https` is present (default).
/// - `Always`: always set `Secure` (use when TLS is guaranteed but the header is absent).
/// - `Never`: never set `Secure` (plain HTTP without a reverse proxy).
#[derive(Clone, Debug)]
pub enum CookieSecurePolicy {
    Auto,
    Always,
    Never,
}

impl std::fmt::Display for CookieSecurePolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "auto (Secure only when X-Forwarded-Proto: https)"),
            Self::Always => write!(f, "always (Secure flag always set)"),
            Self::Never => write!(f, "never (Secure flag never set)"),
        }
    }
}

#[derive(Clone)]
pub struct AuthConfig {
    /// `None` when only OIDC is configured: the manager still signs sessions
    /// but password login is disabled.
    pub password_hash: Option<String>,
    pub jwt_secret: Vec<u8>,
    pub access_token_ttl: Duration,
    pub cookie_secure: CookieSecurePolicy,
}

pub struct AuthManager {
    password_hash: Option<String>,
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
    validation: Validation,
    token_ttl: Duration,
    cookie_secure: CookieSecurePolicy,
}

#[derive(Debug)]
pub enum AuthError {
    Unauthorized,
    InvalidCredentials,
    NotConfigured,
    Internal(String),
}

#[derive(Serialize)]
struct AuthErrorBody {
    code: u16,
    message: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Claims {
    sub: String,
    exp: usize,
    iat: usize,
    #[serde(default)]
    pub(crate) sid: String,
}

/// Stable across sliding JWT refreshes; scopes transient whole-database jobs.
#[derive(Clone)]
pub(crate) struct BackupSession(pub String);

#[derive(Deserialize)]
pub struct LoginRequest {
    pub password: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResponse {
    pub authenticated: bool,
    pub expires_in: u64,
    /// The session JWT, only when the login asked for a Bearer-token
    /// session (see `TOKEN_SESSION_REQUEST_HEADER`). Plain browsers never
    /// see this key; they authenticate with the `Set-Cookie` session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatusResponse {
    pub requires_password: bool,
    pub oidc_enabled: bool,
}

impl AuthManager {
    pub fn new(config: &AuthConfig) -> anyhow::Result<Self> {
        if let Some(password_hash) = &config.password_hash {
            PasswordHash::new(password_hash).map_err(|e| {
                anyhow::anyhow!(
                    "Failed to parse WF_AUTH_PASSWORD_HASH: {e}. \
                     The hash must be a valid Argon2id PHC string starting with '$argon2id$'. \
                     If using Docker Compose .env/--env-file, single-quote it or double every '$'. \
                     If using Docker Compose YAML, double every '$' (e.g. '$$argon2id$$v=19$$...')."
                )
            })?;
        }
        let encoding_key = EncodingKey::from_secret(&config.jwt_secret);
        let decoding_key = DecodingKey::from_secret(&config.jwt_secret);
        let mut validation = Validation::new(Algorithm::HS256);
        validation.validate_exp = true;
        Ok(Self {
            password_hash: config.password_hash.clone(),
            encoding_key,
            decoding_key,
            validation,
            token_ttl: config.access_token_ttl,
            cookie_secure: config.cookie_secure.clone(),
        })
    }

    /// Whether password login is enabled (a hash is configured).
    pub fn has_password(&self) -> bool {
        self.password_hash.is_some()
    }

    pub fn verify_password(&self, candidate: &str) -> Result<(), AuthError> {
        let password_hash = self
            .password_hash
            .as_ref()
            .ok_or(AuthError::NotConfigured)?;
        let parsed = PasswordHash::new(password_hash).map_err(|e| {
            AuthError::Internal(format!("Invalid password hash configuration: {e}"))
        })?;
        Argon2::default()
            .verify_password(candidate.as_bytes(), &parsed)
            .map_err(|err| match err {
                PasswordHashError::PasswordInvalid => AuthError::InvalidCredentials,
                other => AuthError::Internal(format!("Password verification failed: {other}")),
            })
    }

    pub fn issue_token(&self) -> Result<String, AuthError> {
        self.issue_token_for_session(uuid::Uuid::new_v4().to_string())
    }

    fn issue_token_for_session(&self, sid: String) -> Result<String, AuthError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AuthError::Internal("System clock is before UNIX_EPOCH".into()))?;
        let exp = now + self.token_ttl;
        let claims = Claims {
            sub: "wealthfolio-web".to_string(),
            iat: now.as_secs() as usize,
            exp: exp.as_secs() as usize,
            sid,
        };
        encode(&Header::default(), &claims, &self.encoding_key)
            .map_err(|e| AuthError::Internal(format!("Failed to sign token: {e}")))
    }

    pub(crate) fn validate_token(&self, token: &str) -> Result<Claims, AuthError> {
        decode::<Claims>(token, &self.decoding_key, &self.validation)
            .map(|data| data.claims)
            .map_err(|err| match err.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature
                | jsonwebtoken::errors::ErrorKind::InvalidToken
                | jsonwebtoken::errors::ErrorKind::InvalidSignature
                | jsonwebtoken::errors::ErrorKind::MissingRequiredClaim(_) => {
                    AuthError::Unauthorized
                }
                other => AuthError::Internal(format!("Failed to validate token: {other:?}")),
            })
    }

    /// Returns `true` if the token is past 50% of its TTL and should be refreshed.
    pub(crate) fn should_refresh(&self, claims: &Claims) -> bool {
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return false;
        };
        let elapsed = now.as_secs().saturating_sub(claims.iat as u64);
        elapsed > self.token_ttl.as_secs() / 2
    }

    pub fn expires_in(&self) -> Duration {
        self.token_ttl
    }

    /// Mints a fresh session JWT and builds the `Set-Cookie` value for it.
    /// Shared by password login and OIDC callback so both yield the same session.
    /// Returns `(token, set_cookie_value, ttl_secs)`. The token is returned
    /// alongside the cookie so login can hand the SAME token to a Bearer
    /// client: the profile scope is bound to the token's session id, so a
    /// second mint would make cookie calls and Bearer calls belong to two
    /// different owners and every Bearer call would 423.
    pub fn issue_session_cookie(
        &self,
        headers: &HeaderMap,
    ) -> Result<(String, String, u64), AuthError> {
        let token = self.issue_token()?;
        let ttl_secs = self.expires_in().as_secs();
        let cookie = build_session_cookie(&token, ttl_secs, self.should_secure_cookie(headers));
        Ok((token, cookie, ttl_secs))
    }

    /// Resolve whether the `Secure` cookie attribute should be set for this request.
    pub fn should_secure_cookie(&self, headers: &HeaderMap) -> bool {
        match &self.cookie_secure {
            CookieSecurePolicy::Always => true,
            CookieSecurePolicy::Never => false,
            CookieSecurePolicy::Auto => headers
                .get("x-forwarded-proto")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(',')
                        .next()
                        .is_some_and(|p| p.trim().eq_ignore_ascii_case("https"))
                }),
        }
    }
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AuthError::Unauthorized => (StatusCode::UNAUTHORIZED, "Unauthorized".to_string()),
            AuthError::InvalidCredentials => {
                (StatusCode::UNAUTHORIZED, "Invalid password".to_string())
            }
            AuthError::NotConfigured => (
                StatusCode::NOT_FOUND,
                "Authentication is not configured for this server".to_string(),
            ),
            AuthError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg),
        };
        let body = Json(AuthErrorBody {
            code: status.as_u16(),
            message,
        });
        (status, body).into_response()
    }
}

/// Derives separate JWT signing and secrets-encryption keys from a master key using HKDF-SHA256.
pub fn derive_keys(master: &[u8]) -> ([u8; 32], [u8; 32]) {
    use hkdf::Hkdf;
    use sha2::Sha256;

    let hk = Hkdf::<Sha256>::new(None, master);
    let mut jwt_key = [0u8; 32];
    hk.expand(b"wealthfolio-jwt", &mut jwt_key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    let mut secrets_key = [0u8; 32];
    hk.expand(b"wealthfolio-secrets", &mut secrets_key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    (jwt_key, secrets_key)
}

/// Derives the database encryption key from the master secret.
///
/// Stateless by design: nothing is stored, so a `.db` copied to any instance
/// sharing `WF_SECRET_KEY` simply opens. Rotating this key means rotating the
/// database, the JWT key and `secrets.json` coherently.
pub fn derive_database_key(master: &[u8]) -> [u8; 32] {
    use hkdf::Hkdf;
    use sha2::Sha256;

    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(None, master)
        .expand(b"wealthfolio-db", &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

/// New profiles have independent database keys; the migrated default keeps
/// `derive_database_key` unchanged for existing encrypted files and backups.
pub(crate) fn derive_profile_database_key(master: &[u8], profile_id: uuid::Uuid) -> [u8; 32] {
    let mut key = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(None, master)
        .expand(
            format!("wealthfolio-db-profile-v1:{profile_id}").as_bytes(),
            &mut key,
        )
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

pub fn decode_secret_key(raw: &str) -> anyhow::Result<Vec<u8>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("JWT secret cannot be empty");
    }
    let decoded = match BASE64.decode(trimmed) {
        Ok(bytes) => bytes,
        Err(_) if trimmed.len() == 32 => trimmed.as_bytes().to_vec(),
        Err(_) => {
            anyhow::bail!("JWT secret must be base64 encoded or a 32-byte ASCII string")
        }
    };

    if decoded.len() != 32 {
        anyhow::bail!("JWT secret must decode to exactly 32 bytes");
    }

    Ok(decoded)
}

const SESSION_COOKIE_NAME: &str = "wf_session";

/// Login request header a Remote Mode client sends (`x-wf-token-session: 1`)
/// to ask for the session JWT in the JSON body as well as the cookie.
/// WebKit (Tauri WKWebView) drops cross-site cookies even with
/// `SameSite=None; Secure`, so the Tauri shell authenticates with the Bearer
/// token instead; plain browsers keep the cookie and never send this.
pub(crate) const TOKEN_SESSION_REQUEST_HEADER: &str = "x-wf-token-session";
/// Response header carrying a refreshed session JWT when the request
/// authenticated with `Authorization: Bearer`. Cookie clients keep the
/// `Set-Cookie` refresh only. The frontend reads this cross-origin, so CORS
/// must expose it (see `api::cors_layer`).
pub(crate) const SESSION_TOKEN_RESPONSE_HEADER: &str = "x-wf-session-token";

/// True when the login request asks for the session token in the response
/// body (see `TOKEN_SESSION_REQUEST_HEADER`).
pub(crate) fn wants_token_session(headers: &HeaderMap) -> bool {
    headers
        .get(TOKEN_SESSION_REQUEST_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "1")
}

fn build_session_cookie(token: &str, max_age_secs: u64, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/api; Max-Age={max_age_secs}{secure_attr}"
    )
}

/// Builds a `Set-Cookie` value that immediately clears the session cookie.
/// Shared by password logout and OIDC logout so both expire the same cookie.
pub fn clear_session_cookie(secure: bool) -> String {
    build_session_cookie("", 0, secure)
}

pub async fn login(
    axum::extract::State(state): axum::extract::State<AuthState>,
    headers: HeaderMap,
    Json(payload): Json<LoginRequest>,
) -> Result<Response, AuthError> {
    let auth = state.auth.as_ref().ok_or(AuthError::NotConfigured)?.clone();
    auth.verify_password(&payload.password)?;
    let (session_token, cookie_value, ttl_secs) = auth.issue_session_cookie(&headers)?;
    // Bearer-token clients (Tauri shell) get the SAME token in the body
    // that the cookie carries (see `issue_session_cookie`): the profile
    // scope is bound to the token's session id. Browsers keep the
    // cookie-only shape (no `token` key).
    let token = if wants_token_session(&headers) {
        Some(session_token)
    } else {
        None
    };

    let body = LoginResponse {
        authenticated: true,
        expires_in: ttl_secs,
        token,
    };

    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie_value)
            .map_err(|e| AuthError::Internal(format!("Failed to set cookie: {e}")))?,
    );
    Ok(response)
}

pub async fn logout(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let secure = state
        .auth
        .as_ref()
        .is_some_and(|a| a.should_secure_cookie(&headers));
    let cookie_value = clear_session_cookie(secure);
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Ok(val) = HeaderValue::from_str(&cookie_value) {
        response.headers_mut().insert(SET_COOKIE, val);
    }
    response
}

pub async fn auth_me(
    State(state): State<AuthState>,
    request: Request<Body>,
) -> Result<Json<serde_json::Value>, AuthError> {
    let Some(auth) = state.auth.clone() else {
        return Ok(Json(serde_json::json!({"authenticated": true})));
    };
    let token = extract_token(&request)?;
    auth.validate_token(&token).map(|_| ())?;
    Ok(Json(serde_json::json!({"authenticated": true})))
}

pub async fn auth_status(
    axum::extract::State(state): axum::extract::State<AuthState>,
) -> Json<AuthStatusResponse> {
    Json(AuthStatusResponse {
        requires_password: state.auth.as_ref().is_some_and(|auth| auth.has_password()),
        oidc_enabled: state.oidc.is_some(),
    })
}

pub async fn require_jwt(
    State(state): State<Arc<AppState>>,
    mut request: Request<Body>,
    next: Next,
) -> Result<Response, AuthError> {
    request.extensions_mut().insert(state.clone());
    require_backup_session(State(state.auth.clone()), request, next).await
}

/// Session authentication without retaining database services during maintenance.
pub(crate) async fn require_backup_session(
    State(auth): State<Option<Arc<AuthManager>>>,
    mut request: Request<Body>,
    next: Next,
) -> Result<Response, AuthError> {
    let Some(auth) = auth else {
        let existing = request
            .headers()
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(';').find_map(|c| {
                    c.trim()
                        .strip_prefix("wf_browser=")
                        .and_then(|id| uuid::Uuid::parse_str(id).ok())
                })
            });
        let id = existing.unwrap_or_else(uuid::Uuid::new_v4);
        request
            .extensions_mut()
            .insert(BackupSession(id.to_string()));
        let mut response = next.run(request).await;
        if existing.is_none() {
            response.headers_mut().append(
                SET_COOKIE,
                HeaderValue::from_str(&format!(
                    "wf_browser={id}; Path=/; HttpOnly; SameSite=Strict"
                ))
                .expect("UUID cookie"),
            );
        }
        return Ok(response);
    };

    let token = extract_token(&request)?;
    let claims = auth.validate_token(&token)?;
    // Bearer clients (Tauri shell) cannot read the refreshed cookie, so a
    // sliding refresh must also return the new token in a response header.
    // Cookie clients ignore that header. `extract_token` above already
    // proved a present `Authorization` header is a valid Bearer token.
    let used_bearer = request.headers().contains_key(AUTHORIZATION);

    // Sliding session: refresh the cookie when past 50% of TTL
    let needs_refresh = claims.sid.is_empty() || auth.should_refresh(&claims);
    let session = if claims.sid.is_empty() {
        // Concurrent refreshes of one legacy cookie must retain one identity.
        hex::encode(sha2::Sha256::digest(token.as_bytes()))
    } else {
        claims.sid.clone()
    };
    request
        .extensions_mut()
        .insert(BackupSession(session.clone()));
    let secure = needs_refresh.then(|| auth.should_secure_cookie(request.headers()));

    let mut response = next.run(request).await;

    if needs_refresh {
        if let Ok(new_token) = auth.issue_token_for_session(session) {
            let ttl_secs = auth.expires_in().as_secs();
            let cookie = build_session_cookie(&new_token, ttl_secs, secure.unwrap_or(false));
            if let Ok(val) = HeaderValue::from_str(&cookie) {
                response.headers_mut().insert(SET_COOKIE, val);
            }
            if used_bearer {
                if let Ok(val) = HeaderValue::from_str(&new_token) {
                    response
                        .headers_mut()
                        .insert(HeaderName::from_static(SESSION_TOKEN_RESPONSE_HEADER), val);
                }
            }
        }
    }

    Ok(response)
}

pub(crate) fn extract_token(request: &Request<Body>) -> Result<String, AuthError> {
    // 1. Authorization header (Bearer token)
    if let Some(header_value) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    {
        let mut parts = header_value.splitn(2, ' ');
        let (Some(scheme), Some(token)) = (parts.next(), parts.next()) else {
            return Err(AuthError::Unauthorized);
        };

        if !scheme.eq_ignore_ascii_case("Bearer") {
            return Err(AuthError::Unauthorized);
        }

        let token = token.trim();
        if token.is_empty() {
            return Err(AuthError::Unauthorized);
        }

        return Ok(token.to_string());
    }

    // 2. HttpOnly cookie (for SSE and page-refresh scenarios)
    if let Some(cookie_header) = request.headers().get(COOKIE).and_then(|v| v.to_str().ok()) {
        for pair in cookie_header.split(';') {
            if let Some((name, value)) = pair.trim().split_once('=') {
                if name.trim() == SESSION_COOKIE_NAME {
                    let value = value.trim();
                    if !value.is_empty() {
                        return Ok(value.to_string());
                    }
                }
            }
        }
    }

    Err(AuthError::Unauthorized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_identity_survives_refresh_but_not_a_new_login() {
        let manager = make_manager(CookieSecurePolicy::Auto);
        let first = manager
            .validate_token(&manager.issue_token().unwrap())
            .unwrap();
        let refreshed = manager
            .validate_token(&manager.issue_token_for_session(first.sid.clone()).unwrap())
            .unwrap();
        let second = manager
            .validate_token(&manager.issue_token().unwrap())
            .unwrap();
        assert_eq!(first.sid, refreshed.sid);
        assert_ne!(first.sid, second.sid);
    }

    fn make_manager(policy: CookieSecurePolicy) -> AuthManager {
        let config = AuthConfig {
            password_hash: Some(
                "$argon2i$v=19$m=16,t=2,p=1$MTIzMjMyMzIz$/5nvsvwbwLNOxDtDae5XMQ".into(),
            ),
            jwt_secret: vec![0u8; 32],
            access_token_ttl: Duration::from_secs(3600),
            cookie_secure: policy,
        };
        AuthManager::new(&config).unwrap()
    }

    fn headers_with_proto(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-proto", HeaderValue::from_str(value).unwrap());
        h
    }

    #[test]
    fn auto_no_header_is_not_secure() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(!mgr.should_secure_cookie(&HeaderMap::new()));
    }

    #[test]
    fn auto_http_is_not_secure() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(!mgr.should_secure_cookie(&headers_with_proto("http")));
    }

    #[test]
    fn auto_https_is_secure() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(mgr.should_secure_cookie(&headers_with_proto("https")));
    }

    #[test]
    fn auto_https_case_insensitive() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(mgr.should_secure_cookie(&headers_with_proto("HTTPS")));
    }

    #[test]
    fn auto_multi_value_https_first() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(mgr.should_secure_cookie(&headers_with_proto("https, http")));
    }

    #[test]
    fn auto_multi_value_http_first() {
        let mgr = make_manager(CookieSecurePolicy::Auto);
        assert!(!mgr.should_secure_cookie(&headers_with_proto("http, https")));
    }

    #[test]
    fn always_without_header() {
        let mgr = make_manager(CookieSecurePolicy::Always);
        assert!(mgr.should_secure_cookie(&HeaderMap::new()));
    }

    #[test]
    fn always_with_http_header() {
        let mgr = make_manager(CookieSecurePolicy::Always);
        assert!(mgr.should_secure_cookie(&headers_with_proto("http")));
    }

    #[test]
    fn never_without_header() {
        let mgr = make_manager(CookieSecurePolicy::Never);
        assert!(!mgr.should_secure_cookie(&HeaderMap::new()));
    }

    #[test]
    fn never_with_https_header() {
        let mgr = make_manager(CookieSecurePolicy::Never);
        assert!(!mgr.should_secure_cookie(&headers_with_proto("https")));
    }

    // Golden vectors: produced today from a fixed synthetic WF_SECRET_KEY. Existing databases,
    // secrets.json files and password hashes depend on them, so a dependency upgrade must
    // reproduce them exactly. Never regenerate these values to make an upgrade pass.
    const GOLDEN_SECRET_KEY: &str = "CzBVep/E6Q4zWH2ix+wRNluApcrvFDleg6jN8hc8YYY=";

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn golden_keys_derived_from_secret_key() {
        let master = decode_secret_key(GOLDEN_SECRET_KEY).unwrap();
        let (jwt_key, secrets_key) = derive_keys(&master);
        assert_eq!(
            hex(&jwt_key),
            "0825b47988ad0e531ade9f71d7137a785d65ad0a80a4c2c2d0eeed3d87134b4d"
        );
        assert_eq!(
            hex(&secrets_key),
            "ddb041db149be5cc0fca55ee729fe8a7d6b0ae42ea6c407faa8b6e8fe51e2f29"
        );
        assert_eq!(
            hex(&derive_database_key(&master)),
            "372d954aff0b15ec76c3c0f8265e024a1a5004a7c938fc91ad44a62644a5d8a6"
        );
        let profile = uuid::Uuid::parse_str("3f2b8c1e-5d4a-4b6c-9e7f-1a2b3c4d5e6f").unwrap();
        assert_eq!(
            hex(&derive_profile_database_key(&master, profile)),
            "012e39074d51d515327044fa7ad93cbe125c8bbc3e61a22e3b476a0a0417734b"
        );
    }

    #[test]
    fn golden_password_hash_verifies_and_wrong_password_is_unauthorized() {
        // The default parameters of the argon2 CLI the README documents (m=4096, t=3, p=1).
        let manager = AuthManager::new(&AuthConfig {
            password_hash: Some(
                "$argon2id$v=19$m=4096,t=3,p=1$d2VhbHRoZm9saW8tc2FsdA$H+IzgsqdErEeLxJGkDfCqgOLLhq9LURZCFy+YZAygFg"
                    .into(),
            ),
            jwt_secret: vec![0u8; 32],
            access_token_ttl: Duration::from_secs(3600),
            cookie_secure: CookieSecurePolicy::Auto,
        })
        .unwrap();
        manager
            .verify_password("correct horse battery staple")
            .unwrap();
        let error = manager
            .verify_password("correct horse battery stapler")
            .unwrap_err();
        assert!(matches!(error, AuthError::InvalidCredentials), "{error:?}");
        assert_eq!(error.into_response().status(), StatusCode::UNAUTHORIZED);
    }

    fn login_manager() -> Arc<AuthManager> {
        Arc::new(
            AuthManager::new(&AuthConfig {
                password_hash: Some(
                    "$argon2id$v=19$m=4096,t=3,p=1$d2VhbHRoZm9saW8tc2FsdA$H+IzgsqdErEeLxJGkDfCqgOLLhq9LURZCFy+YZAygFg"
                        .into(),
                ),
                jwt_secret: vec![0u8; 32],
                access_token_ttl: Duration::from_secs(3600),
                cookie_secure: CookieSecurePolicy::Auto,
            })
            .unwrap(),
        )
    }

    async fn login_body(
        manager: Arc<AuthManager>,
        token_header: bool,
    ) -> (serde_json::Value, Option<String>) {
        let mut headers = HeaderMap::new();
        if token_header {
            headers.insert(TOKEN_SESSION_REQUEST_HEADER, HeaderValue::from_static("1"));
        }
        let state = AuthState {
            auth: Some(manager),
            oidc: None,
        };
        let response = login(
            State(state),
            headers,
            Json(LoginRequest {
                password: "correct horse battery staple".to_string(),
            }),
        )
        .await
        .unwrap();
        let cookie_token = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(';')
                    .next()
                    .and_then(|pair| pair.trim().strip_prefix("wf_session="))
                    .map(str::to_string)
            });
        assert!(
            cookie_token.is_some(),
            "login still sets the cookie session"
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (serde_json::from_slice(&body).unwrap(), cookie_token)
    }

    #[test]
    fn wants_token_session_only_for_header_value_1() {
        let mut headers = HeaderMap::new();
        assert!(!wants_token_session(&headers));
        headers.insert(TOKEN_SESSION_REQUEST_HEADER, HeaderValue::from_static("0"));
        assert!(!wants_token_session(&headers));
        headers.insert(TOKEN_SESSION_REQUEST_HEADER, HeaderValue::from_static("1"));
        assert!(wants_token_session(&headers));
    }

    #[tokio::test]
    async fn login_with_token_header_returns_valid_token() {
        let manager = login_manager();
        let (value, cookie_token) = login_body(manager.clone(), true).await;
        assert_eq!(value["authenticated"], true);
        let token = value["token"]
            .as_str()
            .expect("token field present with the request header");
        manager.validate_token(token).unwrap();
        // The body token MUST be the same token the cookie carries: the
        // profile scope is bound to the token's session id, so a second
        // mint would make cookie calls and Bearer calls belong to two
        // different owners (every Bearer call would 423).
        assert_eq!(Some(token), cookie_token.as_deref());
    }

    #[tokio::test]
    async fn login_without_token_header_returns_no_token() {
        let manager = login_manager();
        let (value, _cookie_token) = login_body(manager, false).await;
        assert_eq!(value["authenticated"], true);
        assert!(
            value.get("token").is_none(),
            "plain browsers keep the cookie-only shape"
        );
    }

    /// A token minted 2000s ago against a 3600s TTL: past the 50% sliding
    /// refresh threshold but still valid.
    fn aged_token() -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as usize;
        let claims = Claims {
            sub: "wealthfolio-web".to_string(),
            iat: now - 2000,
            exp: now + 1600,
            sid: uuid::Uuid::new_v4().to_string(),
        };
        encode(
            &Header::default(),
            &claims,
            &EncodingKey::from_secret(&[0u8; 32]),
        )
        .unwrap()
    }

    async fn refresh_response_headers(token: &str, use_bearer: bool) -> HeaderMap {
        let manager = Arc::new(make_manager(CookieSecurePolicy::Auto));
        let app = axum::Router::new()
            .route("/", axum::routing::get(|| async { "ok" }))
            .layer(axum::middleware::from_fn_with_state(
                Some(manager),
                require_backup_session,
            ));
        let request = if use_bearer {
            Request::builder()
                .uri("/")
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap()
        } else {
            Request::builder()
                .uri("/")
                .header(COOKIE, format!("{SESSION_COOKIE_NAME}={token}"))
                .body(Body::empty())
                .unwrap()
        };
        use tower::ServiceExt;
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response.headers().clone()
    }

    #[tokio::test]
    async fn refresh_emits_token_header_for_bearer_only() {
        let manager = Arc::new(make_manager(CookieSecurePolicy::Auto));
        let aged = aged_token();
        let bearer_headers = refresh_response_headers(&aged, true).await;
        assert!(
            bearer_headers.contains_key(SET_COOKIE),
            "refresh still sets the cookie"
        );
        let refreshed = bearer_headers
            .get(SESSION_TOKEN_RESPONSE_HEADER)
            .expect("Bearer refresh carries the new token in a header")
            .to_str()
            .unwrap()
            .to_string();
        manager.validate_token(&refreshed).unwrap();

        let cookie_headers = refresh_response_headers(&aged, false).await;
        assert!(cookie_headers.contains_key(SET_COOKIE));
        assert!(
            !cookie_headers.contains_key(SESSION_TOKEN_RESPONSE_HEADER),
            "cookie clients get the refresh in the cookie only"
        );

        let fresh = manager.issue_token().unwrap();
        let fresh_headers = refresh_response_headers(&fresh, true).await;
        assert!(
            !fresh_headers.contains_key(SESSION_TOKEN_RESPONSE_HEADER),
            "no refresh, no token header"
        );
        assert!(!fresh_headers.contains_key(SET_COOKIE));
    }
}
