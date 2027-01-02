//! Stateful service coordinating encrypted household balance sharing (v1).
//!
//! Security and lifecycle guarantees:
//! - Personal sync root keys never leave this device; only grant-scoped HKDF
//!   share keys are wrapped and sent during partner pairing.
//! - One-time invitation secrets live strictly in memory (`active_pairings`)
//!   for the duration of an active pairing attempt and are never persisted or logged.
//! - Decrypted partner balance snapshots live strictly in memory
//!   (`decrypted_snapshots`), keyed by grant ID, and are cleared immediately on
//!   sign-out, profile switch, revocation, or failed revalidation.
//! - Publisher account selections live in profile-local `HouseholdConfigStore`
//!   (excluded from Device Sync) and map local account IDs to opaque
//!   `shared_account_id` UUIDs.
//! - Removing a previously shared account atomically invalidates the committed
//!   cloud snapshot (`DELETE /snapshot`) before uploading the narrowed set.

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};
use uuid::Uuid;
use wealthfolio_core::{
    accounts::AccountServiceTrait,
    assets::AssetServiceTrait,
    fx::FxServiceTrait,
    portfolio::snapshot::SnapshotServiceTrait,
    quotes::QuoteServiceTrait,
    secrets::{
        household_share_key_id, household_share_pending_key_id, SecretStore,
        HOUSEHOLD_SHARE_KEY_PREFIX, HOUSEHOLD_SHARE_PENDING_KEY_PREFIX, SYNC_IDENTITY_KEY,
    },
};
use wealthfolio_device_sync::{
    compute_household_pairing_receipt, decrypt_household_balance_snapshot,
    derive_household_share_key, encrypt_household_balance_snapshot,
    generate_household_invite_token, parse_household_invite_token, unwrap_household_share_key,
    verify_household_pairing_receipt, wrap_household_share_key, DeviceSyncClient, DeviceSyncError,
    HouseholdPairingContext, HouseholdShareGrantDto, HouseholdSnapshotPayload,
    PublishHouseholdSnapshotRequest, SyncIdentity, HOUSEHOLD_MAX_SHARED_ACCOUNTS,
    HOUSEHOLD_SHARE_REVISION_CONFLICT, HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
};
use zeroize::Zeroizing;

use super::types::{
    publisher_config_key, HouseholdGrantDirection, HouseholdGrantView, HouseholdPairingClaimResult,
    HouseholdPairingPollResult, HouseholdPairingStartResult, HouseholdSharedNetWorthView,
    PublishHouseholdBalancesResult, PublisherAccountConfig, PublisherGrantConfig,
    SharedAccountSelectionInput,
};
use super::valuation::{
    aggregate_shared_net_worth, build_snapshot_payload, convert_snapshot_accounts_for_view,
    is_account_share_eligible, is_timestamp_stale, to_eligible_account_dtos,
    value_eligible_local_accounts,
};

/// Profile-local, non-synced key-value store for publisher selection configs.
#[async_trait]
pub trait HouseholdConfigStore: Send + Sync {
    fn get_config(&self, key: &str) -> Result<Option<String>, String>;
    async fn set_config(&self, key: &str, value: &str) -> Result<(), String>;
    async fn delete_config(&self, key: &str) -> Result<(), String>;
}

/// Runtime dependencies passed into `HouseholdSharingService` operations.
pub struct HouseholdRuntimeDeps<'a> {
    pub cloud_api_url: &'a str,
    pub access_token: &'a str,
    pub base_currency: &'a str,
    pub timezone: &'a str,
    pub secret_store: Arc<dyn SecretStore>,
    pub config_store: &'a dyn HouseholdConfigStore,
    pub account_service: &'a dyn AccountServiceTrait,
    pub snapshot_service: &'a dyn SnapshotServiceTrait,
    pub asset_service: &'a dyn AssetServiceTrait,
    pub quote_service: Arc<dyn QuoteServiceTrait>,
    pub fx_service: &'a dyn FxServiceTrait,
}

#[derive(Clone)]
struct InMemoryPairingSecret {
    grant_id: String,
    invite_secret: Zeroizing<[u8; 32]>,
    is_owner: bool,
}

#[derive(Clone)]
struct CachedDecryptedGrant {
    revision: i64,
    payload: HouseholdSnapshotPayload,
}

#[derive(Default)]
struct HouseholdRuntimeMemory {
    active_pairings: HashMap<String, InMemoryPairingSecret>,
    decrypted_snapshots: HashMap<String, CachedDecryptedGrant>,
    highest_seen_revision: HashMap<String, i64>,
}

/// Per-profile runtime holder for in-memory household sharing state and per-grant locks.
#[derive(Default)]
pub struct HouseholdSharingRuntime {
    memory: RwLock<HouseholdRuntimeMemory>,
    publish_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl HouseholdSharingRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear all in-memory decrypted snapshots, ephemeral pairing secrets, and
    /// monotonic revision caches (called on sign-out, Connect rebind, or profile switch).
    pub async fn clear(&self) {
        let mut mem = self.memory.write().await;
        mem.active_pairings.clear();
        mem.decrypted_snapshots.clear();
        mem.highest_seen_revision.clear();
    }

    /// Drop decrypted snapshot bytes for one grant while keeping the monotonic
    /// `highest_seen_revision` high-water mark intact (prevents rollback bypass
    /// after transient errors, null snapshots, or rollback detection).
    async fn clear_decrypted_snapshot(&self, grant_id: &str) {
        let mut mem = self.memory.write().await;
        mem.decrypted_snapshots.remove(grant_id);
    }

    async fn clear_grant(&self, grant_id: &str) {
        let mut mem = self.memory.write().await;
        mem.decrypted_snapshots.remove(grant_id);
        mem.highest_seen_revision.remove(grant_id);
        mem.active_pairings
            .retain(|_, secret| secret.grant_id != grant_id);
    }

    async fn grant_publish_lock(&self, grant_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.publish_locks.lock().await;
        Arc::clone(
            locks
                .entry(grant_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(()))),
        )
    }
}

fn format_device_sync_error(err: DeviceSyncError) -> String {
    match err {
        DeviceSyncError::Api { code, message, .. } if !code.is_empty() => {
            format!("{code}: {message}")
        }
        other => other.to_string(),
    }
}

fn load_sync_identity(store: &dyn SecretStore) -> Result<Option<SyncIdentity>, String> {
    let Some(raw) = store
        .get_secret(SYNC_IDENTITY_KEY)
        .map_err(|e| format!("SECRET_STORE_UNAVAILABLE: {e}"))?
    else {
        return Ok(None);
    };
    let identity: SyncIdentity =
        serde_json::from_str(&raw).map_err(|_| "Invalid local device identity".to_string())?;
    Ok(Some(identity))
}

