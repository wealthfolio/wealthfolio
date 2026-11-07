use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose, Engine as _};
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};
use wealthfolio_core::secrets::{SecretStore, LEGACY_SYNC_DEVICE_ID_KEY, SYNC_IDENTITY_KEY};

use crate::request_metadata::{
    log_failed_cloud_request, request_metadata_suffix, server_request_id, CloudRequestContext,
    CLIENT_REQUEST_ID_HEADER,
};

pub use wealthfolio_core::secrets::{CLOUD_ACCESS_TOKEN_KEY, CLOUD_REFRESH_TOKEN_KEY};

/// The auth server rejected the saved login (signed out elsewhere, revoked, or
/// removed when two-factor authentication was turned on). Only the tokens are
/// gone: the device's sync identity and the profile's account binding stay, so
/// signing in again with the same account resumes sync without re-pairing.
pub const SESSION_EXPIRED_CODE: &str = "CONNECT_SESSION_EXPIRED";

/// Refresh this long before expiry. The app's Supabase client refreshes a
/// session on its own within 90 s of expiry (auth-js `EXPIRY_MARGIN_MS`), which
/// would rotate the refresh token this backend owns. Tokens handed out with more
/// time left than that keep it from doing so.
const DEFAULT_EXPIRY_BUFFER_SECS: u64 = 120;

/// Supabase rejected the authenticator code (wrong or out of date). The saved
/// login is unchanged; the user enters another code.
pub const MFA_CODE_REJECTED_CODE: &str = "CONNECT_MFA_CODE_REJECTED";
const DEFAULT_REFRESH_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Clone)]
pub struct TokenLifecycleConfig {
    pub auth_url: String,
    pub publishable_key: String,
    pub expiry_buffer_secs: u64,
    pub refresh_timeout_secs: u64,
}

impl TokenLifecycleConfig {
    pub fn new(auth_url: String, publishable_key: String) -> Self {
        Self {
            auth_url: auth_url.trim().trim_end_matches('/').to_string(),
            publishable_key: publishable_key.trim().to_string(),
            expiry_buffer_secs: DEFAULT_EXPIRY_BUFFER_SECS,
            refresh_timeout_secs: DEFAULT_REFRESH_TIMEOUT_SECS,
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.auth_url.is_empty() && !self.publishable_key.is_empty()
    }
}

/// A restored database must enroll against a new sync baseline. Keep saved
/// Connect and provider credentials; the database reconnect gate blocks cloud
/// access until explicit login. Verify deletion before reopening that gate.
pub fn clear_restored_sync_identity(store: &dyn SecretStore) -> Result<(), String> {
    // Keep installation identifiers, never key material from the old baseline.
    // Account rebind uses clear_connect_binding_credentials and retains nothing.
    let retained = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(|e| e.to_string())?
        .and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
        .and_then(|identity| {
            let nonce = identity.get("deviceNonce")?.as_str()?;
            let device = identity.get("deviceId")?.as_str()?;
            uuid::Uuid::parse_str(nonce).ok()?;
            uuid::Uuid::parse_str(device).ok()?;
            Some(serde_json::json!({"version": 2, "deviceNonce": nonce, "deviceId": device}))
        });
    clear_credentials(
        store,
        &[
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ],
    )?;
    if let Some(identity) = retained {
        let value = identity.to_string();
        store
            .set_secret(SYNC_IDENTITY_KEY, &value)
            .map_err(|e| e.to_string())?;
        if store
            .get_secret(SYNC_IDENTITY_KEY)
            .map_err(|e| e.to_string())?
            .as_deref()
            != Some(&value)
        {
            return Err("Restored installation identity could not be saved".into());
        }
    }
    Ok(())
}

/// An explicitly confirmed account change also removes the old login.
fn clear_connect_binding_credentials(store: &dyn SecretStore) -> Result<(), String> {
    clear_credentials(
        store,
        &[
            CLOUD_ACCESS_TOKEN_KEY,
            CLOUD_REFRESH_TOKEN_KEY,
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ],
    )
}

fn clear_credentials(store: &dyn SecretStore, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        if store.get_secret(key).map_err(|e| e.to_string())?.is_some() {
            store.delete_secret(key).map_err(|e| e.to_string())?;
        }
        if store.get_secret(key).map_err(|e| e.to_string())?.is_some() {
            return Err(
                "Previous cloud credentials could not be cleared. Reconnect remains required."
                    .into(),
            );
        }
    }
    Ok(())
}

struct PendingProfileLogin {
    supplied_token: String,
    refreshed_token: String,
    created: Instant,
}

impl std::fmt::Debug for PendingProfileLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PendingProfileLogin([redacted])")
    }
}

/// Profile-owned services used to validate and commit a Connect login.
#[derive(Clone, Copy)]
pub struct ProfileLoginContext<'a> {
    pub store: &'a dyn SecretStore,
    pub settings: &'a dyn wealthfolio_core::settings::SettingsServiceTrait,
    pub registry: &'a wealthfolio_core::profiles::ProfileRegistry,
    pub profile_id: uuid::Uuid,
}

#[derive(Debug)]
pub struct TokenLifecycleState {
    cache: RwLock<Option<CachedAccessToken>>,
    refresh_lock: Mutex<()>,
    terminated: AtomicBool,
    // Why the session ended, so later calls keep reporting an expiry rather
    // than a sign-out the user chose.
    expired: AtomicBool,
    pending_login: std::sync::Mutex<Option<PendingProfileLogin>>,
}

impl TokenLifecycleState {
    pub fn new() -> Self {
        Self {
            cache: RwLock::new(None),
            refresh_lock: Mutex::new(()),
            terminated: AtomicBool::new(false),
            expired: AtomicBool::new(false),
            pending_login: std::sync::Mutex::new(None),
        }
    }

    pub fn is_session_configured(
        &self,
        store: &dyn SecretStore,
    ) -> Result<bool, TokenLifecycleError> {
        if self.terminated.load(Ordering::SeqCst) {
            return Ok(false);
        }
        store
            .get_secret(CLOUD_REFRESH_TOKEN_KEY)
            .map(|token| token.is_some_and(|token| !token.trim().is_empty()))
            .map_err(|err| TokenLifecycleError::Internal(err.to_string()))
    }

    /// Explicit login and logout share the refresh lock, preventing token resurrection.
    pub async fn store_session(
        &self,
        store: &dyn SecretStore,
        token: &str,
    ) -> Result<(), TokenLifecycleError> {
        let _guard = self.refresh_lock.lock().await;
        self.store_session_locked(store, token).await
    }

    /// Reconnect is one transition with login/logout/refresh, including clearing
    /// the database gate. A competing login cannot delete the new identity.
    pub async fn store_session_after_restore(
        &self,
        store: &dyn SecretStore,
        settings: &dyn wealthfolio_core::settings::SettingsServiceTrait,
        token: &str,
    ) -> Result<(), TokenLifecycleError> {
        let _guard = self.refresh_lock.lock().await;
        let reconnect = settings
            .requires_cloud_reconnect()
            .map_err(|e| TokenLifecycleError::Internal(e.to_string()))?;
        if reconnect {
            clear_restored_sync_identity(store).map_err(TokenLifecycleError::Internal)?;
        }
        self.store_session_locked(store, token).await?;
        if reconnect {
            settings
                .set_setting_value("restore_reconnect_required", "false")
                .await
                .map_err(|e| TokenLifecycleError::Internal(e.to_string()))?;
        }
        Ok(())
    }

    /// Validate and commit an explicit login under the same lock as logout and
    /// refresh. A confirmation challenge changes only short-lived process memory.
    pub async fn store_profile_session<F, Fut>(
        &self,
        context: ProfileLoginContext<'_>,
        supplied_token: &str,
        confirm_rebind: bool,
        config: &TokenLifecycleConfig,
        api_url: &str,
        cleanup: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let _guard = self.refresh_lock.lock().await;
        let candidate_token = self
            .pending_login
            .lock()
            .map_err(|_| "Connect login unavailable")?
            .as_ref()
            .filter(|pending| {
                pending.supplied_token == supplied_token
                    && pending.created.elapsed() < Duration::from_secs(600)
            })
            .map(|pending| pending.refreshed_token.clone())
            .unwrap_or_else(|| supplied_token.to_owned());
        let candidate = refresh_access_token(&candidate_token, config)
            .await
            .map_err(|e| e.message)?;
        let token = candidate.refresh_token.unwrap_or(candidate_token);
        // Rotation has already happened remotely. Retain the candidate before
        // identity lookup or registry checks can fail, without admitting it.
        *self
            .pending_login
            .lock()
            .map_err(|_| "Connect login unavailable")? = Some(PendingProfileLogin {
            supplied_token: supplied_token.into(),
            refreshed_token: token.clone(),
            created: Instant::now(),
        });
        let binding = verified_profile_binding(&candidate.access_token, config, api_url).await?;
        self.commit_profile_login(
            context,
            supplied_token,
            token,
            binding,
            confirm_rebind,
            cleanup,
        )
        .await
    }

