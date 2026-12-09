//! Durable broker-account identity and delete/restore transitions.
//!
//! Rows remain after account deletion and are carried in snapshots. Device
//! sync's conflict metadata may be cleared during bootstrap.
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wealthfolio_core::accounts::{DeletedBrokerAccount, NewAccount, TrackingMode};
use wealthfolio_core::errors::{Error, Result, ValidationError};
use wealthfolio_core::sync::{SyncApplyContext, SyncEntity, SyncOperation};

use crate::db::write_actor::DbWriteTx;
use crate::errors::StorageError;
use crate::schema::{
    accounts, broker_account_detachments, broker_account_lifecycles, sync_entity_metadata,
};
use crate::sync::app_sync::OutboxWriteRequest;

use super::{delete_account_references, AccountDB};

#[derive(Clone, Debug, Insertable, Queryable, Selectable, Serialize, Deserialize)]
#[diesel(table_name = broker_account_lifecycles)]
pub(crate) struct BrokerAccountLifetime {
    pub account_id: String,
    pub provider: String,
    pub provider_account_id: String,
    pub epoch: i64,
    pub is_deleted: bool,
    name: String,
    account_type: String,
    currency: String,
    tracking_mode: String,
}

pub(crate) fn broker_account_row_id(provider: &str, broker_id: &str, epoch: i64) -> String {
    let mut hasher = Sha256::new();
    // Preserve the exact ID of an initial import. Restores use a separate domain.
    let mut parts = vec!["wealthfolio-broker-account-v1", provider, broker_id];
    let epoch_string = epoch.to_string();
    if epoch > 1 {
        parts[0] = "wealthfolio-broker-account-restore-v1";
        parts.push(&epoch_string);
    }
    for part in parts {
        hasher.update(part.len().to_string().as_bytes());
        hasher.update(b":");
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_custom_bytes(bytes)
        .into_uuid()
        .to_string()
}

impl BrokerAccountLifetime {
    fn new(account: &AccountDB, provider: &str, broker_id: &str) -> Self {
        Self {
            account_id: account.id.clone(),
            provider: provider.to_string(),
            provider_account_id: broker_id.to_string(),
            epoch: 1,
            is_deleted: false,
            name: account.name.clone(),
            account_type: account.account_type.clone(),
            currency: account.currency.clone(),
            tracking_mode: account.tracking_mode.clone(),
        }
    }

    fn restored_account(&self) -> Result<AccountDB> {
        let draft = NewAccount {
            id: Some(self.account_id.clone()),
            name: self.name.clone(),
            account_type: self.account_type.clone(),
            currency: self.currency.clone(),
            tracking_mode: match self.tracking_mode.as_str() {
                "TRANSACTIONS" => TrackingMode::Transactions,
                "HOLDINGS" => TrackingMode::Holdings,
                "NOT_SET" => TrackingMode::NotSet,
                _ => return Err(invalid_lifetime()),
            },
            is_active: true,
            is_default: false,
            is_archived: false,
            group: None,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: Some(self.provider.clone()),
            provider_account_id: Some(self.provider_account_id.clone()),
        };
        draft.validate()?;
        let mut account: AccountDB = draft.into();
        account.ensure_default_accounting_meta()?;
        Ok(account)
    }
}

fn invalid_lifetime() -> Error {
    ValidationError::InvalidInput("Invalid broker account lifecycle event".into()).into()
}

pub(crate) fn latest_lifetime(
    conn: &mut SqliteConnection,
    provider: &str,
    broker_id: &str,
) -> Result<Option<BrokerAccountLifetime>> {
    use broker_account_lifecycles::dsl as table;
    table::broker_account_lifecycles
        .filter(table::provider.eq(provider))
        .filter(table::provider_account_id.eq(broker_id))
        .order(table::epoch.desc())
        .select(BrokerAccountLifetime::as_select())
        .first(conn)
        .optional()
        .map_err(StorageError::from)
        .map_err(Into::into)
}

pub(crate) fn retired_account(conn: &mut SqliteConnection, account_id: &str) -> Result<bool> {
    use broker_account_lifecycles::dsl as table;
    Ok(table::broker_account_lifecycles
        .find(account_id)
        .select(table::is_deleted)
        .first(conn)
        .optional()
        .map_err(StorageError::from)?
        .unwrap_or(false))
}

fn account_by_id(conn: &mut SqliteConnection, id: &str) -> Result<Option<AccountDB>> {
    accounts::table
        .find(id)
        .select(AccountDB::as_select())
        .first(conn)
        .optional()
        .map_err(StorageError::from)
        .map_err(Into::into)
}

fn save(conn: &mut SqliteConnection, lifetime: &BrokerAccountLifetime) -> Result<()> {
    diesel::insert_into(broker_account_lifecycles::table)
        .values(lifetime)
        .on_conflict(broker_account_lifecycles::account_id)
        .do_update()
        .set((
            broker_account_lifecycles::is_deleted.eq(lifetime.is_deleted),
            broker_account_lifecycles::name.eq(&lifetime.name),
            broker_account_lifecycles::account_type.eq(&lifetime.account_type),
            broker_account_lifecycles::currency.eq(&lifetime.currency),
            broker_account_lifecycles::tracking_mode.eq(&lifetime.tracking_mode),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

fn broker_identity(account: &AccountDB) -> Option<(&str, &str)> {
    let provider = account
        .provider
        .as_deref()
        .filter(|value| !value.trim().is_empty())?;
    let broker_id = account
        .provider_account_id
        .as_deref()
        .filter(|value| !value.trim().is_empty())?;
    Some((provider, broker_id))
}

/// Assigns the import ID inside the account write transaction. A skipped import
/// can still commit the durable form of a pre-upgrade tombstone.
pub(crate) fn prepare_import(tx: &mut DbWriteTx<'_>, account: &mut AccountDB) -> Result<bool> {
    let Some((provider, broker_id)) = broker_identity(account) else {
        account.id = uuid::Uuid::new_v4().to_string();
        return Ok(true);
    };
    let id = broker_account_row_id(provider, broker_id, 1);
    let conn = tx.conn();
    let exists = account_by_id(conn, &id)?.is_some()
        || diesel::select(diesel::dsl::exists(
            broker_account_detachments::table
                .filter(broker_account_detachments::canonical_id.eq(&id)),
        ))
        .get_result::<bool>(conn)
        .map_err(StorageError::from)?;
    if exists || latest_lifetime(conn, provider, broker_id)?.is_some() {
        return Ok(false);
    }

    let tombstone = sync_entity_metadata::table
        .find(("account", id.as_str()))
        .select(sync_entity_metadata::last_op)
        .first::<String>(conn)
        .optional()
        .map_err(StorageError::from)?;
    if tombstone.as_deref() == Some("delete") {
        let mut deleted = BrokerAccountLifetime::new(account, provider, broker_id);
        deleted.account_id = id;
        deleted.is_deleted = true;
        save(conn, &deleted)?;
        publish(tx, &deleted, SyncOperation::Delete)?;
        return Ok(false);
    }

    account.id = id;
    Ok(true)
}

pub(crate) fn lifetime_for_account(
    conn: &mut SqliteConnection,
    account: &AccountDB,
) -> Result<Option<BrokerAccountLifetime>> {
    let Some((provider, broker_id)) = broker_identity(account) else {
        return Ok(None);
    };
    if let Some(lifetime) = latest_lifetime(conn, provider, broker_id)? {
        return Ok(
            (lifetime.account_id == account.id).then(|| BrokerAccountLifetime {
                epoch: lifetime.epoch,
                is_deleted: lifetime.is_deleted,
                ..BrokerAccountLifetime::new(account, provider, broker_id)
            }),
        );
    }
    // Older installations may have unrelated local IDs. Preserve their deletes
    // and never silently identify them with a canonical lifetime.
    Ok(
        (broker_account_row_id(provider, broker_id, 1) == account.id)
            .then(|| BrokerAccountLifetime::new(account, provider, broker_id)),
    )
}

pub(crate) fn publish(
    tx: &mut DbWriteTx<'_>,
    lifetime: &BrokerAccountLifetime,
    op: SyncOperation,
) -> Result<()> {
    tx.queue_outbox(OutboxWriteRequest::new(
        SyncEntity::BrokerAccountLifecycle,
        lifetime.account_id.clone(),
        op,
        serde_json::to_value(lifetime)?,
    ));
    Ok(())
}

pub(crate) fn record_local_delete(tx: &mut DbWriteTx<'_>, account: &AccountDB) -> Result<()> {
    if let Some(mut lifetime) = lifetime_for_account(tx.conn(), account)? {
        lifetime.is_deleted = true;
        save(tx.conn(), &lifetime)?;
        publish(tx, &lifetime, SyncOperation::Delete)?;
    }
    Ok(())
}

pub(crate) fn deleted_accounts(conn: &mut SqliteConnection) -> Result<Vec<DeletedBrokerAccount>> {
    use broker_account_lifecycles::dsl as table;
    let lifetimes = table::broker_account_lifecycles
        .order((
            table::provider,
            table::provider_account_id,
            table::epoch.desc(),
        ))
        .select(BrokerAccountLifetime::as_select())
        .load(conn)
        .map_err(StorageError::from)?;
    let mut previous = None;
    let mut deleted = Vec::new();
    for lifetime in lifetimes {
        let identity = (lifetime.provider, lifetime.provider_account_id);
        if previous.as_ref() == Some(&identity) {
            continue;
        }
        previous = Some(identity);
        if lifetime.is_deleted {
            deleted.push(DeletedBrokerAccount {
                id: lifetime.account_id,
                name: lifetime.name,
                currency: lifetime.currency,
            });
        }
    }
    Ok(deleted)
}

pub(crate) fn restore(tx: &mut DbWriteTx<'_>, deleted_id: &str) -> Result<AccountDB> {
    let deleted = broker_account_lifecycles::table
        .find(deleted_id)
        .select(BrokerAccountLifetime::as_select())
        .first(tx.conn())
        .map_err(StorageError::from)?;
    let current = latest_lifetime(tx.conn(), &deleted.provider, &deleted.provider_account_id)?
        .ok_or_else(invalid_lifetime)?;
    if current.account_id != deleted_id || !current.is_deleted {
        return Err(ValidationError::InvalidInput(
            "This broker account is no longer deleted".into(),
        )
        .into());
    }
    let mut restored = current;
    restored.epoch = restored.epoch.checked_add(1).ok_or_else(invalid_lifetime)?;
    restored.account_id = broker_account_row_id(
        &restored.provider,
        &restored.provider_account_id,
        restored.epoch,
    );
    restored.is_deleted = false;
    apply_lifetime(tx.conn(), &restored, SyncApplyContext::LocalMutation)?;
    publish(tx, &restored, SyncOperation::Create)?;
    account_by_id(tx.conn(), &restored.account_id)?.ok_or_else(invalid_lifetime)
}

fn retire(conn: &mut SqliteConnection, mut prior: BrokerAccountLifetime) -> Result<()> {
    delete_account_references(conn, &prior.account_id)?;
    diesel::delete(accounts::table.find(&prior.account_id))
        .execute(conn)
        .map_err(StorageError::from)?;
    prior.is_deleted = true;
    save(conn, &prior)
}

fn apply_lifetime(
    conn: &mut SqliteConnection,
    incoming: &BrokerAccountLifetime,
    context: SyncApplyContext,
) -> Result<bool> {
    let prior = match latest_lifetime(conn, &incoming.provider, &incoming.provider_account_id)? {
        Some(current)
            if current.epoch > incoming.epoch
                || (current.epoch == incoming.epoch
                    && (current.is_deleted || !incoming.is_deleted)) =>
        {
            return Ok(false);
        }
        Some(current) if current.epoch < incoming.epoch => Some(current),
        None if incoming.epoch > 1 => {
            // A peer may have missed every prior lifecycle event, with or without a row.
            let mut original = incoming.clone();
            original.epoch = 1;
            original.account_id =
                broker_account_row_id(&incoming.provider, &incoming.provider_account_id, 1);
            Some(original)
        }
        _ => None,
    };

    if !incoming.is_deleted {
        // Check before retiring the previous lifetime so a skipped Restore
        // leaves the local account and its references intact.
        let mut conflicting_copies = accounts::table
            .filter(accounts::provider_account_id.eq(&incoming.provider_account_id))
            .filter(accounts::id.ne(&incoming.account_id))
            .into_boxed();
        if let Some(prior) = &prior {
            conflicting_copies = conflicting_copies.filter(accounts::id.ne(&prior.account_id));
        }
        let conflicting_copy = diesel::select(diesel::dsl::exists(conflicting_copies))
            .get_result::<bool>(conn)
            .map_err(StorageError::from)?;
        if conflicting_copy {
            if context == SyncApplyContext::RemoteReplay {
                log::warn!("Skipping broker account restore because a legacy copy requires explicit relink");
                return Ok(false);
            }
            return Err(ValidationError::InvalidInput(
                "A legacy copy of this broker account requires explicit relink".into(),
            )
            .into());
        }
    }

    // Check both rows before writing. A Connect rebind can leave a
    // detached account whose financial history belongs to the prior binding.
    let requires_relink = |account: &AccountDB| {
        broker_identity(account) != Some((&incoming.provider, &incoming.provider_account_id))
    };
    let existing = account_by_id(conn, &incoming.account_id)?;
    let prior_account = match &prior {
        Some(prior) => account_by_id(conn, &prior.account_id)?,
        None => None,
    };
    if existing.as_ref().is_some_and(requires_relink)
        || prior_account.as_ref().is_some_and(requires_relink)
    {
        if context == SyncApplyContext::RemoteReplay {
            log::warn!("Skipping broker account lifecycle event because an account requires explicit relink");
            return Ok(false);
        }
        return Err(ValidationError::InvalidInput(
            "Broker account requires explicit relink".into(),
        )
        .into());
    }

    if let Some(prior) = prior {
        retire(conn, prior)?;
    }
    if incoming.is_deleted {
        retire(conn, incoming.clone())?;
    } else {
        // Preserve locally edited data on an existing broker account.
        if existing.is_none() {
            diesel::insert_into(accounts::table)
                .values(incoming.restored_account()?)
                .execute(conn)
                .map_err(StorageError::from)?;
        }
        save(conn, incoming)?;
    }
    Ok(true)
}

pub(crate) fn replay(
    conn: &mut SqliteConnection,
    account_id: &str,
    op: SyncOperation,
    payload: serde_json::Value,
) -> Result<bool> {
    let incoming: BrokerAccountLifetime = serde_json::from_value(payload)?;
    if incoming.epoch < 1
        || incoming.provider.trim().is_empty()
        || incoming.provider_account_id.trim().is_empty()
        || (op == SyncOperation::Create && incoming.epoch == 1)
        || incoming.account_id != account_id
        || broker_account_row_id(
            &incoming.provider,
            &incoming.provider_account_id,
            incoming.epoch,
        ) != account_id
        || !matches!(
            (op, incoming.is_deleted),
            (SyncOperation::Delete, true) | (SyncOperation::Create, false)
        )
    {
        return Err(invalid_lifetime());
    }
    // A peer can receive Delete before it has ever imported the account. Its
    // restore form still needs valid account data from that event.
    incoming.restored_account()?;
    apply_lifetime(conn, &incoming, SyncApplyContext::RemoteReplay)
}

/// Replay checks the durable state before legacy broker identity remapping.
pub(crate) fn blocks_account_write(
    conn: &mut SqliteConnection,
    account_id: &str,
    payload: &serde_json::Value,
    op: SyncOperation,
) -> Result<bool> {
    if retired_account(conn, account_id)? {
        return Ok(true);
    }
    if op == SyncOperation::Delete {
        return Ok(false);
    }
    let Some(provider) = payload.get("provider").and_then(serde_json::Value::as_str) else {
        return Ok(false);
    };
    let Some(broker_id) = payload
        .get("provider_account_id")
        .or_else(|| payload.get("providerAccountId"))
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(false);
    };
    Ok(latest_lifetime(conn, provider, broker_id)?
        .is_some_and(|current| current.is_deleted || current.account_id != account_id))
}

/// Older clients send only an account ID. Use the existing broker row, when
/// available, to retain its canonical deletion in the next snapshot.
pub(crate) fn record_legacy_delete(conn: &mut SqliteConnection, id: &str) -> Result<bool> {
    let Some(account) = account_by_id(conn, id)? else {
        return Ok(false);
    };
    let Some(mut lifetime) = lifetime_for_account(conn, &account)? else {
        return Ok(false);
    };
    lifetime.is_deleted = true;
    save(conn, &lifetime)?;
    Ok(true)
}

pub(crate) fn is_restored_account(conn: &mut SqliteConnection, account_id: &str) -> Result<bool> {
    use broker_account_lifecycles::dsl as table;
    Ok(table::broker_account_lifecycles
        .find(account_id)
        .select(table::epoch)
        .first::<i64>(conn)
        .optional()
        .map_err(StorageError::from)?
        .is_some_and(|epoch| epoch > 1))
}

/// Preserve only the opaque canonical ID of a detached restored row.
pub(crate) fn detach_for_connect_rebind(conn: &mut SqliteConnection) -> Result<()> {
    let linked = broker_account_lifecycles::table
        .filter(broker_account_lifecycles::is_deleted.eq(false))
        .filter(broker_account_lifecycles::epoch.gt(1))
        .select(BrokerAccountLifetime::as_select())
        .load(conn)
        .map_err(StorageError::from)?;
    for lifetime in linked {
        if account_by_id(conn, &lifetime.account_id)?.is_none() {
            continue;
        }
        diesel::insert_into(broker_account_detachments::table)
            .values((
                broker_account_detachments::account_id.eq(lifetime.account_id),
                broker_account_detachments::canonical_id.eq(broker_account_row_id(
                    &lifetime.provider,
                    &lifetime.provider_account_id,
                    1,
                )),
            ))
            .on_conflict_do_nothing()
            .execute(conn)
            .map_err(StorageError::from)?;
    }
    diesel::delete(broker_account_lifecycles::table)
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}