fn require_trusted_identity(
    store: &dyn SecretStore,
) -> Result<(String, Zeroizing<String>), String> {
    let identity = load_sync_identity(store)?.ok_or_else(|| {
        "DEVICE_NOT_TRUSTED: Set up device trust on this device before sharing balances."
            .to_string()
    })?;
    let device_id = identity
        .device_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "DEVICE_NOT_TRUSTED: Missing trusted device identity.".to_string())?
        .to_string();
    let root_key = identity
        .root_key
        .map(|k| Zeroizing::new(k.trim().to_string()))
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            "DEVICE_NOT_TRUSTED: This device must finish device trust setup first.".to_string()
        })?;
    Ok((device_id, root_key))
}

fn build_client(cloud_api_url: &str, secret_store: Arc<dyn SecretStore>) -> DeviceSyncClient {
    DeviceSyncClient::new(cloud_api_url).with_secret_store(secret_store)
}

fn load_recipient_share_key(
    store: &dyn SecretStore,
    user_id: &str,
    grant_id: &str,
) -> Result<Option<Zeroizing<[u8; 32]>>, String> {
    let key_id = household_share_key_id(user_id, grant_id)?;
    let Some(raw) = store
        .get_secret(&key_id)
        .map_err(|e| format!("SECRET_STORE_UNAVAILABLE: {e}"))?
    else {
        return Ok(None);
    };
    let decoded = Zeroizing::new(
        BASE64
            .decode(raw.trim())
            .map_err(|_| "Stored household share key is corrupted".to_string())?,
    );
    let arr: [u8; 32] = decoded
        .as_slice()
        .try_into()
        .map_err(|_| "Stored household share key has invalid length".to_string())?;
    Ok(Some(Zeroizing::new(arr)))
}

fn store_secret_key(
    store: &dyn SecretStore,
    key_id: &str,
    share_key: &[u8; 32],
) -> Result<(), String> {
    let encoded = Zeroizing::new(BASE64.encode(share_key));
    store
        .set_secret(key_id, encoded.as_str())
        .map_err(|e| format!("SECRET_STORE_UNAVAILABLE: {e}"))
}

fn promote_pending_recipient_key_if_present(
    store: &dyn SecretStore,
    user_id: &str,
    grant_id: &str,
    session_id: Option<&str>,
) -> Result<Option<Zeroizing<[u8; 32]>>, String> {
    if let Some(active) = load_recipient_share_key(store, user_id, grant_id)? {
        if let Some(sid) = session_id {
            if let Ok(pending_id) = household_share_pending_key_id(user_id, grant_id, sid) {
                let _ = store.delete_secret(&pending_id);
            }
        }
        return Ok(Some(active));
    }

    // Check explicit session_id first, then scan pending keys if listing is supported.
    let mut candidate_pending_ids = Vec::new();
    if let Some(sid) = session_id {
        if let Ok(pending_id) = household_share_pending_key_id(user_id, grant_id, sid) {
            candidate_pending_ids.push(pending_id);
        }
    } else if let Ok(all_keys) = store.list_secrets() {
        let prefix = format!(
            "{HOUSEHOLD_SHARE_PENDING_KEY_PREFIX}{}:{}:",
            user_id.trim().to_ascii_lowercase(),
            grant_id.trim().to_ascii_lowercase()
        );
        for k in all_keys {
            if k.starts_with(&prefix) {
                candidate_pending_ids.push(k);
            }
        }
    }

    for pending_id in candidate_pending_ids {
        if let Ok(Some(raw)) = store.get_secret(&pending_id) {
            if let Ok(decoded) = BASE64.decode(raw.trim()) {
                if let Ok(arr) = <[u8; 32]>::try_from(decoded.as_slice()) {
                    let key = Zeroizing::new(arr);
                    let active_id = household_share_key_id(user_id, grant_id)?;
                    store_secret_key(store, &active_id, &key)?;
                    let _ = store.delete_secret(&pending_id);
                    return Ok(Some(key));
                }
            }
        }
    }
    Ok(None)
}

fn cleanup_revoked_recipient_keys(
    store: &dyn SecretStore,
    user_id: &str,
    active_incoming_grant_ids: &HashSet<&str>,
    live_incoming_grant_ids: &HashSet<&str>,
) {
    let Ok(all_keys) = store.list_secrets() else {
        return;
    };
    let lower_user = user_id.trim().to_ascii_lowercase();
    let active_prefix = format!("{HOUSEHOLD_SHARE_KEY_PREFIX}{lower_user}:");
    let pending_prefix = format!("{HOUSEHOLD_SHARE_PENDING_KEY_PREFIX}{lower_user}:");
    for key in all_keys {
        if let Some(grant_id) = key.strip_prefix(&active_prefix) {
            if !active_incoming_grant_ids.contains(grant_id) {
                let _ = store.delete_secret(&key);
            }
        } else if let Some(rest) = key.strip_prefix(&pending_prefix) {
            let grant_id = rest.split(':').next().unwrap_or_default();
            if !live_incoming_grant_ids.contains(grant_id) {
                let _ = store.delete_secret(&key);
            }
        }
    }
}

fn load_publisher_config(
    config_store: &dyn HouseholdConfigStore,
    grant_id: &str,
) -> Result<Option<PublisherGrantConfig>, String> {
    let key = publisher_config_key(grant_id);
    let Some(raw) = config_store.get_config(&key)? else {
        return Ok(None);
    };
    serde_json::from_str::<PublisherGrantConfig>(&raw)
        .map(Some)
        .map_err(|_| "Corrupted local household sharing configuration".to_string())
}

async fn save_publisher_config(
    config_store: &dyn HouseholdConfigStore,
    config: &PublisherGrantConfig,
) -> Result<(), String> {
    let key = publisher_config_key(&config.grant_id);
    let raw = serde_json::to_string(config)
        .map_err(|e| format!("Failed to serialize publisher config: {e}"))?;
    config_store.set_config(&key, &raw).await
}

fn build_publisher_account_configs(
    existing: Option<&PublisherGrantConfig>,
    selections: &[SharedAccountSelectionInput],
    eligible_ids: &HashSet<String>,
) -> Result<(Vec<PublisherAccountConfig>, bool), String> {
    if selections.len() > HOUSEHOLD_MAX_SHARED_ACCOUNTS {
        return Err(format!(
            "HOUSEHOLD_SHARE_SNAPSHOT_TOO_LARGE: You can share at most {HOUSEHOLD_MAX_SHARED_ACCOUNTS} accounts."
        ));
    }

    let mut seen_local = HashSet::new();
    let mut existing_shared_id_by_local: HashMap<&str, &str> = HashMap::new();
    let mut previous_local_ids: HashSet<&str> = HashSet::new();

    if let Some(cfg) = existing {
        for item in &cfg.accounts {
            existing_shared_id_by_local.insert(&item.local_account_id, &item.shared_account_id);
            previous_local_ids.insert(&item.local_account_id);
        }
    }

    let mut next = Vec::with_capacity(selections.len());
    for sel in selections {
        let local_id = sel.local_account_id.trim();
        if local_id.is_empty() || !eligible_ids.contains(local_id) {
            return Err("Selected account is not eligible for household sharing.".to_string());
        }
        if !seen_local.insert(local_id.to_string()) {
            continue;
        }
        let shared_account_id = existing_shared_id_by_local
            .get(local_id)
            .map(|id| (*id).to_string())
            .unwrap_or_else(|| Uuid::new_v4().hyphenated().to_string());

        next.push(PublisherAccountConfig {
            local_account_id: local_id.to_string(),
            shared_account_id,
            label: sel.label.trim().chars().take(120).collect(),
            ownership: sel.ownership,
        });
    }

    let next_local_ids: HashSet<&str> = next.iter().map(|a| a.local_account_id.as_str()).collect();
    let narrowed = previous_local_ids
        .iter()
        .any(|prev| !next_local_ids.contains(prev));

    Ok((next, narrowed))
}