    // Caller holds refresh_lock; identity must have been verified by the cloud API.
    async fn commit_profile_login<F, Fut>(
        &self,
        context: ProfileLoginContext<'_>,
        supplied_token: &str,
        token: String,
        binding: wealthfolio_core::profiles::ConnectBinding,
        confirm_rebind: bool,
        cleanup: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let ProfileLoginContext {
            store,
            settings,
            registry,
            profile_id,
        } = context;
        let changed = registry
            .connect_rebind_required(profile_id, &binding)
            .map_err(|e| e.to_string())?;
        let profile = registry.profile(profile_id).map_err(|e| e.to_string())?;
        // The adopted legacy database predates account bindings. Its first
        // verified login establishes ownership without resetting existing links
        // or enrollment. Restored databases still require the reconnect cleanup.
        let unverified_existing_state = profile.connect.is_none()
            && (profile.legacy_database.is_none()
                || settings
                    .requires_cloud_reconnect()
                    .map_err(|e| e.to_string())?)
            && [
                SYNC_IDENTITY_KEY,
                CLOUD_REFRESH_TOKEN_KEY,
                CLOUD_ACCESS_TOKEN_KEY,
                LEGACY_SYNC_DEVICE_ID_KEY,
                wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
            ]
            .iter()
            .try_fold(false, |found, key| {
                store
                    .get_secret(key)
                    .map(|value| found || value.is_some())
                    .map_err(|e| e.to_string())
            })?;
        let changed = changed || unverified_existing_state;
        // Preserve refresh rotation across a human confirmation delay or a failed cleanup.
        *self
            .pending_login
            .lock()
            .map_err(|_| "Connect login unavailable")? = Some(PendingProfileLogin {
            supplied_token: supplied_token.into(),
            refreshed_token: token.clone(),
            created: Instant::now(),
        });
        if changed && !confirm_rebind {
            return Err(
                "CONNECT_REBIND_REQUIRED: Confirm changing this profile's Connect account or team."
                    .into(),
            );
        }
        if changed {
            // Fail closed if cleanup is interrupted. Portfolio and encryption data
            // are retained; no old session may resume over partially reset state.
            settings
                .set_setting_value("restore_reconnect_required", "true")
                .await
                .map_err(|e| e.to_string())?;
            self.clear_session_locked(store)
                .await
                .map_err(|e| e.to_string())?;
            cleanup().await?;
            clear_connect_binding_credentials(store)?;
            registry
                .replace_connect(profile_id, binding)
                .map_err(|e| e.to_string())?;
        } else {
            registry
                .bind_connect(profile_id, binding)
                .map_err(|e| e.to_string())?;
            if settings
                .requires_cloud_reconnect()
                .map_err(|e| e.to_string())?
            {
                clear_restored_sync_identity(store)?;
            }
        }
        self.store_session_locked(store, &token)
            .await
            .map_err(|e| e.to_string())?;
        settings
            .set_setting_value("restore_reconnect_required", "false")
            .await
            .map_err(|e| e.to_string())?;
        *self
            .pending_login
            .lock()
            .map_err(|_| "Connect login unavailable")? = None;
        Ok(())
    }

    async fn store_session_locked(
        &self,
        store: &dyn SecretStore,
        token: &str,
    ) -> Result<(), TokenLifecycleError> {
        store
            .set_secret(CLOUD_REFRESH_TOKEN_KEY, token)
            .map_err(|err| TokenLifecycleError::Internal(err.to_string()))?;
        self.terminated.store(false, Ordering::SeqCst);
        self.expired.store(false, Ordering::SeqCst);
        self.clear_cache().await;
        let _ = store.delete_secret(CLOUD_ACCESS_TOKEN_KEY);
        Ok(())
    }

    /// Explicit logout removes persistent credentials and stops future refreshes.
    pub async fn clear_session(
        &self,
        store: &dyn SecretStore,
    ) -> Result<bool, TokenLifecycleError> {
        self.clear_session_with(store, || async {}).await
    }

    /// Keep worker shutdown in the same transition as credential cleanup so a
    /// replacement login cannot start a worker that the old logout then aborts.
    pub async fn clear_session_with<F, Fut>(
        &self,
        store: &dyn SecretStore,
        after_clear: F,
    ) -> Result<bool, TokenLifecycleError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let _guard = self.refresh_lock.lock().await;
        *self
            .pending_login
            .lock()
            .map_err(|_| TokenLifecycleError::Internal("Connect login unavailable".into()))? = None;
        self.expired.store(false, Ordering::SeqCst);
        let result = self.clear_session_locked(store).await;
        after_clear().await;
        result.map(|_| true)
    }

    async fn clear_session_locked(
        &self,
        store: &dyn SecretStore,
    ) -> Result<(), TokenLifecycleError> {
        self.terminated.store(true, Ordering::SeqCst);
        self.clear_cache().await;
        let _ = store.delete_secret(CLOUD_ACCESS_TOKEN_KEY);
        store
            .delete_secret(CLOUD_REFRESH_TOKEN_KEY)
            .map_err(|err| TokenLifecycleError::Internal(err.to_string()))
    }

    /// Pass the code step for the saved login. The code is verified with this
    /// backend's own token and the rotated tokens are kept before the refresh lock
    /// is released, so no refresh can reuse an older token in between and the app
    /// never holds a newer token than the backend. Tries each verified
    /// authenticator, as the dashboard does. Without one the login needs no code.
    pub async fn verify_mfa_code(
        &self,
        store: &dyn SecretStore,
        config: &TokenLifecycleConfig,
        code: &str,
    ) -> Result<(), TokenLifecycleError> {
        let _guard = self.refresh_lock.lock().await;
        let access_token = ensure_valid_access_token_locked(store, self, Some(config)).await?;
        let client = wealthfolio_http::client_builder()
            .timeout(Duration::from_secs(config.refresh_timeout_secs))
            .build()
            .map_err(|e| {
                TokenLifecycleError::Internal(format!("Failed to create HTTP client: {}", e))
            })?;
        let user: AuthUser = match auth_api_request(
            &client,
            config,
            &access_token,
            reqwest::Method::GET,
            "/auth/v1/user",
            "/auth/v1/user",
            None,
        )
        .await
        {
            Ok(user) => user,
            // Deleted elsewhere, e.g. when two-factor authentication was turned on.
            Err(error) if error.code == "session_not_found" => {
                self.clear_session_locked(store).await?;
                self.expired.store(true, Ordering::SeqCst);
                return Err(TokenLifecycleError::Unauthorized(format!(
                    "{SESSION_EXPIRED_CODE}: Session expired. Please sign in again. ({})",
                    error.message
                )));
            }
            Err(error) => return Err(TokenLifecycleError::Internal(error.message)),
        };
        let mut rejected = None;
        for factor in user
            .factors
            .iter()
            .filter(|factor| factor.factor_type == "totp" && factor.status == "verified")
        {
            let challenge: AuthChallenge = auth_api_request(
                &client,
                config,
                &access_token,
                reqwest::Method::POST,
                &format!("/auth/v1/factors/{}/challenge", factor.id),
                "/auth/v1/factors/{id}/challenge",
                Some(serde_json::json!({})),
            )
            .await
            .map_err(|error| TokenLifecycleError::Internal(error.message))?;
            let verified: RefreshTokenResponse = match auth_api_request(
                &client,
                config,
                &access_token,
                reqwest::Method::POST,
                &format!("/auth/v1/factors/{}/verify", factor.id),
                "/auth/v1/factors/{id}/verify",
                Some(serde_json::json!({ "challenge_id": challenge.id, "code": code })),
            )
            .await
            {
                Ok(verified) => verified,
                // The code may come from another of the user's authenticators.
                Err(error) if MFA_CODE_REJECTIONS.contains(&error.code.as_str()) => {
                    rejected = Some(error.message);
                    continue;
                }
                Err(error) => return Err(TokenLifecycleError::Internal(error.message)),
            };
            let refresh_token = verified
                .refresh_token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    TokenLifecycleError::Internal("Verification returned no refresh token".into())
                })?;
            self.store_session_locked(store, refresh_token).await?;
            let expires_at = compute_expires_at(
                &verified.access_token,
                verified.expires_in,
                config.expiry_buffer_secs,
            );
            write_cache(self, verified.access_token, expires_at).await;
            return Ok(());
        }
        match rejected {
            Some(message) => Err(TokenLifecycleError::MfaCodeRejected(format!(
                "{MFA_CODE_REJECTED_CODE}: {message}"
            ))),
            None => Ok(()),
        }
    }

    pub async fn clear_cache(&self) {
        let mut cache = self.cache.write().await;
        *cache = None;
    }
}

impl Default for TokenLifecycleState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TokenLifecycleError {
    #[error("{0}")]
    Unauthorized(String),
    #[error("{0}")]
    NotConfigured(String),
    #[error("{0}")]
    RefreshFailed(String),
    #[error("{0}")]
    Internal(String),
    #[error("{0}")]
    MfaCodeRejected(String),
}

