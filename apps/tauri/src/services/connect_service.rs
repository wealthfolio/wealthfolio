//! Service for interacting with Wealthfolio Connect cloud API.
//!
//! This service wraps the ConnectApiClient with keyring token retrieval,
//! providing a simple interface for cloud API operations.

use std::sync::Arc;

use wealthfolio_connect::{
    default_cloud_api_url, ensure_profile_access_token, ensure_valid_access_token,
    AccessTokenSource, ConnectApiClient, ProfileBindingSnapshot, ResolvedBrokerTransport,
    TokenLifecycleConfig, TokenLifecycleState,
};
use wealthfolio_core::{secrets::SecretStore, settings::SettingsServiceTrait};

/// Returns true when broker/connect sync was compiled in.
pub fn is_connect_sync_enabled() -> bool {
    cfg!(feature = "connect-sync")
}

/// Returns true when device sync was compiled in.
pub fn is_device_sync_enabled() -> bool {
    cfg!(feature = "device-sync")
}

/// Returns true when any cloud sync feature is compiled in.
pub fn is_cloud_sync_enabled() -> bool {
    is_connect_sync_enabled() || is_device_sync_enabled()
}

/// Returns the cloud API base URL when a sync feature is enabled.
pub fn cloud_api_base_url() -> Option<String> {
    if !is_cloud_sync_enabled() {
        return None;
    }

    option_env!("CONNECT_API_URL")
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| Some(default_cloud_api_url().to_string()))
}

fn connect_auth_url() -> Option<String> {
    option_env!("CONNECT_AUTH_URL")
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
}