/// Fetch overview, decrypt committed incoming/outgoing snapshots in memory,
/// convert to viewer's display currency, and compute Shared Net Worth.
pub async fn get_shared_net_worth_view(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
) -> Result<HouseholdSharedNetWorthView, String> {
    let now = Utc::now();
    let identity = load_sync_identity(deps.secret_store.as_ref())?;
    let current_device_id = identity
        .as_ref()
        .and_then(|i| i.device_id.as_deref())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let root_key = identity
        .as_ref()
        .and_then(|i| i.root_key.as_deref())
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| Zeroizing::new(k.to_string()));
    let is_device_trusted = current_device_id.is_some() && root_key.is_some();

    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));
    let overview = client
        .get_household_sharing_overview(deps.access_token, current_device_id.as_deref())
        .await
        .map_err(format_device_sync_error)?;

    // Value local eligible accounts once.
    let local_projections = value_eligible_local_accounts(
        deps.account_service,
        deps.snapshot_service,
        deps.asset_service,
        Arc::clone(&deps.quote_service),
        deps.fx_service,
        deps.base_currency,
        deps.timezone,
        now,
    )
    .await?;
    let eligible_accounts = to_eligible_account_dtos(
        &local_projections,
        &overview.legacy_shared_broker_account_ids,
    );

    // Clean up in-memory caches & local keys for any grants no longer active.
    let active_grant_ids: HashSet<&str> = overview
        .outgoing
        .iter()
        .chain(overview.incoming.iter())
        .filter(|g| g.state == "active")
        .map(|g| g.id.as_str())
        .collect();
    let active_incoming_ids: HashSet<&str> = overview
        .incoming
        .iter()
        .filter(|g| g.state == "active")
        .map(|g| g.id.as_str())
        .collect();
    let live_incoming_ids: HashSet<&str> = overview
        .incoming
        .iter()
        .filter(|g| g.state == "active" || g.state == "pending")
        .map(|g| g.id.as_str())
        .collect();
    {
        let mut mem = runtime.memory.write().await;
        mem.decrypted_snapshots
            .retain(|gid, _| active_grant_ids.contains(gid.as_str()));
        mem.highest_seen_revision
            .retain(|gid, _| active_grant_ids.contains(gid.as_str()));
    }
    cleanup_revoked_recipient_keys(
        deps.secret_store.as_ref(),
        &overview.current_user_id,
        &active_incoming_ids,
        &live_incoming_ids,
    );

    let mut outgoing_views = Vec::with_capacity(overview.outgoing.len());
    let mut incoming_views = Vec::with_capacity(overview.incoming.len());
    let mut all_converted_accounts = Vec::new();

    if overview.enabled && overview.eligible_plan {
        for grant in &overview.outgoing {
            let local_cfg = load_publisher_config(deps.config_store, &grant.id)
                .ok()
                .flatten()
                .filter(|cfg| {
                    current_device_id
                        .as_deref()
                        .is_some_and(|did| cfg.owner_device_id == did)
                });
            let configured_accounts = local_cfg
                .as_ref()
                .map(|c| c.accounts.clone())
                .unwrap_or_default();

            let grant_view = fetch_and_decrypt_grant_view(
                runtime,
                &client,
                deps,
                grant,
                HouseholdGrantDirection::Outgoing,
                current_device_id.as_deref(),
                root_key.as_deref().map(String::as_str),
                configured_accounts,
                now,
            )
            .await;
            all_converted_accounts.extend(grant_view.accounts.clone());
            outgoing_views.push(grant_view);
        }

        for grant in &overview.incoming {
            let grant_view = fetch_and_decrypt_grant_view(
                runtime,
                &client,
                deps,
                grant,
                HouseholdGrantDirection::Incoming,
                current_device_id.as_deref(),
                None,
                Vec::new(),
                now,
            )
            .await;
            all_converted_accounts.extend(grant_view.accounts.clone());
            incoming_views.push(grant_view);
        }
    } else {
        // Feature disabled or plan lapsed: clear any in-memory decrypted snapshots immediately
        // and surface grant metadata only (so user can still inspect / revoke).
        runtime.clear().await;
        for grant in &overview.outgoing {
            outgoing_views.push(grant_view_metadata_only(
                grant,
                HouseholdGrantDirection::Outgoing,
                Vec::new(),
                now,
            ));
        }
        for grant in &overview.incoming {
            incoming_views.push(grant_view_metadata_only(
                grant,
                HouseholdGrantDirection::Incoming,
                Vec::new(),
                now,
            ));
        }
    }

    let subtotals = aggregate_shared_net_worth(&all_converted_accounts);

    Ok(HouseholdSharedNetWorthView {
        enabled: overview.enabled,
        eligible_plan: overview.eligible_plan,
        household_id: overview.household_id,
        current_user_id: overview.current_user_id,
        current_device_id,
        is_device_trusted,
        display_currency: deps.base_currency.to_string(),
        total_shared_net_worth: subtotals.total_shared_net_worth,
        own_shared_subtotal: subtotals.own_shared_subtotal,
        partner_shared_subtotal: subtotals.partner_shared_subtotal,
        joint_shared_subtotal: subtotals.joint_shared_subtotal,
        has_partial_values: subtotals.has_partial_values,
        has_missing_fx: subtotals.has_missing_fx,
        members: overview.members,
        outgoing_grants: outgoing_views,
        incoming_grants: incoming_views,
        eligible_accounts,
    })
}