#[derive(Debug, Clone)]
struct CachedAccessToken {
    token: String,
    expires_at: Instant,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
struct RefreshTokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RefreshErrorResponse {
    error: Option<String>,
    error_description: Option<String>,
    /// Supabase Auth error text.
    msg: Option<String>,
    /// Supabase gateway error text.
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JwtClaims {
    exp: Option<i64>,
}

pub async fn ensure_valid_access_token(
    secret_store: &dyn SecretStore,
    state: &TokenLifecycleState,
    config: Option<&TokenLifecycleConfig>,
) -> Result<String, TokenLifecycleError> {
    let _refresh_guard = state.refresh_lock.lock().await;
    ensure_valid_access_token_locked(secret_store, state, config).await
}

/// Initialize an adopted legacy profile's account reservation on first cloud use.
/// Bound profiles continue using their token without another identity lookup.
pub async fn ensure_profile_access_token(
    secret_store: &dyn SecretStore,
    state: &TokenLifecycleState,
    config: Option<&TokenLifecycleConfig>,
    api_url: &str,
    registry: &wealthfolio_core::profiles::ProfileRegistry,
    profile_id: uuid::Uuid,
) -> Result<String, TokenLifecycleError> {
    let _refresh_guard = state.refresh_lock.lock().await;
    let token = ensure_valid_access_token_locked(secret_store, state, config).await?;
    let profile = registry
        .profile(profile_id)
        .map_err(|error| TokenLifecycleError::Unauthorized(error.to_string()))?;
    if profile.connect.is_none() && profile.legacy_database.is_none() {
        return Err(TokenLifecycleError::Unauthorized(
            "CONNECT_REBIND_REQUIRED: Reconnect Wealthfolio Connect and confirm this profile's account before syncing."
                .into(),
        ));
    }
    if profile.connect.is_none() && profile.legacy_database.is_some() {
        let config = config.ok_or_else(|| {
            TokenLifecycleError::NotConfigured("Connect auth configuration is missing".into())
        })?;
        match verified_profile_binding(&token, config, api_url).await {
            Ok(binding) => registry
                .bind_connect(profile_id, binding)
                .map_err(|error| TokenLifecycleError::Unauthorized(error.to_string()))?,
            // A 2FA account's aal1 token can't read its identity until the code
            // step. Hand it out for that step: the cloud API rejects it for
            // everything else, and binding runs again on the first aal2 use.
            Err(error) if crate::is_mfa_required(&error) => {}
            Err(error) => return Err(TokenLifecycleError::Unauthorized(error)),
        }
    }
    Ok(token)
}

// Caller owns the existing refresh/login/logout lock.
async fn ensure_valid_access_token_locked(
    secret_store: &dyn SecretStore,
    state: &TokenLifecycleState,
    config: Option<&TokenLifecycleConfig>,
) -> Result<String, TokenLifecycleError> {
    if state.terminated.load(Ordering::SeqCst) {
        return Err(TokenLifecycleError::Unauthorized(
            if state.expired.load(Ordering::SeqCst) {
                format!("{SESSION_EXPIRED_CODE}: Session expired. Please sign in again.")
            } else {
                "Cloud session has ended. Please sign in again.".to_string()
            },
        ));
    }

    if let Some(token) = read_cached_token(state).await {
        return Ok(token);
    }

    let Some(config) = config else {
        return Err(TokenLifecycleError::NotConfigured(
            "Auth refresh configuration is missing".to_string(),
        ));
    };
    if !config.is_configured() {
        return Err(TokenLifecycleError::NotConfigured(
            "CONNECT_AUTH_URL or CONNECT_AUTH_PUBLISHABLE_KEY is not configured".to_string(),
        ));
    }

    let refresh_token = secret_store
        .get_secret(CLOUD_REFRESH_TOKEN_KEY)
        .map_err(|e| TokenLifecycleError::Internal(format!("Failed to read refresh token: {}", e)))?
        .ok_or_else(|| {
            TokenLifecycleError::Unauthorized(
                "No refresh token configured. Please sign in first.".to_string(),
            )
        })?;

    let response = refresh_access_token(&refresh_token, config).await;
    match response {
        Ok(response) => {
            let rotated_refresh = response
                .refresh_token
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(&refresh_token);
            secret_store
                .set_secret(CLOUD_REFRESH_TOKEN_KEY, rotated_refresh)
                .map_err(|e| {
                    TokenLifecycleError::Internal(format!("Failed to store refresh token: {}", e))
                })?;
            // Best-effort cleanup for legacy versions that persisted access tokens at rest.
            let _ = secret_store.delete_secret(CLOUD_ACCESS_TOKEN_KEY);

            let expires_at = compute_expires_at(
                &response.access_token,
                response.expires_in,
                config.expiry_buffer_secs,
            );
            write_cache(state, response.access_token.clone(), expires_at).await;

            Ok(response.access_token)
        }
        Err(err) => {
            if err.is_session_invalid() {
                state.clear_session_locked(secret_store).await?;
                state.expired.store(true, Ordering::SeqCst);
                return Err(TokenLifecycleError::Unauthorized(format!(
                    "{SESSION_EXPIRED_CODE}: Session expired. Please sign in again. ({})",
                    err.message
                )));
            }
            Err(TokenLifecycleError::RefreshFailed(err.message))
        }
    }
}

pub fn is_access_token_fresh(token: &str, now: SystemTime, expiry_buffer_secs: u64) -> bool {
    let Some(exp) = parse_jwt_exp(token) else {
        return false;
    };

    let Ok(now_secs) = now.duration_since(UNIX_EPOCH).map(|value| value.as_secs()) else {
        return false;
    };

    exp > now_secs as i64 + expiry_buffer_secs as i64
}

async fn read_cached_token(state: &TokenLifecycleState) -> Option<String> {
    let cache = state.cache.read().await;
    cache
        .as_ref()
        .filter(|value| value.expires_at > Instant::now())
        // Also verify wall-clock expiry: Instant doesn't advance during
        // device sleep (iOS/macOS), so the monotonic check alone can return
        // a JWT whose real `exp` has already passed.
        .filter(|value| {
            is_access_token_fresh(&value.token, SystemTime::now(), DEFAULT_EXPIRY_BUFFER_SECS)
        })
        .map(|value| value.token.clone())
}

async fn write_cache(state: &TokenLifecycleState, token: String, expires_at: Instant) {
    let mut cache = state.cache.write().await;
    *cache = Some(CachedAccessToken { token, expires_at });
}

fn compute_expires_at(token: &str, expires_in: Option<i64>, buffer_secs: u64) -> Instant {
    if let Some(ttl_secs) = expires_in.filter(|value| *value > 0) {
        let adjusted = (ttl_secs as u64).saturating_sub(buffer_secs).max(1);
        return Instant::now() + Duration::from_secs(adjusted);
    }

    compute_expires_at_from_jwt(token, buffer_secs).unwrap_or_else(Instant::now)
}

fn compute_expires_at_from_jwt(token: &str, buffer_secs: u64) -> Option<Instant> {
    let exp = parse_jwt_exp(token)?;
    let now_secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let adjusted = exp - now_secs - buffer_secs as i64;
    if adjusted <= 0 {
        return Some(Instant::now());
    }
    Some(Instant::now() + Duration::from_secs(adjusted as u64))
}

fn parse_jwt_exp(token: &str) -> Option<i64> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;

    let decoded = general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| general_purpose::URL_SAFE.decode(payload))
        .ok()?;

    let claims = serde_json::from_slice::<JwtClaims>(&decoded).ok()?;
    claims.exp
}

async fn refresh_access_token(
    refresh_token: &str,
    config: &TokenLifecycleConfig,
) -> Result<RefreshTokenResponse, RefreshRequestError> {
    let client = wealthfolio_http::client_builder()
        .timeout(Duration::from_secs(config.refresh_timeout_secs))
        .build()
        .map_err(|e| {
            RefreshRequestError::new(false, format!("Failed to create HTTP client: {}", e))
        })?;

    let token_url = format!("{}/auth/v1/token?grant_type=refresh_token", config.auth_url);
    let context = CloudRequestContext::new("POST", "/auth/v1/token?grant_type=refresh_token", None);
    let response = client
        .post(&token_url)
        .header("apikey", &config.publishable_key)
        .header("Content-Type", "application/json")
        .header(CLIENT_REQUEST_ID_HEADER, context.client_request_id.as_str())
        .json(&serde_json::json!({ "refresh_token": refresh_token }))
        .send()
        .await
        .map_err(|e| {
            log_failed_cloud_request("ConnectAuth", &context, None, None);
            RefreshRequestError::new(
                false,
                format!(
                    "Failed to refresh token: {} ({})",
                    e,
                    request_metadata_suffix(&context, None)
                ),
            )
        })?;

    let status = response.status();
    let request_id = server_request_id(response.headers());
    let body = response.text().await.map_err(|e| {
        log_failed_cloud_request("ConnectAuth", &context, Some(status), request_id.as_deref());
        RefreshRequestError::new(
            false,
            format!(
                "Failed to read response: {} ({})",
                e,
                request_metadata_suffix(&context, request_id.as_deref())
            ),
        )
    })?;

    if !status.is_success() {
        log_failed_cloud_request("ConnectAuth", &context, Some(status), request_id.as_deref());
        let parsed = serde_json::from_str::<RefreshErrorResponse>(&body).ok();
        let error_code = parsed
            .as_ref()
            .and_then(|value| value.error.clone())
            .unwrap_or_default();
        let oauth_message = parsed
            .as_ref()
            .and_then(|value| value.error_description.clone().or(value.error.clone()));
        // Classify with the whole body, but report only parsed error fields:
        // this message reaches logs and synced import records, and a raw body
        // can be an HTML error page.
        let invalid = is_session_invalid(
            status.as_u16(),
            &error_code,
            oauth_message.as_deref().unwrap_or(&body),
        );
        let error_message = oauth_message
            .or_else(|| parsed.and_then(|value| value.msg.or(value.message)))
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(RefreshRequestError::new(
            invalid,
            format!(
                "{} ({})",
                error_message,
                request_metadata_suffix(&context, request_id.as_deref())
            ),
        ));
    }

    serde_json::from_str::<RefreshTokenResponse>(&body).map_err(|e| {
        log_failed_cloud_request("ConnectAuth", &context, Some(status), request_id.as_deref());
        RefreshRequestError::new(
            false,
            format!(
                "Failed to parse token response: {} ({})",
                e,
                request_metadata_suffix(&context, request_id.as_deref())
            ),
        )
    })
}

fn is_session_invalid(status: u16, error_code: &str, message: &str) -> bool {
    if status == 401 || status == 403 {
        return true;
    }

    let code = error_code.to_ascii_lowercase();
    if code == "invalid_grant" || code == "refresh_token_not_found" {
        return true;
    }

    let lower = message.to_ascii_lowercase();
    lower.contains("invalid refresh token")
        || lower.contains("refresh token not found")
        || lower.contains("token has expired")
        || lower.contains("invalid grant")
}

#[derive(Debug)]
struct RefreshRequestError {
    session_invalid: bool,
    message: String,
}

impl RefreshRequestError {
    fn new(session_invalid: bool, message: String) -> Self {
        Self {
            session_invalid,
            message,
        }
    }

    fn is_session_invalid(&self) -> bool {
        self.session_invalid
    }
}

/// Supabase error codes for a wrong or out-of-date authenticator code.
const MFA_CODE_REJECTIONS: [&str; 3] = [
    "mfa_verification_failed",
    "mfa_verification_rejected",
    "mfa_challenge_expired",
];

#[derive(Debug, Deserialize)]
struct AuthUser {
    #[serde(default)]
    factors: Vec<AuthFactor>,
}

#[derive(Debug, Deserialize)]
struct AuthFactor {
    id: String,
    factor_type: String,
    status: String,
}

#[derive(Debug, Deserialize)]
struct AuthChallenge {
    id: String,
}

#[derive(Debug)]
struct AuthApiError {
    code: String,
    message: String,
}