fn connect_auth_publishable_key() -> Option<String> {
    option_env!("CONNECT_AUTH_PUBLISHABLE_KEY")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn token_lifecycle_config() -> Option<TokenLifecycleConfig> {
    let auth_url = connect_auth_url()?;
    let publishable_key = connect_auth_publishable_key()?;
    Some(TokenLifecycleConfig::new(auth_url, publishable_key))
}

/// Service for interacting with Wealthfolio Connect cloud API.
///
/// This service handles keyring token retrieval and provides
/// convenient methods for common cloud API operations.
pub struct ConnectService {
    binding:
        std::sync::RwLock<Option<(Arc<wealthfolio_core::profiles::ProfileRegistry>, uuid::Uuid)>>,
    secret_store: Arc<dyn SecretStore>,
    settings: Arc<dyn SettingsServiceTrait>,
    token_lifecycle: Arc<TokenLifecycleState>,
}

impl ConnectService {
    /// Create a new ConnectService instance.
    pub fn new(
        secret_store: Arc<dyn SecretStore>,
        settings: Arc<dyn SettingsServiceTrait>,
    ) -> Self {
        Self {
            binding: std::sync::RwLock::new(None),
            secret_store,
            settings,
            token_lifecycle: Arc::new(TokenLifecycleState::new()),
        }
    }

    pub fn set_profile_binding(
        &self,
        registry: Arc<wealthfolio_core::profiles::ProfileRegistry>,
        id: uuid::Uuid,
    ) {
        *self.binding.write().expect("binding initialization") = Some((registry, id));
    }
    /// Returns a valid access token, refreshing it through Supabase when needed.
    pub async fn get_valid_access_token(&self) -> Result<String, String> {
        if !is_cloud_sync_enabled() {
            return Err("Cloud sync feature is disabled in this build.".to_string());
        }

        if self
            .settings
            .requires_cloud_reconnect()
            .map_err(|e| e.to_string())?
        {
            return Err("Reconnect Wealthfolio Connect after restoring this backup.".into());
        }
        let config = token_lifecycle_config();
        let binding = self
            .binding
            .read()
            .map_err(|_| "Profile binding unavailable")?
            .clone();
        let token = match binding {
            Some((registry, id)) => {
                ensure_profile_access_token(
                    self.secret_store.as_ref(),
                    self.token_lifecycle.as_ref(),
                    config.as_ref(),
                    &cloud_api_base_url().ok_or("Connect unavailable")?,
                    registry.as_ref(),
                    id,
                )
                .await
            }
            None => {
                ensure_valid_access_token(
                    self.secret_store.as_ref(),
                    self.token_lifecycle.as_ref(),
                    config.as_ref(),
                )
                .await
            }
        };
        token.map_err(|err| err.to_string())
    }

    pub fn is_session_configured(&self) -> Result<bool, String> {
        if self
            .settings
            .requires_cloud_reconnect()
            .map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        self.token_lifecycle
            .is_session_configured(self.secret_store.as_ref())
            .map_err(|err| err.to_string())
    }

    pub async fn store_session<F, Fut>(
        &self,
        token: &str,
        confirm_rebind: bool,
        cleanup: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let (registry, id) = self
            .binding
            .read()
            .map_err(|_| "Profile binding unavailable")?
            .clone()
            .ok_or("Profile binding unavailable")?;
        let config = token_lifecycle_config().ok_or("Connect auth unavailable")?;
        self.token_lifecycle
            .store_profile_session(
                wealthfolio_connect::token_lifecycle::ProfileLoginContext {
                    store: self.secret_store.as_ref(),
                    settings: self.settings.as_ref(),
                    registry: registry.as_ref(),
                    profile_id: id,
                },
                token,
                confirm_rebind,
                &config,
                &cloud_api_base_url().ok_or("Connect unavailable")?,
                cleanup,
            )
            .await?;
        Ok(())
    }

    pub async fn clear_session_with<F, Fut>(&self, after_clear: F) -> Result<bool, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        self.token_lifecycle
            .clear_session_with(self.secret_store.as_ref(), after_clear)
            .await
            .map_err(|err| err.to_string())
    }

    /// Get an authenticated API client that reads a valid access token for
    /// each request.
    ///
    /// # Returns
    ///
    /// Returns `Ok(ConnectApiClient)` if a valid token is found and the client
    /// can be created, or `Err(String)` if no token is configured or an error occurs.
    pub async fn get_api_client(self: &Arc<Self>) -> Result<ConnectApiClient, String> {
        if !is_connect_sync_enabled() {
            return Err("Connect sync feature is disabled in this build.".to_string());
        }

        let cloud_api_base_url = cloud_api_base_url().ok_or_else(|| {
            "Cloud API base URL is unavailable. Connect API operations are disabled.".to_string()
        })?;

        // Report a missing or ended session before any request is made.
        self.get_valid_access_token().await?;

        let token_source: Arc<dyn AccessTokenSource> = self.clone();
        ConnectApiClient::with_token_source(&cloud_api_base_url, token_source)
            .map_err(|e| e.to_string())
    }

    /// Read the verified Connect internal user UUID from the active profile binding,
    /// returning `(Option<profile_id>, Option<internal_user_id>)`.
    pub fn verified_profile_user_id(&self) -> Result<(Option<uuid::Uuid>, Option<String>), String> {
        let binding = self
            .binding
            .read()
            .map_err(|_| "Profile binding unavailable")?
            .clone();
        let Some((registry, profile_id)) = binding else {
            return Ok((None, None));
        };
        let profile = registry.profile(profile_id).map_err(|e| e.to_string())?;
        Ok((
            Some(profile_id),
            profile.connect.map(|connect| connect.user_id),
        ))
    }

    /// Capture an active-profile Connect identity snapshot before an async brokerage
    /// operation so mid-flight profile switches or account rebinds discard responses.
    pub fn capture_profile_binding_snapshot(
        &self,
    ) -> Result<Option<ProfileBindingSnapshot>, String> {
        let binding = self
            .binding
            .read()
            .map_err(|_| "Profile binding unavailable")?
            .clone();
        let Some((registry, profile_id)) = binding else {
            return Ok(None);
        };
        ProfileBindingSnapshot::capture(registry.as_ref(), profile_id).map(Some)
    }

    /// Verify that the active profile remains bound to the exact Connect user captured
    /// before an async brokerage request.
    pub fn assert_profile_binding_unchanged(
        &self,
        snapshot: Option<&ProfileBindingSnapshot>,
    ) -> Result<(), String> {
        let Some(snapshot) = snapshot else {
            return Ok(());
        };
        let binding = self
            .binding
            .read()
            .map_err(|_| "Profile binding unavailable")?
            .clone()
            .ok_or_else(|| "PROFILE_STALE: Profile binding unavailable".to_string())?;
        snapshot.assert_unchanged(binding.0.as_ref())
    }

    /// Resolve the verified internal Wealthfolio Connect user UUID, authenticating first
    /// so adopted legacy profiles lazily establish their `ConnectBinding` before reading it.
    pub async fn require_verified_internal_user_id(
        self: &Arc<Self>,
    ) -> Result<(Option<uuid::Uuid>, String), String> {
        let client = self.get_api_client().await?;
        let (profile_id, user_id) = self.verified_profile_user_id()?;
        if let Some(uid) = user_id {
            return Ok((profile_id, uid));
        }
        let user = client.get_user_info().await.map_err(|e| e.to_string())?;
        Ok((profile_id, user.id))
    }

    /// Resolve a v2-aware brokerage API transport (`Legacy` only while v1 coexistence
    /// is allowed; `Signed` with zero legacy fallback once v2 is active or required),
    /// authenticating first so adopted legacy profiles establish their Connect binding
    /// before capturing the active-profile snapshot.
    pub async fn get_broker_api_transport(
        self: &Arc<Self>,
        allow_silent_upgrade: bool,
    ) -> Result<(ResolvedBrokerTransport, Option<ProfileBindingSnapshot>), String> {
        let client = self.get_api_client().await?;
        let (profile_id, user_id) = self.verified_profile_user_id()?;
        let snapshot = self.capture_profile_binding_snapshot()?;
        let resolved =
            wealthfolio_connect::broker::v2_service::resolve_broker_api_transport_with_reconciliation(
                client,
                self.secret_store.as_ref(),
                user_id.as_deref(),
                profile_id,
                allow_silent_upgrade,
            )
            .await?;
        Ok((resolved, snapshot))
    }
}

#[async_trait::async_trait]
impl AccessTokenSource for ConnectService {
    async fn access_token(&self) -> wealthfolio_core::errors::Result<String> {
        self.get_valid_access_token()
            .await
            .map_err(wealthfolio_core::errors::Error::Unexpected)
    }
}