fn grant_view_metadata_only(
    grant: &HouseholdShareGrantDto,
    direction: HouseholdGrantDirection,
    configured_accounts: Vec<PublisherAccountConfig>,
    now: DateTime<Utc>,
) -> HouseholdGrantView {
    let (peer_user_id, peer_name, peer_email) = match direction {
        HouseholdGrantDirection::Outgoing => (
            grant.recipient_user_id.clone(),
            grant.recipient_name.clone(),
            grant.recipient_email.clone(),
        ),
        HouseholdGrantDirection::Incoming => (
            grant.owner_user_id.clone(),
            grant.owner_name.clone(),
            grant.owner_email.clone(),
        ),
    };
    let is_stale = is_timestamp_stale(grant.last_published_at.as_deref(), now);
    HouseholdGrantView {
        grant_id: grant.id.clone(),
        direction,
        state: grant.state.clone(),
        peer_user_id,
        peer_name,
        peer_email,
        is_current_device_bound: grant.is_current_device_bound,
        current_revision: grant.current_revision,
        has_snapshot: grant.has_snapshot,
        last_published_at: grant.last_published_at.clone(),
        is_stale,
        awaiting_first_publish: grant.state == "active" && !grant.has_snapshot,
        missing_key: false,
        decryption_error: None,
        configured_accounts,
        accounts: Vec::new(),
        pairing_session_id: grant.pairing.as_ref().map(|p| p.session_id.clone()),
        pairing_status: grant.pairing.as_ref().map(|p| p.status.clone()),
        pairing_expires_at: grant.pairing.as_ref().map(|p| p.expires_at.clone()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_and_decrypt_grant_view(
    runtime: &HouseholdSharingRuntime,
    client: &DeviceSyncClient,
    deps: &HouseholdRuntimeDeps<'_>,
    grant: &HouseholdShareGrantDto,
    direction: HouseholdGrantDirection,
    current_device_id: Option<&str>,
    owner_root_key: Option<&str>,
    configured_accounts: Vec<PublisherAccountConfig>,
    now: DateTime<Utc>,
) -> HouseholdGrantView {
    let mut view = grant_view_metadata_only(grant, direction, configured_accounts, now);

    if grant.state != "active" || !grant.is_current_device_bound {
        return view;
    }
    let Some(device_id) = current_device_id else {
        return view;
    };

    // Resolve share key before fetching snapshot so missing key is surfaced cleanly.
    let share_key = match direction {
        HouseholdGrantDirection::Outgoing => {
            let Some(rk) = owner_root_key else {
                view.missing_key = true;
                return view;
            };
            match derive_household_share_key(
                rk,
                &grant.team_id,
                &grant.owner_user_id,
                &grant.recipient_user_id,
                &grant.id,
            ) {
                Ok(key) => key,
                Err(err) => {
                    view.decryption_error = Some(err);
                    return view;
                }
            }
        }
        HouseholdGrantDirection::Incoming => {
            match promote_pending_recipient_key_if_present(
                deps.secret_store.as_ref(),
                &grant.recipient_user_id,
                &grant.id,
                grant.pairing.as_ref().map(|p| p.session_id.as_str()),
            ) {
                Ok(Some(key)) => key,
                Ok(None) => {
                    view.missing_key = true;
                    return view;
                }
                Err(err) => {
                    view.decryption_error = Some(err);
                    return view;
                }
            }
        }
    };

    if !grant.has_snapshot {
        // Still advance high-water mark to grant.current_revision (e.g. after DELETE /snapshot).
        let mut mem = runtime.memory.write().await;
        mem.decrypted_snapshots.remove(&grant.id);
        let next_high = mem
            .highest_seen_revision
            .get(&grant.id)
            .copied()
            .map_or(grant.current_revision, |p| p.max(grant.current_revision));
        mem.highest_seen_revision
            .insert(grant.id.clone(), next_high);
        view.awaiting_first_publish = true;
        return view;
    }

    let envelope = match client
        .get_household_snapshot(deps.access_token, device_id, &grant.id)
        .await
    {
        Ok(env) => env,
        Err(err) => {
            runtime.clear_decrypted_snapshot(&grant.id).await;
            view.decryption_error = Some(format_device_sync_error(err));
            return view;
        }
    };

    // Always advance the monotonic high-water mark to the observed server revision
    // and never erase it on errors, null snapshots, or rollback detection.
    let prior_highest = {
        let mut mem = runtime.memory.write().await;
        let prior = mem.highest_seen_revision.get(&grant.id).copied();
        if let Some(prev) = prior {
            if envelope.current_revision < prev {
                mem.decrypted_snapshots.remove(&grant.id);
                view.decryption_error = Some(
                    "Snapshot revision rollback detected; cleared cached balances.".to_string(),
                );
                return view;
            }
        }
        let next_high = prior.map_or(envelope.current_revision, |p| {
            p.max(envelope.current_revision)
        });
        mem.highest_seen_revision
            .insert(grant.id.clone(), next_high);
        prior
    };

    let Some(snapshot_dto) = envelope.snapshot else {
        runtime.clear_decrypted_snapshot(&grant.id).await;
        view.has_snapshot = false;
        view.awaiting_first_publish = true;
        return view;
    };

    if snapshot_dto.revision != envelope.current_revision
        || prior_highest.is_some_and(|highest| snapshot_dto.revision < highest)
    {
        runtime.clear_decrypted_snapshot(&grant.id).await;
        view.decryption_error =
            Some("Snapshot revision rollback detected; cleared cached balances.".to_string());
        return view;
    }

    // Serve in-memory cached decryption when revision matches the verified high-water mark.
    {
        let mem = runtime.memory.read().await;
        if let Some(cached) = mem.decrypted_snapshots.get(&grant.id) {
            if cached.revision == snapshot_dto.revision {
                let is_stale = is_timestamp_stale(Some(snapshot_dto.published_at.as_str()), now);
                view.is_stale = is_stale;
                view.last_published_at = Some(snapshot_dto.published_at.clone());
                view.accounts = convert_snapshot_accounts_for_view(
                    &grant.id,
                    direction,
                    &grant.owner_user_id,
                    grant.owner_name.as_deref(),
                    &cached.payload,
                    deps.base_currency,
                    deps.fx_service,
                    is_stale,
                );
                return view;
            }
        }
    }

    let ciphertext = match BASE64.decode(snapshot_dto.ciphertext_base64.trim()) {
        Ok(bytes) => bytes,
        Err(_) => {
            runtime.clear_decrypted_snapshot(&grant.id).await;
            view.decryption_error = Some("Invalid snapshot encoding.".to_string());
            return view;
        }
    };

    let payload = match decrypt_household_balance_snapshot(
        &share_key,
        &envelope.team_id,
        &envelope.grant_id,
        &envelope.owner_user_id,
        &envelope.recipient_user_id,
        snapshot_dto.revision,
        &ciphertext,
        Some(&snapshot_dto.ciphertext_digest),
    ) {
        Ok(payload) => payload,
        Err(err) => {
            runtime.clear_decrypted_snapshot(&grant.id).await;
            view.decryption_error = Some(err);
            return view;
        }
    };

    // Update in-memory cache only (never touches SQLite).
    {
        let mut mem = runtime.memory.write().await;
        mem.highest_seen_revision
            .insert(grant.id.clone(), snapshot_dto.revision);
        mem.decrypted_snapshots.insert(
            grant.id.clone(),
            CachedDecryptedGrant {
                revision: snapshot_dto.revision,
                payload: payload.clone(),
            },
        );
    }

    let is_stale = is_timestamp_stale(Some(snapshot_dto.published_at.as_str()), now);
    view.is_stale = is_stale;
    view.last_published_at = Some(snapshot_dto.published_at);
    view.accounts = convert_snapshot_accounts_for_view(
        &grant.id,
        direction,
        &grant.owner_user_id,
        grant.owner_name.as_deref(),
        &payload,
        deps.base_currency,
        deps.fx_service,
        is_stale,
    );
    view
}

/// Start outgoing partner pairing: creates a pending grant & pairing session on Cloud,
/// generates a local one-time invite token (never sent to Cloud), and stores the initial
/// account selection locally so the first snapshot publishes automatically upon activation.
pub async fn start_partner_pairing(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
    recipient_user_id: &str,
    selected_accounts: &[SharedAccountSelectionInput],
) -> Result<HouseholdPairingStartResult, String> {
    let (device_id, _root_key) = require_trusted_identity(deps.secret_store.as_ref())?;

    // Validate selected accounts before creating the pairing session.
    let all_accounts = deps
        .account_service
        .get_active_non_archived_accounts()
        .map_err(|e| format!("Failed to load accounts: {e}"))?;
    let eligible_ids: HashSet<String> = all_accounts
        .into_iter()
        .filter(is_account_share_eligible)
        .map(|a| a.id)
        .collect();
    let (account_configs, _) =
        build_publisher_account_configs(None, selected_accounts, &eligible_ids)?;

    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));
    let created = client
        .create_household_pairing(deps.access_token, &device_id, recipient_user_id.trim())
        .await
        .map_err(format_device_sync_error)?;

    let (invite_token, invite_secret) = generate_household_invite_token(&created.session_id)?;

    // Save initial publisher selection locally for this pending grant.
    let publisher_cfg = PublisherGrantConfig {
        grant_id: created.grant_id.clone(),
        owner_device_id: created.owner_device_id.clone(),
        team_id: created.team_id.clone(),
        owner_user_id: created.owner_user_id.clone(),
        recipient_user_id: created.recipient_user_id.clone(),
        accounts: account_configs,
        pending_invalidation: false,
        last_published_revision: 0,
    };
    save_publisher_config(deps.config_store, &publisher_cfg).await?;

    {
        let mut mem = runtime.memory.write().await;
        mem.active_pairings.insert(
            created.session_id.clone(),
            InMemoryPairingSecret {
                grant_id: created.grant_id.clone(),
                invite_secret,
                is_owner: true,
            },
        );
    }

    Ok(HouseholdPairingStartResult {
        grant_id: created.grant_id,
        session_id: created.session_id,
        invite_token,
        expires_at: created.expires_at,
        recipient_name: created.recipient_name,
        recipient_email: created.recipient_email,
    })
}

/// Recipient claims an out-of-band pairing invite code on their trusted device.
/// Only `session_id` is sent to Cloud; `invite_secret` stays strictly in memory.
pub async fn claim_partner_pairing(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
    invite_token_raw: &str,
) -> Result<HouseholdPairingClaimResult, String> {
    let (device_id, _root_key) = require_trusted_identity(deps.secret_store.as_ref())?;
    let parsed = parse_household_invite_token(invite_token_raw)?;

    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));
    let claimed = client
        .claim_household_pairing(deps.access_token, &device_id, &parsed.session_id)
        .await
        .map_err(format_device_sync_error)?;

    {
        let mut mem = runtime.memory.write().await;
        mem.active_pairings.insert(
            claimed.session_id.clone(),
            InMemoryPairingSecret {
                grant_id: claimed.grant_id.clone(),
                invite_secret: parsed.invite_secret,
                is_owner: false,
            },
        );
    }

    Ok(HouseholdPairingClaimResult {
        grant_id: claimed.grant_id,
        session_id: claimed.session_id,
        owner_user_id: claimed.owner_user_id,
        owner_name: claimed.owner_name,
        owner_email: claimed.owner_email,
        status: claimed.status,
        expires_at: claimed.expires_at,
    })
}