/// A Supabase Auth request on behalf of the saved login. `log_path` keeps
/// factor ids out of the logs.
async fn auth_api_request<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    config: &TokenLifecycleConfig,
    access_token: &str,
    method: reqwest::Method,
    path: &str,
    log_path: &'static str,
    body: Option<serde_json::Value>,
) -> Result<T, AuthApiError> {
    let context = CloudRequestContext::new(
        if method == reqwest::Method::GET {
            "GET"
        } else {
            "POST"
        },
        log_path,
        None,
    );
    let mut request = client
        .request(method, format!("{}{}", config.auth_url, path))
        .header("apikey", &config.publishable_key)
        .bearer_auth(access_token)
        // Errors carry a string `code` from this API version on.
        .header("X-Supabase-Api-Version", "2024-01-01")
        .header(CLIENT_REQUEST_ID_HEADER, context.client_request_id.as_str());
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.map_err(|e| {
        log_failed_cloud_request("ConnectAuth", &context, None, None);
        AuthApiError {
            code: String::new(),
            message: format!(
                "Auth request failed: {} ({})",
                e,
                request_metadata_suffix(&context, None)
            ),
        }
    })?;
    let status = response.status();
    let request_id = server_request_id(response.headers());
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        log_failed_cloud_request("ConnectAuth", &context, Some(status), request_id.as_deref());
        let parsed = serde_json::from_str::<serde_json::Value>(&text).unwrap_or_default();
        // Older responses use `error_code` and `msg`; newer ones `code` and `message`.
        let code = parsed
            .get("error_code")
            .or_else(|| parsed.get("code"))
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        let message = parsed
            .get("message")
            .or_else(|| parsed.get("msg"))
            .and_then(|value| value.as_str())
            .map(str::to_string)
            // As for refreshes: the body can be an HTML error page.
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(AuthApiError {
            code,
            message: format!(
                "{} ({})",
                message,
                request_metadata_suffix(&context, request_id.as_deref())
            ),
        });
    }
    serde_json::from_str(&text).map_err(|e| {
        log_failed_cloud_request("ConnectAuth", &context, Some(status), request_id.as_deref());
        AuthApiError {
            code: String::new(),
            message: format!(
                "Failed to parse auth response: {} ({})",
                e,
                request_metadata_suffix(&context, request_id.as_deref())
            ),
        }
    })
}