/// Poll and advance an in-progress partner pairing session for either the owner
/// or the recipient.
pub async fn poll_partner_pairing(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
    session_id: &str,
) -> Result<HouseholdPairingPollResult, String> {
    let (device_id, root_key) = require_trusted_identity(deps.secret_store.as_ref())?;
    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));

    let status_resp = client
        .get_household_pairing_status(deps.access_token, &device_id, session_id.trim())
        .await
        .map_err(format_device_sync_error)?;

    let pairing_secret = {
        let mem = runtime.memory.read().await;
        mem.active_pairings.get(&status_resp.session_id).cloned()
    };

    let mut current_status = status_resp.status.clone();
    let mut current_grant_state = status_resp.grant_state.clone();
    let mut activated = current_grant_state == "active" || current_status == "completed";

    // Terminal failure states: clean up ephemeral pairing secret and any pending key.
    if matches!(current_status.as_str(), "cancelled" | "expired")
        || current_grant_state == "revoked"
    {
        if let Some(secret) = &pairing_secret {
            if !secret.is_owner {
                if let Ok(pending_id) = household_share_pending_key_id(
                    &status_resp.recipient_user_id,
                    &status_resp.grant_id,
                    &status_resp.session_id,
                ) {
                    let _ = deps.secret_store.delete_secret(&pending_id);
                }
            }
        }
        let mut mem = runtime.memory.write().await;
        mem.active_pairings.remove(&status_resp.session_id);
        return Ok(HouseholdPairingPollResult {
            grant_id: status_resp.grant_id,
            session_id: status_resp.session_id,
            status: current_status,
            grant_state: current_grant_state,
            activated: false,
            peer_name: status_resp.peer_name,
            peer_email: status_resp.peer_email,
            peer_device_name: status_resp.peer_device_name,
            peer_device_platform: status_resp.peer_device_platform,
            expires_at: status_resp.expires_at,
        });
    }

    if let Some(secret) = pairing_secret {
        if secret.is_owner {
            if let Some(recipient_device_id) = status_resp.recipient_device_id.as_deref() {
                let ctx = HouseholdPairingContext {
                    team_id: &status_resp.team_id,
                    share_id: &status_resp.grant_id,
                    session_id: &status_resp.session_id,
                    owner_user_id: &status_resp.owner_user_id,
                    recipient_user_id: &status_resp.recipient_user_id,
                    owner_device_id: &status_resp.owner_device_id,
                    recipient_device_id,
                };
                let share_key = derive_household_share_key(
                    root_key.as_str(),
                    &status_resp.team_id,
                    &status_resp.owner_user_id,
                    &status_resp.recipient_user_id,
                    &status_resp.grant_id,
                )?;

                if current_status == "claimed" {
                    let wrapped =
                        wrap_household_share_key(&secret.invite_secret, &ctx, &share_key)?;
                    let wrapped_b64 = BASE64.encode(wrapped);
                    let resp = client
                        .send_household_wrapped_key(
                            deps.access_token,
                            &device_id,
                            &status_resp.session_id,
                            &wrapped_b64,
                        )
                        .await
                        .map_err(format_device_sync_error)?;
                    current_status = resp.status;
                } else if current_status == "receipt_sent" {
                    let receipt_b64 = status_resp
                        .recipient_receipt_base64
                        .as_deref()
                        .ok_or_else(|| "Missing recipient pairing receipt".to_string())?;
                    let receipt_bytes = BASE64
                        .decode(receipt_b64.trim())
                        .map_err(|_| "Invalid recipient receipt encoding".to_string())?;
                    let valid = verify_household_pairing_receipt(
                        &secret.invite_secret,
                        &ctx,
                        &share_key,
                        &receipt_bytes,
                    )?;
                    if !valid {
                        return Err(
                            "Partner pairing receipt verification failed. Cancel and start a new link."
                                .to_string(),
                        );
                    }
                    let act = client
                        .activate_household_grant(
                            deps.access_token,
                            &device_id,
                            &status_resp.session_id,
                        )
                        .await
                        .map_err(format_device_sync_error)?;
                    current_status = "completed".to_string();
                    current_grant_state = act.state;
                    activated = true;

                    {
                        let mut mem = runtime.memory.write().await;
                        mem.active_pairings.remove(&status_resp.session_id);
                    }

                    // Publish the initial encrypted balance snapshot immediately if configured.
                    if let Ok(Some(cfg)) =
                        load_publisher_config(deps.config_store, &status_resp.grant_id)
                    {
                        if !cfg.accounts.is_empty() {
                            let _ = publish_grant_snapshot_internal(
                                runtime,
                                &client,
                                deps,
                                &device_id,
                                root_key.as_str(),
                                &status_resp.grant_id,
                                act.current_revision,
                            )
                            .await;
                        }
                    }
                }
            }
        } else {
            // Recipient side
            if current_status == "key_sent" {
                let wrapped_b64 = status_resp
                    .wrapped_share_key_base64
                    .as_deref()
                    .ok_or_else(|| "Missing wrapped share key".to_string())?;
                let wrapped_bytes = BASE64
                    .decode(wrapped_b64.trim())
                    .map_err(|_| "Invalid wrapped share key encoding".to_string())?;
                let recipient_device_id = status_resp
                    .recipient_device_id
                    .as_deref()
                    .unwrap_or(&device_id);
                let ctx = HouseholdPairingContext {
                    team_id: &status_resp.team_id,
                    share_id: &status_resp.grant_id,
                    session_id: &status_resp.session_id,
                    owner_user_id: &status_resp.owner_user_id,
                    recipient_user_id: &status_resp.recipient_user_id,
                    owner_device_id: &status_resp.owner_device_id,
                    recipient_device_id,
                };
                let share_key =
                    unwrap_household_share_key(&secret.invite_secret, &ctx, &wrapped_bytes)?;
                let pending_id = household_share_pending_key_id(
                    &status_resp.recipient_user_id,
                    &status_resp.grant_id,
                    &status_resp.session_id,
                )?;
                store_secret_key(deps.secret_store.as_ref(), &pending_id, &share_key)?;

                let receipt =
                    compute_household_pairing_receipt(&secret.invite_secret, &ctx, &share_key)?;
                let receipt_b64 = BASE64.encode(receipt);
                let resp = client
                    .submit_household_pairing_receipt(
                        deps.access_token,
                        &device_id,
                        &status_resp.session_id,
                        &receipt_b64,
                    )
                    .await
                    .map_err(format_device_sync_error)?;
                current_status = resp.status;
            } else if activated {
                let _ = promote_pending_recipient_key_if_present(
                    deps.secret_store.as_ref(),
                    &status_resp.recipient_user_id,
                    &status_resp.grant_id,
                    Some(&status_resp.session_id),
                )?;
                let mut mem = runtime.memory.write().await;
                mem.active_pairings.remove(&status_resp.session_id);
            }
        }
    } else if activated {
        // Fallback promotion in case the recipient reloaded the page right as activation finished.
        let _ = promote_pending_recipient_key_if_present(
            deps.secret_store.as_ref(),
            &status_resp.recipient_user_id,
            &status_resp.grant_id,
            Some(&status_resp.session_id),
        );
    }

    Ok(HouseholdPairingPollResult {
        grant_id: status_resp.grant_id,
        session_id: status_resp.session_id,
        status: current_status,
        grant_state: current_grant_state,
        activated,
        peer_name: status_resp.peer_name,
        peer_email: status_resp.peer_email,
        peer_device_name: status_resp.peer_device_name,
        peer_device_platform: status_resp.peer_device_platform,
        expires_at: status_resp.expires_at,
    })
}

/// Update the publisher's selected accounts for an active outgoing grant and publish immediately.
/// When any previously shared account is removed, the committed cloud snapshot is atomically
/// invalidated before the narrowed snapshot is uploaded.
pub async fn update_shared_accounts(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
    grant_id: &str,
    selected_accounts: &[SharedAccountSelectionInput],
) -> Result<PublishHouseholdBalancesResult, String> {
    let (device_id, root_key) = require_trusted_identity(deps.secret_store.as_ref())?;
    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));

    let overview = client
        .get_household_sharing_overview(deps.access_token, Some(&device_id))
        .await
        .map_err(format_device_sync_error)?;
    let grant = overview
        .outgoing
        .iter()
        .find(|g| g.id == grant_id && g.state == "active" && g.is_current_device_bound)
        .ok_or_else(|| {
            "HOUSEHOLD_SHARE_NOT_ACTIVE: Active outgoing share not found for this device."
                .to_string()
        })?;

    let all_accounts = deps
        .account_service
        .get_active_non_archived_accounts()
        .map_err(|e| format!("Failed to load accounts: {e}"))?;
    let eligible_ids: HashSet<String> = all_accounts
        .into_iter()
        .filter(is_account_share_eligible)
        .map(|a| a.id)
        .collect();

    let existing_cfg = load_publisher_config(deps.config_store, grant_id)?;
    let (next_accounts, narrowed) =
        build_publisher_account_configs(existing_cfg.as_ref(), selected_accounts, &eligible_ids)?;

    let updated_cfg = PublisherGrantConfig {
        grant_id: grant.id.clone(),
        owner_device_id: device_id.clone(),
        team_id: grant.team_id.clone(),
        owner_user_id: grant.owner_user_id.clone(),
        recipient_user_id: grant.recipient_user_id.clone(),
        accounts: next_accounts,
        pending_invalidation: narrowed
            || existing_cfg
                .as_ref()
                .is_some_and(|c| c.pending_invalidation),
        last_published_revision: existing_cfg
            .as_ref()
            .map_or(grant.current_revision, |c| c.last_published_revision),
    };
    save_publisher_config(deps.config_store, &updated_cfg).await?;

    publish_grant_snapshot_internal(
        runtime,
        &client,
        deps,
        &device_id,
        root_key.as_str(),
        &grant.id,
        grant.current_revision,
    )
    .await
}