/// Verify the server-reported user/team with the configured issuer. No JWT
/// payload or caller-supplied email is accepted as an identity assertion.
///
/// Callers hold `refresh_lock` and pass a candidate token, so this sends that
/// fixed token: a token source would wait on the same lock and send the cached one.
pub async fn verified_profile_binding(
    access_token: &str,
    config: &TokenLifecycleConfig,
    api_url: &str,
) -> Result<wealthfolio_core::profiles::ConnectBinding, String> {
    let user = crate::ConnectApiClient::new(api_url, access_token)
        .map_err(|e| e.to_string())?
        .get_user_info()
        .await
        .map_err(|e| e.to_string())?;
    Ok(wealthfolio_core::profiles::ConnectBinding {
        issuer: config.auth_url.clone(),
        user_id: user.id,
        team_id: user.team.map(|t| t.id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use std::sync::Arc;
    use wealthfolio_core::profiles::{DATABASE_KEY_SECRET, PROFILE_LOCK_KEY};

    #[test]
    fn restore_resets_identity_without_touching_saved_credentials() {
        let store = MemorySecrets::default();
        let preserved = [
            CLOUD_ACCESS_TOKEN_KEY,
            CLOUD_REFRESH_TOKEN_KEY,
            DATABASE_KEY_SECRET,
            "YAHOO",
            "addon.test.key",
            "cloud_backup_master_v1:synthetic-user",
            "cloud_backup_source_v1:synthetic-user",
        ];
        for key in preserved.into_iter().chain([
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ]) {
            store.set_secret(key, "synthetic secret").unwrap();
        }
        clear_restored_sync_identity(&store).unwrap();
        for key in [
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ] {
            assert!(store.get_secret(key).unwrap().is_none());
        }
        for key in preserved {
            assert_eq!(
                store.get_secret(key).unwrap().as_deref(),
                Some("synthetic secret")
            );
        }
        clear_restored_sync_identity(&store).unwrap();
        clear_connect_binding_credentials(&store).unwrap();
        for key in [CLOUD_ACCESS_TOKEN_KEY, CLOUD_REFRESH_TOKEN_KEY] {
            assert!(store.get_secret(key).unwrap().is_none());
        }
        assert!(store.get_secret(DATABASE_KEY_SECRET).unwrap().is_some());
    }

    #[test]
    fn restore_retains_only_installation_ids_and_rebind_removes_them() {
        let store = MemorySecrets::default();
        let nonce = uuid::Uuid::new_v4().to_string();
        let device = uuid::Uuid::new_v4().to_string();
        store
            .set_secret(
                SYNC_IDENTITY_KEY,
                &serde_json::json!({
                    "deviceNonce": nonce, "deviceId": device, "rootKey": "old-key",
                    "keyVersion": 5, "deviceSecretKey": "private", "devicePublicKey": "public"
                })
                .to_string(),
            )
            .unwrap();
        for _ in 0..2 {
            clear_restored_sync_identity(&store).unwrap();
            let identity: serde_json::Value =
                serde_json::from_str(&store.get_secret(SYNC_IDENTITY_KEY).unwrap().unwrap())
                    .unwrap();
            assert_eq!(
                identity,
                serde_json::json!({"version": 2, "deviceNonce": nonce, "deviceId": device})
            );
        }
        clear_connect_binding_credentials(&store).unwrap();
        assert!(store.get_secret(SYNC_IDENTITY_KEY).unwrap().is_none());
    }

    #[test]
    fn restored_identity_rejects_a_store_that_does_not_delete() {
        struct BrokenStore(&'static str);
        impl SecretStore for BrokenStore {
            fn get_secret(&self, key: &str) -> wealthfolio_core::errors::Result<Option<String>> {
                Ok((key == self.0).then(|| "still present".into()))
            }
            fn set_secret(&self, _: &str, _: &str) -> wealthfolio_core::errors::Result<()> {
                Ok(())
            }
            fn delete_secret(&self, _: &str) -> wealthfolio_core::errors::Result<()> {
                Ok(())
            }
        }
        for key in [
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ] {
            assert!(clear_restored_sync_identity(&BrokenStore(key)).is_err());
        }
    }

    struct ReconnectSettings {
        required: AtomicBool,
        clearing: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    #[async_trait::async_trait]
    impl wealthfolio_core::settings::SettingsServiceTrait for ReconnectSettings {
        fn get_setting_value(&self, _: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(Some(self.required.load(Ordering::SeqCst).to_string()))
        }
        async fn set_setting_value(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::errors::Result<()> {
            self.clearing.notify_one();
            self.release.notified().await;
            self.required.store(false, Ordering::SeqCst);
            Ok(())
        }
        fn get_settings(
            &self,
        ) -> wealthfolio_core::errors::Result<wealthfolio_core::settings::Settings> {
            unreachable!()
        }
        async fn update_settings(
            &self,
            _: &wealthfolio_core::settings::SettingsUpdate,
        ) -> wealthfolio_core::errors::Result<()> {
            unreachable!()
        }
        fn get_base_currency(&self) -> wealthfolio_core::errors::Result<Option<String>> {
            unreachable!()
        }
        fn is_auto_update_check_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
            unreachable!()
        }
        fn is_sync_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
            unreachable!()
        }
    }

    struct BindingSettings {
        required: AtomicBool,
    }
    #[async_trait::async_trait]
    impl wealthfolio_core::settings::SettingsServiceTrait for BindingSettings {
        fn get_setting_value(&self, _: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(Some(self.required.load(Ordering::SeqCst).to_string()))
        }
        async fn set_setting_value(
            &self,
            _: &str,
            value: &str,
        ) -> wealthfolio_core::errors::Result<()> {
            self.required.store(value == "true", Ordering::SeqCst);
            Ok(())
        }
        fn get_settings(
            &self,
        ) -> wealthfolio_core::errors::Result<wealthfolio_core::settings::Settings> {
            unreachable!()
        }
        async fn update_settings(
            &self,
            _: &wealthfolio_core::settings::SettingsUpdate,
        ) -> wealthfolio_core::errors::Result<()> {
            unreachable!()
        }
        fn get_base_currency(&self) -> wealthfolio_core::errors::Result<Option<String>> {
            unreachable!()
        }
        fn is_auto_update_check_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
            unreachable!()
        }
        fn is_sync_enabled(&self) -> wealthfolio_core::errors::Result<bool> {
            unreachable!()
        }
    }

    async fn serve_legacy_binding_responses(
        responses: Vec<(u16, &'static str)>,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = calls.clone();
        let server = tokio::spawn(async move {
            let mut responses = responses.into_iter();
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                }
                assert!(request.starts_with(b"GET /api/v1/user/me "));
                count.fetch_add(1, Ordering::SeqCst);
                let (status, body) = responses
                    .next()
                    .unwrap_or((500, r#"{"message":"Unexpected profile lookup"}"#));
                stream.write_all(format!(
                    "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
                ).as_bytes()).await.unwrap();
            }
        });
        (url, calls, server)
    }

    fn migration_registry(
        legacy: bool,
    ) -> (
        std::path::PathBuf,
        Arc<MemorySecrets>,
        wealthfolio_core::profiles::ProfileRegistry,
    ) {
        let root = std::env::temp_dir().join(format!("wf-legacy-binding-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        if legacy {
            std::fs::write(root.join("db"), b"existing database").unwrap();
        }
        let store = Arc::new(MemorySecrets::default());
        let registry = wealthfolio_core::profiles::ProfileRegistry::open(
            root.clone(),
            root.join("db"),
            store.clone(),
        )
        .unwrap();
        (root, store, registry)
    }

    async fn cache_migration_token(state: &TokenLifecycleState) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let token = fake_jwt_with_exp(now + 3600);
        write_cache(
            state,
            token.clone(),
            Instant::now() + Duration::from_secs(300),
        )
        .await;
        token
    }

    #[tokio::test]
    async fn legacy_binding_initializes_once_and_reserves_account_without_resetting_sync() {
        use wealthfolio_core::profiles::{ConnectBinding, ProfileError, PROFILE_AVATARS};
        let (root, store, registry) = migration_registry(true);
        let id = registry.default_id().unwrap();
        let state = TokenLifecycleState::new();
        state
            .store_session(store.as_ref(), "existing-refresh")
            .await
            .unwrap();
        let preserved = [
            SYNC_IDENTITY_KEY,
            LEGACY_SYNC_DEVICE_ID_KEY,
            wealthfolio_core::secrets::CLOUD_BACKUP_CONSENT_KEY,
        ];
        for key in preserved {
            store.set_secret(key, "preserved").unwrap();
        }
        let token = cache_migration_token(&state).await;
        let (url, calls, server) = serve_legacy_binding_responses(vec![(
            200,
            r#"{"id":"internal-user","team":{"id":"household"}}"#,
        )])
        .await;
        let config = TokenLifecycleConfig::new("issuer".into(), "test-key".into());
        let (first, second, third) = tokio::join!(
            ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id),
            ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id),
            ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id),
        );
        server.abort();
        let _ = server.await;
        for result in [first, second, third] {
            assert_eq!(result.unwrap(), token);
        }
        let binding = ConnectBinding {
            issuer: "issuer".into(),
            user_id: "internal-user".into(),
            team_id: Some("household".into()),
        };
        assert_eq!(registry.profile(id).unwrap().connect, Some(binding.clone()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // The API is closed: bound profiles must work without an identity request,
        // including after the token cache receives a new access token.
        let next_expiry = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 7200;
        let next_token = fake_jwt_with_exp(next_expiry);
        assert_ne!(next_token, token);
        write_cache(
            &state,
            next_token.clone(),
            Instant::now() + Duration::from_secs(300),
        )
        .await;
        assert_eq!(
            ensure_profile_access_token(store.as_ref(), &state, None, &url, &registry, id)
                .await
                .unwrap(),
            next_token,
        );
        let other = registry.create("Other", PROFILE_AVATARS[0]).unwrap().id;
        assert!(
            matches!(registry.bind_connect(other, binding.clone()), Err(ProfileError::DuplicateIdentity(owner)) if owner == id)
        );
        let other_store = registry.secret_store(&registry.profile(other).unwrap());
        let settings = BindingSettings {
            required: AtomicBool::new(false),
        };
        let rejected = TokenLifecycleState::new()
            .commit_profile_login(
                ProfileLoginContext {
                    store: other_store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: other,
                },
                "candidate",
                "candidate-refresh".into(),
                binding.clone(),
                false,
                || async { Ok(()) },
            )
            .await
            .unwrap_err();
        assert!(rejected.starts_with("CONNECT_PROFILE_EXISTS"));
        assert!(other_store
            .get_secret(CLOUD_REFRESH_TOKEN_KEY)
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("existing-refresh")
        );
        for key in preserved {
            assert_eq!(store.get_secret(key).unwrap().as_deref(), Some("preserved"));
        }
        drop(registry);
        let reopened =
            wealthfolio_core::profiles::ProfileRegistry::open(root.clone(), root.join("db"), store)
                .unwrap();
        assert_eq!(reopened.profile(id).unwrap().connect, Some(binding));
        drop(reopened);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn legacy_binding_failure_preserves_session_and_retries_on_next_use() {
        let (root, store, registry) = migration_registry(true);
        let id = registry.default_id().unwrap();
        let state = TokenLifecycleState::new();
        state
            .store_session(store.as_ref(), "existing-refresh")
            .await
            .unwrap();
        store.set_secret(SYNC_IDENTITY_KEY, "preserved").unwrap();
        cache_migration_token(&state).await;
        let (url, calls, server) = serve_legacy_binding_responses(vec![
            (503, r#"{"message":"Unavailable"}"#),
            (200, r#"{"id":"internal-user","team":{"id":"household"}}"#),
        ])
        .await;
        let config = TokenLifecycleConfig::new("issuer".into(), "test-key".into());
        let failed =
            ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id)
                .await;
        assert!(failed.is_err());
        assert!(registry.profile(id).unwrap().connect.is_none());
        assert!(state.is_session_configured(store.as_ref()).unwrap());
        assert_eq!(
            store.get_secret(SYNC_IDENTITY_KEY).unwrap().as_deref(),
            Some("preserved")
        );
        ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id)
            .await
            .unwrap();
        assert!(registry.profile(id).unwrap().connect.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        server.abort();
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn legacy_binding_waits_for_the_code_step_on_a_2fa_account() {
        let (root, store, registry) = migration_registry(true);
        let id = registry.default_id().unwrap();
        let state = TokenLifecycleState::new();
        state
            .store_session(store.as_ref(), "existing-refresh")
            .await
            .unwrap();
        let token = cache_migration_token(&state).await;
        let (url, calls, server) = serve_legacy_binding_responses(vec![
            (
                403,
                r#"{"error":"MFA_REQUIRED","code":"MFA_REQUIRED","message":"Two-factor authentication required"}"#,
            ),
            (200, r#"{"id":"internal-user","team":{"id":"household"}}"#),
        ])
        .await;
        let config = TokenLifecycleConfig::new("issuer".into(), "test-key".into());
        // The app gets the token for the code step; the profile stays unbound.
        assert_eq!(
            ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id)
                .await
                .unwrap(),
            token
        );
        assert!(registry.profile(id).unwrap().connect.is_none());
        assert!(state.is_session_configured(store.as_ref()).unwrap());
        // After the code step the lookup succeeds and binds as usual.
        ensure_profile_access_token(store.as_ref(), &state, Some(&config), &url, &registry, id)
            .await
            .unwrap();
        assert!(registry.profile(id).unwrap().connect.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        server.abort();
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn legacy_binding_skips_signed_out_and_nonlegacy_profiles() {
        for (legacy, has_session) in [(false, false), (false, true), (true, false)] {
            let (root, store, registry) = migration_registry(legacy);
            let id = registry.default_id().unwrap();
            let state = TokenLifecycleState::new();
            if has_session {
                state
                    .store_session(store.as_ref(), "existing-refresh")
                    .await
                    .unwrap();
                cache_migration_token(&state).await;
            }
            let (url, calls, server) = serve_legacy_binding_responses(vec![]).await;
            let config = TokenLifecycleConfig::new(url.clone(), "test-key".into());
            let result = ensure_profile_access_token(
                store.as_ref(),
                &state,
                Some(&config),
                &url,
                &registry,
                id,
            )
            .await;
            let error = result.unwrap_err().to_string();
            if has_session {
                assert!(error.starts_with("CONNECT_REBIND_REQUIRED"));
            } else {
                assert!(error.contains("No refresh token configured"));
            }
            assert!(registry.profile(id).unwrap().connect.is_none());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            server.abort();
            drop(registry);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[tokio::test]
    async fn legacy_first_login_preserves_state_and_later_account_changes_require_confirmation() {
        use wealthfolio_core::profiles::{ConnectBinding, ProfileRegistry};
        let root = std::env::temp_dir().join(format!("wf-legacy-login-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("db"), b"legacy database").unwrap();
        let store = Arc::new(MemorySecrets::default());
        let registry = ProfileRegistry::open(root.clone(), root.join("db"), store.clone()).unwrap();
        let id = registry.default_id().unwrap();
        for key in [SYNC_IDENTITY_KEY, LEGACY_SYNC_DEVICE_ID_KEY] {
            store.set_secret(key, "preserved").unwrap();
        }
        let state = TokenLifecycleState::new();
        let settings = BindingSettings {
            required: AtomicBool::new(false),
        };
        let binding = ConnectBinding {
            issuer: "issuer".into(),
            user_id: "user".into(),
            team_id: Some("team".into()),
        };
        // A restored database must not be mistaken for an ordinary upgrade.
        settings.required.store(true, Ordering::SeqCst);
        assert!(state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id
                },
                "candidate",
                "rotated".into(),
                binding.clone(),
                false,
                || async { panic!("restore cleanup requires confirmation") },
            )
            .await
            .unwrap_err()
            .starts_with("CONNECT_REBIND_REQUIRED"));
        assert!(registry.profile(id).unwrap().connect.is_none());
        settings.required.store(false, Ordering::SeqCst);
        // A signed-out legacy installation has enrollment but no refresh token.
        for _ in 0..2 {
            state
                .commit_profile_login(
                    ProfileLoginContext {
                        store: store.as_ref(),
                        settings: &settings,
                        registry: &registry,
                        profile_id: id,
                    },
                    "candidate",
                    "rotated".into(),
                    binding.clone(),
                    false,
                    || async { panic!("migration must not clear broker or sync state") },
                )
                .await
                .unwrap();
        }
        assert_eq!(registry.profile(id).unwrap().connect, Some(binding.clone()));
        assert!(!settings.required.load(Ordering::SeqCst));
        let changed = ConnectBinding {
            user_id: "other-user".into(),
            ..binding
        };
        assert!(state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id
                },
                "other",
                "other-rotated".into(),
                changed,
                false,
                || async { panic!("account changes require confirmation") },
            )
            .await
            .unwrap_err()
            .starts_with("CONNECT_REBIND_REQUIRED"));
        for key in [SYNC_IDENTITY_KEY, LEGACY_SYNC_DEVICE_ID_KEY] {
            assert_eq!(store.get_secret(key).unwrap().as_deref(), Some("preserved"));
        }
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("rotated")
        );
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn confirmation_reuses_rotated_candidate_and_reverifies_cloud_identity() {
        retry_rotated_candidate(false).await;
    }

    #[tokio::test]
    async fn failed_identity_lookup_retains_rotated_candidate_for_retry() {
        retry_rotated_candidate(true).await;
    }

    async fn retry_rotated_candidate(identity_unavailable: bool) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for step in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                loop {
                    let mut chunk = [0; 4096];
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0);
                    request.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some((headers, body)) = text.split_once("\r\n\r\n") {
                        let length = headers
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if body.len() >= length {
                            break;
                        }
                    }
                }
                let request = String::from_utf8(request).unwrap();
                if step == 1 && identity_unavailable {
                    // An invalid response fails identity decoding after successful rotation.
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
                    continue;
                }
                let body = if step % 2 == 0 {
                    assert!(request.contains(if step == 0 {
                        "original-candidate"
                    } else {
                        "rotated-candidate"
                    }));
                    r#"{"access_token":"verified-access","refresh_token":"rotated-candidate","expires_in":3600}"#
                } else {
                    assert!(request.contains("/api/v1/user/me"));
                    r#"{"id":"new-user"}"#
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            }
        });
        let root =
            std::env::temp_dir().join(format!("wf-rebinding-network-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Arc::new(MemorySecrets::default());
        let registry = wealthfolio_core::profiles::ProfileRegistry::open(
            root.clone(),
            root.join("db"),
            store.clone(),
        )
        .unwrap();
        let id = registry.default_id().unwrap();
        registry
            .bind_connect(
                id,
                wealthfolio_core::profiles::ConnectBinding {
                    issuer: url.clone(),
                    user_id: "old-user".into(),
                    team_id: None,
                },
            )
            .unwrap();
        let config = TokenLifecycleConfig::new(url.clone(), "test-key".into());
        let state = TokenLifecycleState::new();
        let settings = BindingSettings {
            required: AtomicBool::new(false),
        };
        let error = state
            .store_profile_session(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id,
                },
                "original-candidate",
                false,
                &config,
                &url,
                || async { panic!("confirmation required") },
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.starts_with("CONNECT_REBIND_REQUIRED"),
            !identity_unavailable
        );
        assert!(store.get_secret(CLOUD_REFRESH_TOKEN_KEY).unwrap().is_none());
        state
            .store_profile_session(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id,
                },
                "original-candidate",
                true,
                &config,
                &url,
                || async { Ok(()) },
            )
            .await
            .unwrap();
        assert_eq!(
            registry.profile(id).unwrap().connect.unwrap().user_id,
            "new-user"
        );
        server.join().unwrap();
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn confirmed_binding_changes_are_explicit_and_fail_closed() {
        use wealthfolio_core::profiles::{ConnectBinding, ProfileRegistry, PROFILE_AVATARS};
        let root = std::env::temp_dir().join(format!("wf-rebinding-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let store = Arc::new(MemorySecrets::default());
        let registry = ProfileRegistry::open(root.clone(), root.join("db"), store.clone()).unwrap();
        let id = registry.default_id().unwrap();
        let other = registry.create("Other", PROFILE_AVATARS[0]).unwrap().id;
        let old = ConnectBinding {
            issuer: "issuer".into(),
            user_id: "old".into(),
            team_id: Some("team".into()),
        };
        let new = ConnectBinding {
            user_id: "new".into(),
            ..old.clone()
        };
        let duplicate = ConnectBinding {
            user_id: "reserved".into(),
            ..old.clone()
        };
        registry.bind_connect(id, old.clone()).unwrap();
        registry.bind_connect(other, duplicate.clone()).unwrap();
        let state = TokenLifecycleState::new();
        let settings = BindingSettings {
            required: AtomicBool::new(false),
        };
        for key in [
            CLOUD_REFRESH_TOKEN_KEY,
            SYNC_IDENTITY_KEY,
            DATABASE_KEY_SECRET,
            PROFILE_LOCK_KEY,
            "unrelated",
        ] {
            store.set_secret(key, "original").unwrap();
        }
        let unbound = registry.create("Migrated", PROFILE_AVATARS[0]).unwrap().id;
        let migrated_candidate = ConnectBinding {
            user_id: "migrated-candidate".into(),
            ..old.clone()
        };
        assert!(state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: unbound
                },
                "candidate",
                "rotated".into(),
                migrated_candidate,
                false,
                || async { panic!("unknown old state requires confirmation") }
            )
            .await
            .unwrap_err()
            .starts_with("CONNECT_REBIND_REQUIRED"));
        assert!(registry.profile(unbound).unwrap().connect.is_none());
        let error = state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id,
                },
                "candidate",
                "rotated".into(),
                new.clone(),
                false,
                || async { panic!("must not clean before confirmation") },
            )
            .await
            .unwrap_err();
        assert!(error.starts_with("CONNECT_REBIND_REQUIRED"));
        assert_eq!(registry.profile(id).unwrap().connect, Some(old.clone()));
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("original")
        );
        assert!(!settings.required.load(Ordering::SeqCst));
        // Confirming never bypasses another profile's reservation.
        assert!(state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id
                },
                "candidate",
                "rotated".into(),
                duplicate,
                true,
                || async { panic!("must not clean duplicate") }
            )
            .await
            .unwrap_err()
            .starts_with("CONNECT_PROFILE_EXISTS"));
        // Same identity reconnect does not clear enrollment.
        state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id,
                },
                "same",
                "same".into(),
                old.clone(),
                false,
                || async { panic!("same account must retain sync") },
            )
            .await
            .unwrap();
        assert_eq!(
            store.get_secret(SYNC_IDENTITY_KEY).unwrap().as_deref(),
            Some("original")
        );
        // Failed cleanup cannot reactivate old credentials or bind the new user.
        assert!(state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id
                },
                "candidate",
                "rotated".into(),
                new.clone(),
                true,
                || async { Err("cleanup failed".into()) }
            )
            .await
            .is_err());
        assert!(settings.required.load(Ordering::SeqCst));
        assert!(store.get_secret(CLOUD_REFRESH_TOKEN_KEY).unwrap().is_none());
        assert_eq!(registry.profile(id).unwrap().connect, Some(old));
        state
            .commit_profile_login(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id: id,
                },
                "candidate",
                "rotated".into(),
                new.clone(),
                true,
                || async { Ok(()) },
            )
            .await
            .unwrap();
        assert_eq!(registry.profile(id).unwrap().connect, Some(new));
        assert!(!settings.required.load(Ordering::SeqCst));
        assert!(store.get_secret(SYNC_IDENTITY_KEY).unwrap().is_none());
        for key in [DATABASE_KEY_SECRET, PROFILE_LOCK_KEY, "unrelated"] {
            assert_eq!(store.get_secret(key).unwrap().as_deref(), Some("original"));
        }
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("rotated")
        );
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn reconnect_transition_serializes_competing_login_and_logout() {
        for logout in [false, true] {
            let state = Arc::new(TokenLifecycleState::new());
            let store = Arc::new(MemorySecrets::default());
            let settings = Arc::new(ReconnectSettings {
                required: AtomicBool::new(true),
                clearing: tokio::sync::Notify::new(),
                release: tokio::sync::Notify::new(),
            });
            store.set_secret(SYNC_IDENTITY_KEY, "old identity").unwrap();
            store
                .set_secret(LEGACY_SYNC_DEVICE_ID_KEY, "old device")
                .unwrap();
            let first = {
                let (state, store, settings) = (state.clone(), store.clone(), settings.clone());
                tokio::spawn(async move {
                    state
                        .store_session_after_restore(
                            store.as_ref(),
                            settings.as_ref(),
                            "first login",
                        )
                        .await
                })
            };
            settings.clearing.notified().await;
            // First login has stored its token, but must still hold the lifecycle
            // lock while the persistent reconnect gate is being cleared.
            let mut second = {
                let (state, store, settings) = (state.clone(), store.clone(), settings.clone());
                tokio::spawn(async move {
                    if logout {
                        state.clear_session(store.as_ref()).await.map(|_| ())
                    } else {
                        state
                            .store_session_after_restore(
                                store.as_ref(),
                                settings.as_ref(),
                                "second login",
                            )
                            .await
                    }
                })
            };
            assert!(tokio::time::timeout(Duration::from_millis(25), &mut second)
                .await
                .is_err());
            assert_eq!(
                store
                    .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                    .unwrap()
                    .as_deref(),
                Some("first login")
            );
            settings.release.notify_one();
            first.await.unwrap().unwrap();
            second.await.unwrap().unwrap();
            assert_eq!(
                store
                    .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                    .unwrap()
                    .as_deref(),
                if logout { None } else { Some("second login") }
            );
            assert!(store.get_secret(SYNC_IDENTITY_KEY).unwrap().is_none());
            assert!(store
                .get_secret(LEGACY_SYNC_DEVICE_ID_KEY)
                .unwrap()
                .is_none());
        }
    }

    fn fake_jwt_with_exp(exp: i64) -> String {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{}}}"#, exp));
        format!("{}.{}.sig", header, payload)
    }

    #[test]
    fn token_with_future_exp_is_fresh() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("current time after epoch")
            .as_secs() as i64;
        let token = fake_jwt_with_exp(now + 3600);
        assert!(is_access_token_fresh(&token, SystemTime::now(), 60));
    }

    #[test]
    fn token_near_expiry_is_stale() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("current time after epoch")
            .as_secs() as i64;
        let token = fake_jwt_with_exp(now + 30);
        assert!(!is_access_token_fresh(&token, SystemTime::now(), 60));
    }

    #[test]
    fn handed_out_tokens_outlast_the_app_sdk_refresh_margin() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("current time after epoch")
            .as_secs() as i64;
        // auth-js refreshes within 90 s of expiry; never hand out a token that close.
        let token = fake_jwt_with_exp(now + 100);
        assert!(!is_access_token_fresh(
            &token,
            SystemTime::now(),
            DEFAULT_EXPIRY_BUFFER_SECS
        ));
    }

    #[test]
    fn malformed_token_is_stale() {
        assert!(!is_access_token_fresh(
            "malformed.token",
            SystemTime::now(),
            60
        ));
    }

    #[test]
    fn invalid_grant_is_classified_as_session_invalid() {
        assert!(is_session_invalid(
            400,
            "invalid_grant",
            "Invalid refresh token"
        ));
        assert!(is_session_invalid(401, "", "unauthorized"));
    }

    #[tokio::test]
    async fn refresh_errors_report_parsed_fields_but_classify_with_the_body() {
        let (url, server) = serve_cloud(|request| {
            let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
            match serde_json::from_str::<serde_json::Value>(body).unwrap()["refresh_token"]
                .as_str()
                .unwrap()
            {
                "html-invalid" => (
                    400,
                    "<html>non-json response: invalid refresh token body-marker</html>".into(),
                ),
                "html-outage" => (503, "<html>Bad gateway body-marker</html>".into()),
                "supabase-auth" => (
                    400,
                    r#"{"code":400,"error_code":"refresh_token_not_found","msg":"Invalid Refresh Token: Refresh Token Not Found"}"#.into(),
                ),
                "supabase-gateway" => (401, r#"{"message":"Invalid API key"}"#.into()),
                _ => (
                    400,
                    r#"{"error":"invalid_grant","error_description":"Invalid Refresh Token: Already Used"}"#.into(),
                ),
            }
        })
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());

        for (refresh_token, invalid, message) in [
            ("html-invalid", true, "HTTP 400 ("),
            ("html-outage", false, "HTTP 503 ("),
            (
                "supabase-auth",
                true,
                "Invalid Refresh Token: Refresh Token Not Found (",
            ),
            ("supabase-gateway", true, "Invalid API key ("),
            ("oauth", true, "Invalid Refresh Token: Already Used ("),
        ] {
            let error = refresh_access_token(refresh_token, &config)
                .await
                .unwrap_err();
            assert_eq!(error.is_session_invalid(), invalid, "{refresh_token}");
            assert!(error.message.starts_with(message), "{}", error.message);
            assert!(error.message.contains("clientRequestId="));
            assert!(!error.message.contains("body-marker"));
            assert!(!error.message.contains("error_code"));
        }
        server.abort();
    }
    #[derive(Default)]
    struct MemorySecrets(std::sync::Mutex<std::collections::HashMap<String, String>>);

    impl SecretStore for MemorySecrets {
        fn get_secret(&self, key: &str) -> wealthfolio_core::errors::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn set_secret(&self, key: &str, value: &str) -> wealthfolio_core::errors::Result<()> {
            self.0
                .lock()
                .unwrap()
                .insert(key.to_string(), value.to_string());
            Ok(())
        }
        fn delete_secret(&self, key: &str) -> wealthfolio_core::errors::Result<()> {
            self.0.lock().unwrap().remove(key);
            Ok(())
        }
    }

    #[tokio::test]
    async fn logout_clears_credentials_even_without_a_ui_listener() {
        let store = MemorySecrets::default();
        let state = TokenLifecycleState::new();
        state.store_session(&store, "account-a").await.unwrap();
        state.clear_session(&store).await.unwrap();
        assert!(!state.is_session_configured(&store).unwrap());
        assert!(!TokenLifecycleState::new()
            .is_session_configured(&store)
            .unwrap());
        assert!(ensure_valid_access_token(&store, &state, None)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rejected_refresh_reports_expiry_and_keeps_the_device_identity() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = TokenLifecycleConfig::new(
            format!("http://{}", listener.local_addr().unwrap()),
            "test-key".into(),
        );
        // Supabase deletes aal1 sessions when two-factor authentication is turned on.
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            let body = r#"{"error":"invalid_grant","error_description":"Invalid Refresh Token: Refresh Token Not Found"}"#;
            write!(stream, "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let store = MemorySecrets::default();
        store
            .set_secret(SYNC_IDENTITY_KEY, "paired-device")
            .unwrap();
        let state = TokenLifecycleState::new();
        state
            .store_session(&store, "deleted-session")
            .await
            .unwrap();

        let error = ensure_valid_access_token(&store, &state, Some(&config))
            .await
            .unwrap_err()
            .to_string();
        server.join().unwrap();
        assert!(error.starts_with(SESSION_EXPIRED_CODE), "{error}");
        assert!(!state.is_session_configured(&store).unwrap());
        assert!(store.get_secret(CLOUD_REFRESH_TOKEN_KEY).unwrap().is_none());
        assert_eq!(
            store.get_secret(SYNC_IDENTITY_KEY).unwrap().as_deref(),
            Some("paired-device")
        );
        // Later callers (a sync worker, then the app's restore) see the same reason.
        let again = ensure_valid_access_token(&store, &state, Some(&config))
            .await
            .unwrap_err()
            .to_string();
        assert!(again.starts_with(SESSION_EXPIRED_CODE), "{again}");

        // A chosen sign-out is not an expiry; a new login resets both.
        state.clear_session(&store).await.unwrap();
        let signed_out = ensure_valid_access_token(&store, &state, Some(&config))
            .await
            .unwrap_err()
            .to_string();
        assert!(!signed_out.contains(SESSION_EXPIRED_CODE), "{signed_out}");
        state.store_session(&store, "new-login").await.unwrap();
        assert!(state.is_session_configured(&store).unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn termination_waits_for_refresh_and_removes_rotated_credentials() {
        use std::io::{Read, Write};
        use std::sync::Arc;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let config = TokenLifecycleConfig::new(
            format!("http://{}", listener.local_addr().unwrap()),
            "test-key".into(),
        );
        let (received_tx, received_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            assert!(stream.read(&mut request).unwrap() > 0);
            received_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let body = r#"{"access_token":"test-access","refresh_token":"rotated-refresh","expires_in":3600}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let state = Arc::new(TokenLifecycleState::new());
        let store = Arc::new(MemorySecrets::default());
        state
            .store_session(store.as_ref(), "original-refresh")
            .await
            .unwrap();
        let refresh = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move { ensure_valid_access_token(store.as_ref(), &state, Some(&config)).await }
        });
        received_rx.await.unwrap();
        let mut terminate = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move { state.clear_session(store.as_ref()).await }
        });
        assert!(
            tokio::time::timeout(Duration::from_millis(20), &mut terminate)
                .await
                .is_err()
        );
        release_tx.send(()).unwrap();
        refresh.await.unwrap().unwrap();
        terminate.await.unwrap().unwrap();
        assert!(store.get_secret(CLOUD_REFRESH_TOKEN_KEY).unwrap().is_none());
        assert!(state.cache.read().await.is_none());
        assert!(!state.is_session_configured(store.as_ref()).unwrap());
        server.join().unwrap();
    }
    #[tokio::test]
    async fn replacement_login_waits_until_old_worker_shutdown_finishes() {
        use std::sync::Arc;
        let state = Arc::new(TokenLifecycleState::new());
        let store = Arc::new(MemorySecrets::default());
        state
            .store_session(store.as_ref(), "account-a")
            .await
            .unwrap();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let terminate = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move {
                state
                    .clear_session_with(store.as_ref(), || async {
                        shutdown_tx.send(()).unwrap();
                        release_rx.await.unwrap();
                    })
                    .await
            }
        });
        shutdown_rx.await.unwrap();
        let mut login = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move { state.store_session(store.as_ref(), "account-b").await }
        });
        assert!(tokio::time::timeout(Duration::from_millis(20), &mut login)
            .await
            .is_err());
        release_tx.send(()).unwrap();
        terminate.await.unwrap().unwrap();
        login.await.unwrap().unwrap();
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("account-b")
        );
        assert!(state.is_session_configured(store.as_ref()).unwrap());
    }

    /// Fake auth and Connect API on one address. `respond` maps each full
    /// request (headers and body) to a status and JSON body.
    async fn serve_cloud<F>(respond: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: Fn(&str) -> (u16, String) + Send + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let request = loop {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                    let text = String::from_utf8_lossy(&request);
                    if let Some((headers, body)) = text.split_once("\r\n\r\n") {
                        let length = headers
                            .lines()
                            .filter_map(|line| line.split_once(':'))
                            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if body.len() >= length {
                            break text.into_owned();
                        }
                    }
                };
                let (status, body) = respond(&request);
                stream.write_all(format!(
                    "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
                ).as_bytes()).await.unwrap();
            }
        });
        (url, server)
    }

    fn bearer_token(request: &str) -> String {
        request
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            .map(|(_, value)| value.trim().trim_start_matches("Bearer ").to_string())
            .unwrap_or_default()
    }

    /// The bound profile's token, read for each request as the runtimes do.
    struct ProfileTokenSource {
        store: Arc<MemorySecrets>,
        state: Arc<TokenLifecycleState>,
        config: TokenLifecycleConfig,
        api_url: String,
        registry: Arc<wealthfolio_core::profiles::ProfileRegistry>,
        profile_id: uuid::Uuid,
    }

    #[async_trait::async_trait]
    impl crate::AccessTokenSource for ProfileTokenSource {
        async fn access_token(&self) -> wealthfolio_core::errors::Result<String> {
            ensure_profile_access_token(
                self.store.as_ref(),
                &self.state,
                Some(&self.config),
                &self.api_url,
                &self.registry,
                self.profile_id,
            )
            .await
            .map_err(|e| wealthfolio_core::errors::Error::Unexpected(e.to_string()))
        }
    }

    #[tokio::test]
    async fn token_source_sends_no_refresh_request_while_the_cached_token_is_fresh() {
        let (root, store, registry) = migration_registry(false);
        let profile_id = registry.default_id().unwrap();
        registry
            .bind_connect(
                profile_id,
                wealthfolio_core::profiles::ConnectBinding {
                    issuer: "issuer".into(),
                    user_id: "user".into(),
                    team_id: None,
                },
            )
            .unwrap();
        let state = Arc::new(TokenLifecycleState::new());
        state
            .store_session(store.as_ref(), "stored-refresh")
            .await
            .unwrap();
        let cached = cache_migration_token(&state).await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let refreshed = fake_jwt_with_exp(now + 7200);
        let refreshes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_tokens = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (url, server) = serve_cloud({
            let refreshes = refreshes.clone();
            let api_tokens = api_tokens.clone();
            let refreshed = refreshed.clone();
            move |request| {
                if request.starts_with("POST /auth/v1/token") {
                    refreshes.fetch_add(1, Ordering::SeqCst);
                    let body = format!(
                        r#"{{"access_token":"{refreshed}","refresh_token":"rotated-refresh","expires_in":3600}}"#
                    );
                    return (200, body);
                }
                assert!(request.starts_with("GET /api/v1/subscription/plans "));
                api_tokens.lock().unwrap().push(bearer_token(request));
                (200, r#"{"plans":[]}"#.into())
            }
        })
        .await;
        let client = crate::ConnectApiClient::with_token_source(
            &url,
            Arc::new(ProfileTokenSource {
                store: store.clone(),
                state: state.clone(),
                config: TokenLifecycleConfig::new(url.clone(), "test-key".into()),
                api_url: url.clone(),
                registry: Arc::new(registry),
                profile_id,
            }),
        )
        .unwrap();

        for _ in 0..3 {
            client.get_subscription_plans().await.unwrap();
        }
        assert_eq!(refreshes.load(Ordering::SeqCst), 0);
        assert_eq!(*api_tokens.lock().unwrap(), vec![cached; 3]);

        // Within the 60 s expiry buffer the next request refreshes once, and
        // later requests reuse the refreshed token.
        write_cache(
            &state,
            fake_jwt_with_exp(now + 30),
            Instant::now() + Duration::from_secs(300),
        )
        .await;
        client.get_subscription_plans().await.unwrap();
        client.get_subscription_plans().await.unwrap();
        server.abort();
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(
            api_tokens.lock().unwrap()[3..],
            [refreshed.clone(), refreshed]
        );
        drop(client);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn login_checks_the_candidate_token_while_holding_the_refresh_lock() {
        let (root, store, registry) = migration_registry(false);
        let profile_id = registry.default_id().unwrap();
        let state = Arc::new(TokenLifecycleState::new());
        let cached = cache_migration_token(&state).await;
        let identity_checks = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (url, server) = serve_cloud({
            let state = state.clone();
            let identity_checks = identity_checks.clone();
            move |request| {
                if request.starts_with("POST /auth/v1/token") {
                    assert!(request.contains("supplied-refresh"));
                    return (
                        200,
                        r#"{"access_token":"candidate-access","refresh_token":"rotated-refresh","expires_in":3600}"#.into(),
                    );
                }
                assert!(request.starts_with("GET /api/v1/user/me "));
                let lock_held = state.refresh_lock.try_lock().is_err();
                identity_checks
                    .lock()
                    .unwrap()
                    .push((bearer_token(request), lock_held));
                (200, r#"{"id":"user-1"}"#.into())
            }
        })
        .await;
        let config = TokenLifecycleConfig::new(url.clone(), "test-key".into());
        let settings = BindingSettings {
            required: AtomicBool::new(false),
        };

        // A token source here would wait on the lock this login holds.
        tokio::time::timeout(
            Duration::from_secs(10),
            state.store_profile_session(
                ProfileLoginContext {
                    store: store.as_ref(),
                    settings: &settings,
                    registry: &registry,
                    profile_id,
                },
                "supplied-refresh",
                false,
                &config,
                &url,
                || async { Ok(()) },
            ),
        )
        .await
        .expect("login waited on its own refresh lock")
        .unwrap();
        server.abort();

        assert_ne!(cached, "candidate-access");
        assert_eq!(
            *identity_checks.lock().unwrap(),
            vec![("candidate-access".to_string(), true)]
        );
        assert_eq!(
            registry
                .profile(profile_id)
                .unwrap()
                .connect
                .unwrap()
                .user_id,
            "user-1"
        );
        drop(registry);
        std::fs::remove_dir_all(root).unwrap();
    }

    type AuthRequests = Arc<std::sync::Mutex<Vec<String>>>;

    /// Holds back the answer to request `index` (0-based): signals when it
    /// arrives, then waits to be released.
    type HeldResponse = (
        usize,
        tokio::sync::oneshot::Sender<()>,
        tokio::sync::oneshot::Receiver<()>,
    );

    /// A fake Supabase Auth server: answers each request in order, checking its
    /// request line, and records the requests.
    async fn serve_auth_responses(
        responses: Vec<(&'static str, u16, String)>,
        mut held: Option<HeldResponse>,
    ) -> (String, AuthRequests, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests: AuthRequests = Arc::default();
        let seen = requests.clone();
        let server = tokio::spawn(async move {
            for (index, (request_line, status, body)) in responses.into_iter().enumerate() {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let header_end = loop {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                    if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let head = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map(|value| value.trim().parse::<usize>().unwrap())
                    .unwrap_or(0);
                while request.len() < header_end + length {
                    assert!(stream.read_buf(&mut request).await.unwrap() > 0);
                }
                let text = String::from_utf8_lossy(&request).to_string();
                assert!(text.starts_with(request_line), "{text}");
                seen.lock().unwrap().push(text);
                if held.as_ref().is_some_and(|(at, _, _)| *at == index) {
                    let (_, received, release) = held.take().unwrap();
                    received.send(()).unwrap();
                    release.await.unwrap();
                }
                stream.write_all(format!(
                    "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
                ).as_bytes()).await.unwrap();
            }
        });
        (url, requests, server)
    }

    async fn saved_login_with_cached_token() -> (MemorySecrets, TokenLifecycleState, String) {
        let store = MemorySecrets::default();
        let state = TokenLifecycleState::new();
        state.store_session(&store, "saved-refresh").await.unwrap();
        let token = cache_migration_token(&state).await;
        (store, state, token)
    }

    const TWO_AUTHENTICATORS: &str = r#"{"factors":[
        {"id":"phone","factor_type":"totp","status":"verified"},
        {"id":"backup","factor_type":"totp","status":"verified"},
        {"id":"draft","factor_type":"totp","status":"unverified"}
    ]}"#;
    const WRONG_CODE: &str =
        r#"{"code":"mfa_verification_failed","message":"Invalid TOTP code entered"}"#;

    #[tokio::test]
    async fn code_step_tries_each_authenticator_and_keeps_the_rotated_login() {
        let (store, state, saved_access) = saved_login_with_cached_token().await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let stepped_up = fake_jwt_with_exp(now + 3600);
        let (url, requests, server) = serve_auth_responses(vec![
            ("GET /auth/v1/user ", 200, TWO_AUTHENTICATORS.into()),
            ("POST /auth/v1/factors/phone/challenge ", 200, r#"{"id":"c1"}"#.into()),
            ("POST /auth/v1/factors/phone/verify ", 422, WRONG_CODE.into()),
            ("POST /auth/v1/factors/backup/challenge ", 200, r#"{"id":"c2"}"#.into()),
            (
                "POST /auth/v1/factors/backup/verify ",
                200,
                format!(
                    r#"{{"access_token":"{stepped_up}","refresh_token":"rotated-refresh","expires_in":3600}}"#
                ),
            ),
        ], None)
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());

        state
            .verify_mfa_code(&store, &config, "123456")
            .await
            .unwrap();
        server.await.unwrap();

        // The backend keeps the stepped-up login; callers get its token without a refresh.
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("rotated-refresh")
        );
        assert_eq!(
            ensure_valid_access_token(&store, &state, None)
                .await
                .unwrap(),
            stepped_up
        );
        let requests = requests.lock().unwrap();
        assert!(requests
            .iter()
            .all(|request| request.to_ascii_lowercase().contains(&format!(
                "authorization: bearer {}",
                saved_access.to_ascii_lowercase()
            ))));
        assert!(requests[2].contains(r#""challenge_id":"c1""#) && requests[2].contains("123456"));
        assert!(requests[4].contains(r#""challenge_id":"c2""#) && requests[4].contains("123456"));
    }

    #[tokio::test]
    async fn rejected_code_keeps_the_saved_login() {
        let (store, state, saved_access) = saved_login_with_cached_token().await;
        let (url, _, server) = serve_auth_responses(
            vec![
                (
                    "GET /auth/v1/user ",
                    200,
                    r#"{"factors":[{"id":"phone","factor_type":"totp","status":"verified"}]}"#
                        .into(),
                ),
                (
                    "POST /auth/v1/factors/phone/challenge ",
                    200,
                    r#"{"id":"c1"}"#.into(),
                ),
                (
                    "POST /auth/v1/factors/phone/verify ",
                    422,
                    WRONG_CODE.into(),
                ),
            ],
            None,
        )
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());

        let error = state
            .verify_mfa_code(&store, &config, "000000")
            .await
            .unwrap_err();
        server.await.unwrap();

        assert!(matches!(error, TokenLifecycleError::MfaCodeRejected(_)));
        assert!(error.to_string().starts_with(MFA_CODE_REJECTED_CODE));
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("saved-refresh")
        );
        assert_eq!(
            ensure_valid_access_token(&store, &state, None)
                .await
                .unwrap(),
            saved_access
        );
    }

    #[tokio::test]
    async fn code_step_on_a_deleted_login_reports_expiry_and_keeps_pairing() {
        let (store, state, _) = saved_login_with_cached_token().await;
        store
            .set_secret(SYNC_IDENTITY_KEY, "paired-device")
            .unwrap();
        // Supabase deletes aal1 sessions when two-factor authentication is turned on.
        let (url, _, server) = serve_auth_responses(vec![(
            "GET /auth/v1/user ",
            403,
            r#"{"code":"session_not_found","message":"Session from session_id claim in JWT does not exist"}"#
                .into(),
        )], None)
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());

        let error = state
            .verify_mfa_code(&store, &config, "123456")
            .await
            .unwrap_err()
            .to_string();
        server.await.unwrap();

        assert!(error.starts_with(SESSION_EXPIRED_CODE), "{error}");
        assert!(!state.is_session_configured(&store).unwrap());
        assert_eq!(
            store.get_secret(SYNC_IDENTITY_KEY).unwrap().as_deref(),
            Some("paired-device")
        );
    }

    #[tokio::test]
    async fn login_without_an_authenticator_needs_no_code() {
        let (store, state, _) = saved_login_with_cached_token().await;
        let (url, requests, server) = serve_auth_responses(
            vec![("GET /auth/v1/user ", 200, r#"{"factors":[]}"#.into())],
            None,
        )
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());

        state
            .verify_mfa_code(&store, &config, "123456")
            .await
            .unwrap();
        server.await.unwrap();

        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(
            store
                .get_secret(CLOUD_REFRESH_TOKEN_KEY)
                .unwrap()
                .as_deref(),
            Some("saved-refresh")
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn code_step_holds_the_token_lock_until_the_rotated_login_is_kept() {
        let state = Arc::new(TokenLifecycleState::new());
        let store = Arc::new(MemorySecrets::default());
        state
            .store_session(store.as_ref(), "saved-refresh")
            .await
            .unwrap();
        cache_migration_token(&state).await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let stepped_up = fake_jwt_with_exp(now + 3600);
        let (received_tx, received_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let (url, _, server) = serve_auth_responses(
            vec![
                (
                    "GET /auth/v1/user ",
                    200,
                    r#"{"factors":[{"id":"phone","factor_type":"totp","status":"verified"}]}"#
                        .into(),
                ),
                ("POST /auth/v1/factors/phone/challenge ", 200, r#"{"id":"c1"}"#.into()),
                (
                    "POST /auth/v1/factors/phone/verify ",
                    200,
                    format!(
                        r#"{{"access_token":"{stepped_up}","refresh_token":"rotated-refresh","expires_in":3600}}"#
                    ),
                ),
            ],
            Some((2, received_tx, release_rx)),
        )
        .await;
        let config = TokenLifecycleConfig::new(url, "test-key".into());
        let verify = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move {
                state
                    .verify_mfa_code(store.as_ref(), &config, "123456")
                    .await
            }
        });
        received_rx.await.unwrap();

        // A sync worker asks for a token, then the user signs out, while Supabase
        // is still answering the verification.
        let mut access = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move { ensure_valid_access_token(store.as_ref(), &state, None).await }
        });
        tokio::time::sleep(Duration::from_millis(10)).await;
        let mut logout = tokio::spawn({
            let state = Arc::clone(&state);
            let store = Arc::clone(&store);
            async move { state.clear_session(store.as_ref()).await }
        });
        assert!(tokio::time::timeout(Duration::from_millis(20), &mut access)
            .await
            .is_err());
        assert!(tokio::time::timeout(Duration::from_millis(20), &mut logout)
            .await
            .is_err());

        release_tx.send(()).unwrap();
        verify.await.unwrap().unwrap();
        server.await.unwrap();
        // The worker gets the stepped-up token, never the one it replaced.
        assert_eq!(access.await.unwrap().unwrap(), stepped_up);
        logout.await.unwrap().unwrap();
        assert!(store.get_secret(CLOUD_REFRESH_TOKEN_KEY).unwrap().is_none());
        assert!(state.cache.read().await.is_none());
        assert!(!state.is_session_configured(store.as_ref()).unwrap());
    }
}