/// Re-value and publish fresh encrypted balance snapshots for all active outgoing grants
/// bound to this device.
pub async fn publish_all_outgoing_balances(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
) -> Result<Vec<PublishHouseholdBalancesResult>, String> {
    let (device_id, root_key) = require_trusted_identity(deps.secret_store.as_ref())?;
    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));
    let overview = client
        .get_household_sharing_overview(deps.access_token, Some(&device_id))
        .await
        .map_err(format_device_sync_error)?;

    if !overview.enabled || !overview.eligible_plan {
        return Ok(Vec::new());
    }

    let mut results = Vec::new();
    for grant in &overview.outgoing {
        if grant.state != "active" || !grant.is_current_device_bound {
            continue;
        }
        let Some(cfg) = load_publisher_config(deps.config_store, &grant.id)? else {
            continue;
        };
        if cfg.owner_device_id != device_id {
            continue;
        }
        let published = publish_grant_snapshot_internal(
            runtime,
            &client,
            deps,
            &device_id,
            root_key.as_str(),
            &grant.id,
            grant.current_revision,
        )
        .await?;
        results.push(published);
    }

    Ok(results)
}

async fn publish_grant_snapshot_internal(
    runtime: &HouseholdSharingRuntime,
    client: &DeviceSyncClient,
    deps: &HouseholdRuntimeDeps<'_>,
    device_id: &str,
    root_key: &str,
    grant_id: &str,
    initial_expected_revision: i64,
) -> Result<PublishHouseholdBalancesResult, String> {
    let lock = runtime.grant_publish_lock(grant_id).await;
    let _guard = lock.lock().await;

    let mut cfg = load_publisher_config(deps.config_store, grant_id)?
        .ok_or_else(|| "No local account selection configured for this share.".to_string())?;
    if cfg.owner_device_id != device_id {
        return Err("This device is not the bound publisher for this share.".to_string());
    }

    let share_key = derive_household_share_key(
        root_key,
        &cfg.team_id,
        &cfg.owner_user_id,
        &cfg.recipient_user_id,
        &cfg.grant_id,
    )?;

    let mut expected_revision = initial_expected_revision;

    // Attempt at most 2 rounds so a single CAS conflict reloads revision cleanly.
    for attempt in 0..2 {
        if cfg.pending_invalidation {
            match client
                .invalidate_household_snapshot(
                    deps.access_token,
                    device_id,
                    grant_id,
                    expected_revision,
                )
                .await
            {
                Ok(inv) => {
                    expected_revision = inv.revision;
                    cfg.pending_invalidation = false;
                    cfg.last_published_revision = inv.revision;
                    save_publisher_config(deps.config_store, &cfg).await?;
                }
                Err(DeviceSyncError::Api { ref code, .. })
                    if code == HOUSEHOLD_SHARE_REVISION_CONFLICT && attempt == 0 =>
                {
                    let fresh = client
                        .get_household_snapshot(deps.access_token, device_id, grant_id)
                        .await
                        .map_err(format_device_sync_error)?;
                    expected_revision = fresh.current_revision;
                    continue;
                }
                Err(err) => return Err(format_device_sync_error(err)),
            }
        }

        let now = Utc::now();
        let projections = value_eligible_local_accounts(
            deps.account_service,
            deps.snapshot_service,
            deps.asset_service,
            Arc::clone(&deps.quote_service),
            deps.fx_service,
            deps.base_currency,
            deps.timezone,
            now,
        )
        .await?;
        let payload = build_snapshot_payload(&cfg.accounts, &projections, now)?;
        let next_revision = expected_revision + 1;
        let (ciphertext, digest) = encrypt_household_balance_snapshot(
            &share_key,
            &cfg.team_id,
            &cfg.grant_id,
            &cfg.owner_user_id,
            &cfg.recipient_user_id,
            next_revision,
            &payload,
        )?;

        let request = PublishHouseholdSnapshotRequest {
            expected_revision,
            request_id: Uuid::new_v4().hyphenated().to_string(),
            format_version: HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
            ciphertext_base64: BASE64.encode(&ciphertext),
            ciphertext_digest: digest,
        };

        match client
            .publish_household_snapshot(deps.access_token, device_id, grant_id, &request)
            .await
        {
            Ok(resp) => {
                cfg.last_published_revision = resp.revision;
                save_publisher_config(deps.config_store, &cfg).await?;
                {
                    let mut mem = runtime.memory.write().await;
                    mem.highest_seen_revision
                        .insert(grant_id.to_string(), resp.revision);
                    mem.decrypted_snapshots.insert(
                        grant_id.to_string(),
                        CachedDecryptedGrant {
                            revision: resp.revision,
                            payload: payload.clone(),
                        },
                    );
                }
                return Ok(PublishHouseholdBalancesResult {
                    grant_id: resp.grant_id,
                    revision: resp.revision,
                    published_at: resp.published_at,
                    account_count: payload.accounts.len(),
                });
            }
            Err(DeviceSyncError::Api { ref code, .. })
                if code == HOUSEHOLD_SHARE_REVISION_CONFLICT && attempt == 0 =>
            {
                let fresh = client
                    .get_household_snapshot(deps.access_token, device_id, grant_id)
                    .await
                    .map_err(format_device_sync_error)?;
                expected_revision = fresh.current_revision;
                continue;
            }
            Err(err) => return Err(format_device_sync_error(err)),
        }
    }

    Err(
        "HOUSEHOLD_SHARE_REVISION_CONFLICT: Household balances were updated elsewhere. Please try again."
            .to_string(),
    )
}

/// Revoke an outgoing or incoming grant from any authenticated session (works even if
/// the household plan lapsed or the bound device is untrusted/lost).
pub async fn revoke_grant(
    runtime: &HouseholdSharingRuntime,
    deps: &HouseholdRuntimeDeps<'_>,
    grant_id: &str,
    reason: Option<&str>,
) -> Result<(), String> {
    let identity = load_sync_identity(deps.secret_store.as_ref())
        .ok()
        .flatten();
    let device_id = identity
        .as_ref()
        .and_then(|i| i.device_id.as_deref())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);

    let client = build_client(deps.cloud_api_url, Arc::clone(&deps.secret_store));
    let _ = client
        .revoke_household_grant(
            deps.access_token,
            device_id.as_deref(),
            grant_id.trim(),
            reason,
        )
        .await
        .map_err(format_device_sync_error)?;

    // Clean up local publisher config, recipient secret keys, and in-memory cache.
    let _ = deps
        .config_store
        .delete_config(&publisher_config_key(grant_id))
        .await;
    if let Ok(all_keys) = deps.secret_store.list_secrets() {
        let lower_grant = grant_id.trim().to_ascii_lowercase();
        for key in all_keys {
            if (key.starts_with(HOUSEHOLD_SHARE_KEY_PREFIX)
                || key.starts_with(HOUSEHOLD_SHARE_PENDING_KEY_PREFIX))
                && key.contains(&lower_grant)
            {
                let _ = deps.secret_store.delete_secret(&key);
            }
        }
    }
    runtime.clear_grant(grant_id).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wealthfolio_device_sync::SharedAccountOwnership;

    #[test]
    fn build_publisher_account_configs_preserves_shared_ids_and_detects_narrowing() {
        let eligible: HashSet<String> = ["acc-1", "acc-2", "acc-3"]
            .into_iter()
            .map(String::from)
            .collect();

        let (initial, narrowed) = build_publisher_account_configs(
            None,
            &[
                SharedAccountSelectionInput {
                    local_account_id: "acc-1".into(),
                    label: "Checking".into(),
                    ownership: SharedAccountOwnership::Owner,
                },
                SharedAccountSelectionInput {
                    local_account_id: "acc-2".into(),
                    label: "Joint Savings".into(),
                    ownership: SharedAccountOwnership::Joint,
                },
            ],
            &eligible,
        )
        .unwrap();
        assert!(!narrowed);
        assert_eq!(initial.len(), 2);
        let acc1_shared_id = initial[0].shared_account_id.clone();

        let existing = PublisherGrantConfig {
            grant_id: "g1".into(),
            owner_device_id: "d1".into(),
            team_id: "t1".into(),
            owner_user_id: "u1".into(),
            recipient_user_id: "u2".into(),
            accounts: initial,
            pending_invalidation: false,
            last_published_revision: 1,
        };

        // Removing acc-2 and adding acc-3 sets narrowed = true and preserves acc-1's shared_account_id.
        let (updated, narrowed2) = build_publisher_account_configs(
            Some(&existing),
            &[
                SharedAccountSelectionInput {
                    local_account_id: "acc-1".into(),
                    label: "Main Checking".into(),
                    ownership: SharedAccountOwnership::Owner,
                },
                SharedAccountSelectionInput {
                    local_account_id: "acc-3".into(),
                    label: "Brokerage".into(),
                    ownership: SharedAccountOwnership::Owner,
                },
            ],
            &eligible,
        )
        .unwrap();
        assert!(narrowed2);
        assert_eq!(updated.len(), 2);
        assert_eq!(updated[0].shared_account_id, acc1_shared_id);
        assert_ne!(updated[1].shared_account_id, acc1_shared_id);

        // Ineligible account is rejected.
        assert!(build_publisher_account_configs(
            Some(&existing),
            &[SharedAccountSelectionInput {
                local_account_id: "legacy-partner-acc".into(),
                label: "Nope".into(),
                ownership: SharedAccountOwnership::Owner,
            }],
            &eligible,
        )
        .is_err());
    }

    #[tokio::test]
    async fn runtime_clear_wipes_in_memory_snapshots_and_pairing_secrets() {
        let rt = HouseholdSharingRuntime::new();
        {
            let mut mem = rt.memory.write().await;
            mem.active_pairings.insert(
                "sess-1".into(),
                InMemoryPairingSecret {
                    grant_id: "grant-1".into(),
                    invite_secret: Zeroizing::new([9u8; 32]),
                    is_owner: true,
                },
            );
            mem.highest_seen_revision.insert("grant-1".into(), 3);
            mem.decrypted_snapshots.insert(
                "grant-1".into(),
                CachedDecryptedGrant {
                    revision: 3,
                    payload: HouseholdSnapshotPayload {
                        format_version: 1,
                        published_at: "2027-01-02T00:00:00Z".into(),
                        accounts: vec![],
                    },
                },
            );
        }

        rt.clear().await;
        let mem = rt.memory.read().await;
        assert!(mem.active_pairings.is_empty());
        assert!(mem.decrypted_snapshots.is_empty());
        assert!(mem.highest_seen_revision.is_empty());
    }

    #[tokio::test]
    async fn clear_decrypted_snapshot_preserves_monotonic_high_water_mark() {
        let rt = HouseholdSharingRuntime::new();
        {
            let mut mem = rt.memory.write().await;
            mem.highest_seen_revision.insert("grant-1".into(), 5);
            mem.decrypted_snapshots.insert(
                "grant-1".into(),
                CachedDecryptedGrant {
                    revision: 5,
                    payload: HouseholdSnapshotPayload {
                        format_version: 1,
                        published_at: "2027-01-02T00:00:00Z".into(),
                        accounts: vec![],
                    },
                },
            );
        }

        rt.clear_decrypted_snapshot("grant-1").await;
        let mem = rt.memory.read().await;
        assert!(!mem.decrypted_snapshots.contains_key("grant-1"));
        assert_eq!(mem.highest_seen_revision.get("grant-1").copied(), Some(5));
    }

    #[test]
    fn cleanup_revoked_recipient_keys_prunes_revoked_active_and_orphaned_pending_keys() {
        #[derive(Default)]
        struct MemStore(std::sync::Mutex<HashMap<String, String>>);
        impl SecretStore for MemStore {
            fn list_secrets(&self) -> wealthfolio_core::Result<Vec<String>> {
                Ok(self.0.lock().unwrap().keys().cloned().collect())
            }
            fn get_secret(&self, k: &str) -> wealthfolio_core::Result<Option<String>> {
                Ok(self.0.lock().unwrap().get(k).cloned())
            }
            fn set_secret(&self, k: &str, v: &str) -> wealthfolio_core::Result<()> {
                self.0.lock().unwrap().insert(k.to_string(), v.to_string());
                Ok(())
            }
            fn delete_secret(&self, k: &str) -> wealthfolio_core::Result<()> {
                self.0.lock().unwrap().remove(k);
                Ok(())
            }
        }

        let user = "11111111-1111-4111-8111-111111111111";
        let active_grant = "22222222-2222-4222-8222-222222222222";
        let revoked_grant = "33333333-3333-4333-8333-333333333333";
        let pending_grant = "44444444-4444-4444-8444-444444444444";
        let expired_grant = "55555555-5555-4555-8555-555555555555";
        let session = "66666666-6666-4666-8666-666666666666";

        let store = MemStore::default();
        store
            .set_secret(&household_share_key_id(user, active_grant).unwrap(), "a")
            .unwrap();
        store
            .set_secret(&household_share_key_id(user, revoked_grant).unwrap(), "b")
            .unwrap();
        store
            .set_secret(
                &household_share_pending_key_id(user, pending_grant, session).unwrap(),
                "c",
            )
            .unwrap();
        store
            .set_secret(
                &household_share_pending_key_id(user, expired_grant, session).unwrap(),
                "d",
            )
            .unwrap();

        let active_set: HashSet<&str> = [active_grant].into_iter().collect();
        let live_set: HashSet<&str> = [active_grant, pending_grant].into_iter().collect();
        cleanup_revoked_recipient_keys(&store, user, &active_set, &live_set);

        assert!(store
            .get_secret(&household_share_key_id(user, active_grant).unwrap())
            .unwrap()
            .is_some());
        assert!(store
            .get_secret(&household_share_key_id(user, revoked_grant).unwrap())
            .unwrap()
            .is_none());
        assert!(store
            .get_secret(&household_share_pending_key_id(user, pending_grant, session).unwrap())
            .unwrap()
            .is_some());
        assert!(store
            .get_secret(&household_share_pending_key_id(user, expired_grant, session).unwrap())
            .unwrap()
            .is_none());
    }
}
