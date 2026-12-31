use async_trait::async_trait;
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use sha2::{Digest, Sha256};
use std::sync::Arc;

use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::accounts;
use crate::schema::accounts::dsl::*;
use crate::schema::brokers_sync_state;
use crate::schema::sync_entity_metadata;

use super::model::AccountDB;
use wealthfolio_core::accounts::{
    institution_account_id_from_meta, normalize_account_number, ownership_kind_from_meta,
    preserve_protected_account_meta, Account, AccountOwnershipKind, AccountRepositoryTrait,
    AccountUpdate, BrokerAccountBinding, NewAccount, BROKERAGE_AUTHORIZATION_META_KEY,
    BROKER_REBOUND_ACCOUNT_ID_META_KEY, INSTITUTION_ACCOUNT_ID_META_KEY, PENDING_REVIEW_META_KEY,
};
use wealthfolio_core::errors::{DatabaseError, Error, Result, ValidationError};
use wealthfolio_core::sync::{SyncEntity, SyncOperation};

/// Each device's broker sync creates its own copy of a broker account, and those
/// creates don't sync. Deriving the id from the broker's identity gives every
/// device the same id for it, so records that name the account sync between
/// devices. Accounts already stored keep their ids. The derivation is part of
/// every broker account's id: never change it.
const BROKER_ACCOUNT_ID_DOMAIN: &str = "wealthfolio-broker-account-v1";

pub(crate) fn broker_account_row_id(provider_name: &str, broker_id: &str) -> String {
    let mut hasher = Sha256::new();
    for part in [BROKER_ACCOUNT_ID_DOMAIN, provider_name, broker_id] {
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

/// The sync record of a delete refuses every later edit of its id. Record the
/// re-import as a create at the delete's time instead: edits made before the
/// delete still lose to it, and later edits apply.
fn reopen_deleted_account_id(conn: &mut SqliteConnection, derived: &str) -> Result<()> {
    let entity_name = serde_json::to_value(SyncEntity::Account)?;
    let delete_name = serde_json::to_value(SyncOperation::Delete)?;
    let create_name = serde_json::to_value(SyncOperation::Create)?;
    diesel::update(
        sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq(entity_name.as_str().unwrap_or_default()))
            .filter(sync_entity_metadata::entity_id.eq(derived))
            .filter(sync_entity_metadata::last_op.eq(delete_name.as_str().unwrap_or_default())),
    )
    .set(sync_entity_metadata::last_op.eq(create_name.as_str().unwrap_or_default()))
    .execute(conn)
    .map_err(StorageError::from)?;
    Ok(())
}

/// Repository for managing account data in the database
pub struct AccountRepository {
    pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl AccountRepository {
    /// Creates a new AccountRepository instance
    pub fn new(
        pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        writer: WriteHandle,
    ) -> Self {
        Self { pool, writer }
    }
}

// Implement the trait
#[async_trait]
impl AccountRepositoryTrait for AccountRepository {
    /// Creates a new account
    async fn create(&self, new_account: NewAccount) -> Result<Account> {
        new_account.validate()?;

        self.writer
            .exec_tx(move |tx| {
                let mut account_db: AccountDB = new_account.into();
                account_db.id = match (
                    account_db.provider.as_deref(),
                    account_db.provider_account_id.as_deref(),
                ) {
                    (Some(provider_name), Some(broker_id))
                        if !provider_name.trim().is_empty() && !broker_id.trim().is_empty() =>
                    {
                        let derived = broker_account_row_id(provider_name, broker_id);
                        // A row detached from its broker still holds the id, so a
                        // copy linked again gets a random id. A deleted account is
                        // re-imported under its id, as paired devices name it.
                        let held: i64 = accounts
                            .find(&derived)
                            .count()
                            .get_result(tx.conn())
                            .map_err(StorageError::from)?;
                        if held > 0 {
                            uuid::Uuid::new_v4().to_string()
                        } else {
                            reopen_deleted_account_id(tx.conn(), &derived)?;
                            derived
                        }
                    }
                    _ => uuid::Uuid::new_v4().to_string(),
                };
                // Another device's edit can add this broker account after broker
                // sync checked for it; refuse a second copy.
                if let Some(broker_id) = account_db
                    .provider_account_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    let copies: i64 = match account_db
                        .provider
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                    {
                        Some(provider_name) => accounts
                            .filter(provider.eq(provider_name))
                            .filter(provider_account_id.eq(broker_id))
                            .count()
                            .get_result(tx.conn())
                            .map_err(StorageError::from)?,
                        None => accounts
                            .filter(provider_account_id.eq(broker_id))
                            .count()
                            .get_result(tx.conn())
                            .map_err(StorageError::from)?,
                    };
                    if copies > 0 {
                        return Err(Error::Database(DatabaseError::UniqueViolation(
                            "a copy of this broker account already exists".to_string(),
                        )));
                    }
                }
                // A broker-synced account keeps the number its broker sends.
                if account_db.provider_account_id.is_none() {
                    account_db.account_number = match account_db.account_number.take() {
                        Some(entered) => normalize_account_number(&entered)?,
                        None => None,
                    };
                }
                account_db.ensure_default_accounting_meta()?;

                diesel::insert_into(accounts::table)
                    .values(&account_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                let payload_db = account_db.clone();
                let account: Account = account_db.into();
                tx.insert(&payload_db)?;

                Ok(account)
            })
            .await
    }

    async fn update(&self, account_update: AccountUpdate) -> Result<Account> {
        account_update.validate()?;

        // Capture which optional fields were explicitly set before conversion
        let is_archived_provided = account_update.is_archived.is_some();
        let tracking_mode_provided = account_update.tracking_mode.is_some();
        let group_provided = account_update.group.is_some();
        let clear_pending_review = account_update.clear_pending_review;
        let platform_provided = account_update.platform_id.is_some();

        self.writer
            .exec_tx(move |tx| {
                let mut account_db: AccountDB = account_update.into();

                let existing = accounts
                    .select(AccountDB::as_select())
                    .find(&account_db.id)
                    .first::<AccountDB>(tx.conn())
                    .map_err(StorageError::from)?;

                // Preserve fields that shouldn't change
                account_db.currency = existing.currency;
                account_db.created_at = existing.created_at;
                account_db.updated_at = chrono::Utc::now().naive_utc();
                if !group_provided {
                    account_db.group = existing.group;
                }

                // Preserve broker-managed fields (only set by broker sync, not user form)
                // A manual account takes a provided institution; a broker-synced
                // one keeps its broker's.
                if !platform_provided || existing.provider_account_id.is_some() {
                    account_db.platform_id = existing.platform_id;
                }
                account_db.provider_account_id = existing.provider_account_id;
                account_db.provider = existing.provider;
                // A manual account takes a changed number (blank clears it).
                // A broker-synced account keeps its broker's number. An update
                // without a number, or with the stored one unchanged (Archive
                // and Hide send the whole account back), keeps it as stored.
                account_db.account_number = match account_db.account_number.take() {
                    Some(entered)
                        if account_db.provider_account_id.is_none()
                            && existing.account_number.as_deref() != Some(entered.as_str()) =>
                    {
                        normalize_account_number(&entered)?
                    }
                    _ => existing.account_number,
                };
                account_db.meta =
                    preserve_protected_account_meta(existing.meta.as_deref(), account_db.meta);
                if clear_pending_review {
                    account_db.meta = without_pending_review(account_db.meta);
                }

                // Preserve is_archived and tracking_mode if not explicitly provided
                if !is_archived_provided {
                    account_db.is_archived = existing.is_archived;
                }
                if !tracking_mode_provided {
                    account_db.tracking_mode = existing.tracking_mode;
                }

                diesel::update(accounts.find(&account_db.id))
                    .set(&account_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                let payload_db = account_db.clone();
                let account: Account = account_db.into();
                tx.update(&payload_db)?;

                Ok(account)
            })
            .await
    }

    async fn rebind_broker_account(
        &self,
        account_id_param: &str,
        binding: BrokerAccountBinding,
    ) -> Result<Account> {
        binding.validate()?;
        let target_id = account_id_param.to_string();
        let next_provider = binding.provider.trim().to_string();
        let next_provider_account_id = binding.provider_account_id.trim().to_string();
        let next_institution_account_id = normalize_optional_id(binding.institution_account_id);
        let next_authorization = normalize_optional_id(binding.brokerage_authorization);
        let next_platform_id = normalize_optional_id(binding.platform_id);
        let next_account_number = normalize_optional_id(binding.account_number);
        let reactivate_if_archived = binding.reactivate_if_archived;
        let replace_existing_binding = binding.replace_existing_binding;

        self.writer
            .exec_tx(move |tx| {
                let mut target = accounts
                    .select(AccountDB::as_select())
                    .find(&target_id)
                    .first::<AccountDB>(tx.conn())
                    .map_err(StorageError::from)?;

                if ownership_kind_from_meta(target.meta.as_deref())
                    == AccountOwnershipKind::LegacyPartner
                {
                    return Err(Error::Validation(ValidationError::InvalidInput(
                        "Legacy partner accounts cannot be rebound to a personal broker connection"
                            .to_string(),
                    )));
                }

                let existing_holders: Vec<AccountDB> = accounts
                    .select(AccountDB::as_select())
                    .filter(id.ne(&target_id))
                    .filter(provider.eq(&next_provider))
                    .filter(provider_account_id.eq(&next_provider_account_id))
                    .load::<AccountDB>(tx.conn())
                    .map_err(StorageError::from)?;

                if !existing_holders.is_empty() && !replace_existing_binding {
                    return Err(Error::Database(DatabaseError::UniqueViolation(
                        "Another account is already bound to this broker account".to_string(),
                    )));
                }

                let now = chrono::Utc::now().naive_utc();
                for mut holder in existing_holders {
                    holder.provider_account_id = None;
                    holder.meta = without_rebind_marker(holder.meta);
                    holder.updated_at = now;
                    diesel::update(accounts.find(&holder.id))
                        .set(&holder)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    diesel::delete(
                        brokers_sync_state::table
                            .filter(brokers_sync_state::account_id.eq(&holder.id)),
                    )
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                    tx.update(&holder)?;
                }

                let binding_changed = target.provider.as_deref() != Some(next_provider.as_str())
                    || target.provider_account_id.as_deref()
                        != Some(next_provider_account_id.as_str());
                let was_broker_linked = target.provider_account_id.is_some();

                target.provider = Some(next_provider);
                target.provider_account_id = Some(next_provider_account_id.clone());
                if next_platform_id.is_some() && (target.platform_id.is_none() || was_broker_linked)
                {
                    target.platform_id = next_platform_id;
                }
                if next_account_number.is_some()
                    && (target.account_number.is_none() || was_broker_linked)
                {
                    target.account_number = next_account_number;
                }
                target.meta = with_rebind_meta(
                    target.meta,
                    next_institution_account_id.as_deref(),
                    next_authorization.as_deref(),
                    Some(next_provider_account_id.as_str()),
                    true,
                );
                if reactivate_if_archived && target.is_archived {
                    target.is_archived = false;
                    target.is_active = true;
                }
                target.updated_at = now;

                diesel::update(accounts.find(&target.id))
                    .set(&target)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                if binding_changed {
                    diesel::delete(
                        brokers_sync_state::table
                            .filter(brokers_sync_state::account_id.eq(&target.id)),
                    )
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                }

                let payload_db = target.clone();
                let account: Account = target.into();
                tx.update(&payload_db)?;

                Ok(account)
            })
            .await
    }

    async fn detach_broker_account(&self, account_id_param: &str) -> Result<Account> {
        let target_id = account_id_param.to_string();
        self.writer
            .exec_tx(move |tx| {
                let mut target = accounts
                    .select(AccountDB::as_select())
                    .find(&target_id)
                    .first::<AccountDB>(tx.conn())
                    .map_err(StorageError::from)?;

                diesel::delete(
                    brokers_sync_state::table.filter(brokers_sync_state::account_id.eq(&target.id)),
                )
                .execute(tx.conn())
                .map_err(StorageError::from)?;

                if target.provider_account_id.is_none() {
                    return Ok(target.into());
                }

                target.provider_account_id = None;
                target.meta = without_rebind_marker(target.meta);
                target.updated_at = chrono::Utc::now().naive_utc();

                diesel::update(accounts.find(&target.id))
                    .set(&target)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                let payload_db = target.clone();
                let account: Account = target.into();
                tx.update(&payload_db)?;

                Ok(account)
            })
            .await
    }

    async fn backfill_broker_identity(
        &self,
        account_id_param: &str,
        expected_provider_account_id: &str,
        next_institution_account_id: Option<String>,
    ) -> Result<Account> {
        let target_id = account_id_param.to_string();
        let expected_broker_id = expected_provider_account_id.trim().to_string();
        let next_institution_account_id = normalize_optional_id(next_institution_account_id);

        // Background identity enrichment stays strictly local: never emit a full-row
        // sync Update or bump LWW clocks, so enrichment cannot overwrite user edits
        // or rebinds made on another device.
        self.writer
            .exec(move |conn| {
                let mut target = accounts
                    .select(AccountDB::as_select())
                    .find(&target_id)
                    .first::<AccountDB>(conn)
                    .map_err(StorageError::from)?;

                if expected_broker_id.is_empty()
                    || target.provider_account_id.as_deref().map(str::trim)
                        != Some(expected_broker_id.as_str())
                    || institution_account_id_from_meta(target.meta.as_deref()).is_some()
                    || next_institution_account_id.is_none()
                {
                    return Ok(target.into());
                }

                target.meta = with_rebind_meta(
                    target.meta,
                    next_institution_account_id.as_deref(),
                    None,
                    None,
                    false,
                );

                diesel::update(accounts.find(&target.id))
                    .set(accounts::meta.eq(&target.meta))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(target.into())
            })
            .await
    }

    /// Retrieves an account by its ID
    fn get_by_id(&self, account_id: &str) -> Result<Account> {
        let mut conn = get_connection(&self.pool)?;

        let account = accounts
            .select(AccountDB::as_select())
            .find(account_id)
            .first::<AccountDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(account.into())
    }

    /// Lists accounts in the database, optionally filtering by active status, archived status, and account IDs
    fn list(
        &self,
        is_active_filter: Option<bool>,
        is_archived_filter: Option<bool>,
        account_ids: Option<&[String]>,
    ) -> Result<Vec<Account>> {
        let mut conn = get_connection(&self.pool)?;

        let mut query = accounts::table.into_boxed();

        if let Some(active) = is_active_filter {
            query = query.filter(is_active.eq(active));
        }

        if let Some(archived) = is_archived_filter {
            query = query.filter(is_archived.eq(archived));
        }

        if let Some(ids) = account_ids {
            query = query.filter(id.eq_any(ids));
        }

        let results = query
            .select(AccountDB::as_select())
            .order((is_active.desc(), is_archived.asc(), name.asc()))
            .load::<AccountDB>(&mut conn)
            .map_err(StorageError::from)?;

        let accounts_list: Vec<Account> = results.into_iter().map(Account::from).collect();
        Ok(accounts_list)
    }

    /// Deletes an account by its ID and returns the number of deleted records
    async fn delete(&self, account_id_param: &str) -> Result<usize> {
        let id_to_delete_owned = account_id_param.to_string();
        let event_subject_id = id_to_delete_owned.clone();
        self.writer
            .exec_tx(move |tx| {
                super::delete_account_references(tx.conn(), &id_to_delete_owned)?;
                let affected_rows = diesel::delete(accounts.find(id_to_delete_owned))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                if affected_rows > 0 {
                    tx.delete::<AccountDB>(event_subject_id.clone());
                }
                Ok(affected_rows)
            })
            .await
    }
}

/// Normalizes an optional external identifier by trimming and turning blank values into `None`.
fn normalize_optional_id(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Merges broker identity/authorization keys into `accounts.meta` without clobbering
/// user-managed keys (`accounting`, `includeIn`, `allocation`, `owner`, etc.).
fn with_rebind_meta(
    stored_meta: Option<String>,
    institution_account_id: Option<&str>,
    brokerage_authorization: Option<&str>,
    rebound_provider_account_id: Option<&str>,
    clear_pending_review: bool,
) -> Option<String> {
    let mut fields = match stored_meta.as_deref() {
        Some(text) if !text.trim().is_empty() => match serde_json::from_str(text) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => return stored_meta,
        },
        _ => serde_json::Map::new(),
    };
    if clear_pending_review {
        fields.remove(PENDING_REVIEW_META_KEY);
    }
    if let Some(inst_acct_id) = institution_account_id {
        fields.insert(
            INSTITUTION_ACCOUNT_ID_META_KEY.to_string(),
            serde_json::Value::String(inst_acct_id.to_string()),
        );
    }
    if let Some(auth_id) = brokerage_authorization {
        fields.insert(
            BROKERAGE_AUTHORIZATION_META_KEY.to_string(),
            serde_json::Value::String(auth_id.to_string()),
        );
    }
    if let Some(rebound_id) = rebound_provider_account_id {
        fields.insert(
            BROKER_REBOUND_ACCOUNT_ID_META_KEY.to_string(),
            serde_json::Value::String(rebound_id.to_string()),
        );
    }
    if fields.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(fields).to_string())
    }
}

/// Removes the explicit rebind marker from `accounts.meta` when an account is detached.
fn without_rebind_marker(stored_meta: Option<String>) -> Option<String> {
    let Some(text) = stored_meta.as_deref() else {
        return stored_meta;
    };
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_str(text) else {
        return stored_meta;
    };
    if fields.remove(BROKER_REBOUND_ACCOUNT_ID_META_KEY).is_none() {
        return stored_meta;
    }
    Some(serde_json::Value::Object(fields).to_string())
}

/// The metadata without broker sync's review mark; other keys stay as stored.
/// Metadata that isn't a JSON object, or has no mark, is returned unchanged.
fn without_pending_review(stored_meta: Option<String>) -> Option<String> {
    let Some(text) = stored_meta.as_deref() else {
        return stored_meta;
    };
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_str(text) else {
        return stored_meta;
    };
    if fields.remove(PENDING_REVIEW_META_KEY).is_none() {
        return stored_meta;
    }
    Some(serde_json::Value::Object(fields).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_pool, run_migrations, write_actor::spawn_writer, TestDir};
    use crate::schema::accounts::dsl as accounts_dsl;
    use wealthfolio_core::accounts::{
        CostBasisMethod, CostBasisProfile, LotSelectionStrategy, PoolingScope, TrackingMode,
    };

    async fn setup() -> (
        AccountRepository,
        Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        TestDir,
    ) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = dir.path().join("test.db").to_string_lossy().to_string();
        run_migrations(&db_path).unwrap();
        let pool = create_pool(&db_path).unwrap();
        let writer = spawn_writer((*pool).clone()).unwrap();
        let repo = AccountRepository::new(Arc::clone(&pool), writer);
        (repo, pool, dir)
    }

    fn new_account(account_name: &str) -> NewAccount {
        NewAccount {
            id: None,
            name: account_name.to_string(),
            account_type: "REGULAR".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
        }
    }

    fn update_with_number(account: &Account, number: Option<&str>) -> AccountUpdate {
        AccountUpdate {
            id: Some(account.id.clone()),
            name: account.name.clone(),
            account_type: account.account_type.clone(),
            group: Some(account.group.clone()),
            is_default: account.is_default,
            is_active: account.is_active,
            platform_id: None,
            account_number: number.map(str::to_string),
            meta: account.meta.clone(),
            provider: account.provider.clone(),
            provider_account_id: account.provider_account_id.clone(),
            is_archived: None,
            tracking_mode: None,
            clear_pending_review: false,
        }
    }

    fn stored_account_number(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) -> Option<String> {
        let mut conn = get_connection(pool).unwrap();
        accounts_dsl::accounts
            .find(account_id)
            .select(accounts_dsl::account_number)
            .first::<Option<String>>(&mut conn)
            .unwrap()
    }

    fn insert_account_without_settings(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) {
        let mut conn = get_connection(pool).unwrap();
        diesel::sql_query(format!(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('{}', 'Manual', 'REGULAR', 'USD', 0, 1, datetime('now'), datetime('now'), \
             'TRANSACTIONS', 0)",
            account_id
        ))
        .execute(&mut conn)
        .unwrap();
    }

    #[tokio::test]
    async fn create_stores_default_accounting_settings_in_meta() {
        let (repo, pool, _dir) = setup().await;
        let account = repo.create(new_account("Seeded")).await.unwrap();

        let setting = repo
            .get_by_id(&account.id)
            .unwrap()
            .accounting_settings()
            .unwrap();
        assert_eq!(setting.cost_basis_method, CostBasisMethod::Fifo);
        assert_eq!(setting.cost_basis_profile, CostBasisProfile::Generic);
        assert_eq!(setting.pooling_scope, PoolingScope::Account);
        assert!(setting.lot_selection_strategy.is_none());

        let mut conn = get_connection(&pool).unwrap();
        let stored_account = accounts_dsl::accounts
            .find(&account.id)
            .select(AccountDB::as_select())
            .first::<AccountDB>(&mut conn)
            .unwrap();
        let meta_json: serde_json::Value =
            serde_json::from_str(stored_account.meta.as_deref().unwrap()).unwrap();
        assert_eq!(
            meta_json["accounting"]["costBasisMethod"],
            serde_json::json!("FIFO")
        );
    }

    #[tokio::test]
    async fn group_updates_preserve_omitted_values_and_clear_explicit_null() {
        let (repo, _pool, _dir) = setup().await;
        let mut input = new_account("Brokerage");
        input.group = Some("Retirement".to_string());
        let account = repo.create(input).await.unwrap();

        let mut update = update_with_number(&account, None);
        update.group = None;
        let updated = repo.update(update).await.unwrap();
        assert_eq!(updated.group.as_deref(), Some("Retirement"));
        assert_eq!(repo.get_by_id(&account.id).unwrap().group, updated.group);

        let mut update = update_with_number(&account, None);
        update.group = Some(Some("Savings".to_string()));
        let updated = repo.update(update).await.unwrap();
        assert_eq!(
            repo.get_by_id(&account.id).unwrap().group.as_deref(),
            Some("Savings")
        );

        let mut update = update_with_number(&updated, None);
        update.group = Some(None);
        let updated = repo.update(update).await.unwrap();
        assert_eq!(updated.group, None);
        assert_eq!(repo.get_by_id(&account.id).unwrap().group, None);
    }

    fn insert_platform(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        platform: &str,
    ) {
        let mut conn = get_connection(pool).unwrap();
        diesel::sql_query(format!(
            "INSERT INTO platforms (id, name, url, kind) VALUES ('{platform}', 'Bank', '', 'INSTITUTION')"
        ))
        .execute(&mut conn)
        .unwrap();
    }

    #[tokio::test]
    async fn manual_account_institution_is_set_kept_when_omitted_and_cleared_by_null() {
        let (repo, pool, _dir) = setup().await;
        insert_platform(&pool, "bank-a");
        insert_platform(&pool, "bank-b");
        let mut input = new_account("Checking");
        input.platform_id = Some("bank-a".to_string());
        let account = repo.create(input).await.unwrap();
        assert_eq!(account.platform_id.as_deref(), Some("bank-a"));

        let mut update = update_with_number(&account, None);
        update.platform_id = None;
        let updated = repo.update(update).await.unwrap();
        assert_eq!(updated.platform_id.as_deref(), Some("bank-a"));

        let mut update = update_with_number(&account, None);
        update.platform_id = Some(Some("bank-b".to_string()));
        let updated = repo.update(update).await.unwrap();
        assert_eq!(updated.platform_id.as_deref(), Some("bank-b"));

        let mut update = update_with_number(&account, None);
        update.platform_id = Some(None);
        let updated = repo.update(update).await.unwrap();
        assert_eq!(updated.platform_id, None);
        assert_eq!(repo.get_by_id(&account.id).unwrap().platform_id, None);
    }

    #[tokio::test]
    async fn synced_account_keeps_its_broker_institution() {
        let (repo, pool, _dir) = setup().await;
        insert_platform(&pool, "QUESTRADE");
        insert_platform(&pool, "bank-b");
        let mut input = new_account("Brokerage");
        input.provider = Some("SNAPTRADE".to_string());
        input.provider_account_id = Some("broker-acc-1".to_string());
        input.platform_id = Some("QUESTRADE".to_string());
        let account = repo.create(input).await.unwrap();

        for sent in [Some("bank-b".to_string()), None] {
            let mut update = update_with_number(&account, None);
            update.platform_id = Some(sent);
            let updated = repo.update(update).await.unwrap();
            assert_eq!(updated.platform_id.as_deref(), Some("QUESTRADE"));
        }
    }

    #[tokio::test]
    async fn create_refuses_a_second_copy_of_a_broker_account() {
        let (repo, pool, _dir) = setup().await;
        // Another device's edit to this broker account replays after broker
        // sync read the accounts and before it creates its own copy.
        let mut conn = get_connection(&pool).unwrap();
        diesel::sql_query(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived, provider, provider_account_id) \
             VALUES ('other-device-id', 'Card', 'CREDIT_CARD', 'USD', 0, 1, datetime('now'), \
             datetime('now'), 'TRANSACTIONS', 0, 'SNAPTRADE', 'broker-1')",
        )
        .execute(&mut conn)
        .unwrap();

        let mut input = new_account("Card");
        input.provider = Some("SNAPTRADE".to_string());
        input.provider_account_id = Some("broker-1".to_string());
        let result = repo.create(input).await;

        assert!(matches!(
            result,
            Err(wealthfolio_core::Error::Database(
                wealthfolio_core::errors::DatabaseError::UniqueViolation(_)
            ))
        ));
        let copies: i64 = accounts_dsl::accounts
            .filter(accounts_dsl::provider_account_id.eq("broker-1"))
            .count()
            .get_result(&mut conn)
            .unwrap();
        assert_eq!(copies, 1);
    }

    fn broker_account(account_name: &str, broker_account_id: &str) -> NewAccount {
        let mut input = new_account(account_name);
        input.provider = Some("SNAPTRADE".to_string());
        input.provider_account_id = Some(broker_account_id.to_string());
        input
    }

    #[tokio::test]
    async fn a_broker_account_gets_the_same_id_on_every_device() {
        // Each device's broker sync creates its own copy of the account.
        let (device, _pool, _dir) = setup().await;
        let (other_device, _other_pool, _other_dir) = setup().await;

        let copy = device
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let other_copy = other_device
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let second = device
            .create(broker_account("Card", "broker-2"))
            .await
            .unwrap();
        let manual = device.create(new_account("Manual")).await.unwrap();
        let other_manual = other_device.create(new_account("Manual")).await.unwrap();

        assert_eq!(copy.id, other_copy.id);
        assert_ne!(copy.id, second.id);
        assert_ne!(manual.id, other_manual.id);
        // Stored ids depend on this derivation never changing.
        assert_eq!(copy.id, "f552b238-3fec-83f1-82e3-c9075090ca16");
    }

    #[tokio::test]
    async fn a_reimported_broker_account_keeps_its_id_and_a_fresh_broker_cursor() {
        let (repo, pool, _dir) = setup().await;
        let deleted = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let mut conn = get_connection(&pool).unwrap();
        diesel::sql_query(
            "INSERT INTO brokers_sync_state (account_id, provider, checkpoint_json) \
             VALUES (?, 'SNAPTRADE', '{}')",
        )
        .bind::<diesel::sql_types::Text, _>(&deleted.id)
        .execute(&mut conn)
        .unwrap();
        repo.delete(&deleted.id).await.unwrap();

        // Broker sync re-imports the account to fetch its history again.
        let reimported = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();

        assert_eq!(reimported.id, deleted.id);
        let cursors: i64 = crate::schema::brokers_sync_state::table
            .filter(crate::schema::brokers_sync_state::account_id.eq(&reimported.id))
            .count()
            .get_result(&mut conn)
            .unwrap();
        assert_eq!(cursors, 0);
    }

    #[tokio::test]
    async fn a_reimported_broker_account_takes_later_edits_but_not_older_ones() {
        let (repo, pool, _dir) = setup().await;
        let account = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        repo.delete(&account.id).await.unwrap();
        repo.create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let stored = serde_json::to_value(
            accounts
                .find(&account.id)
                .select(AccountDB::as_select())
                .first(&mut get_connection(&pool).unwrap())
                .unwrap(),
        )
        .unwrap();
        let sync = crate::sync::app_sync::AppSyncRepository::new(pool, repo.writer.clone());
        let remote = |op, event_id: &str, timestamp: &str, seq, new_name: &str| {
            (
                SyncEntity::Account,
                account.id.clone(),
                op,
                event_id.to_string(),
                timestamp.to_string(),
                seq,
                {
                    let mut payload = stored.clone();
                    payload["name"] = serde_json::json!(new_name);
                    payload
                },
            )
        };

        // An edit made offline before the delete arrives late.
        sync.apply_remote_events_lww_batch(vec![remote(
            SyncOperation::Update,
            "edit-before-delete",
            "2000-01-01T00:00:00Z",
            1,
            "Offline edit",
        )])
        .await
        .unwrap();
        assert_eq!(repo.get_by_id(&account.id).unwrap().name, "Brokerage");

        sync.apply_remote_events_lww_batch(vec![remote(
            SyncOperation::Update,
            "edit-after-reimport",
            "2099-01-01T00:00:00Z",
            2,
            "Renamed",
        )])
        .await
        .unwrap();
        assert_eq!(repo.get_by_id(&account.id).unwrap().name, "Renamed");

        sync.apply_remote_events_lww_batch(vec![remote(
            SyncOperation::Delete,
            "later-delete",
            "2099-02-01T00:00:00Z",
            3,
            "Renamed",
        )])
        .await
        .unwrap();
        assert!(repo.get_by_id(&account.id).is_err());
    }

    #[tokio::test]
    async fn a_broker_account_detached_and_linked_again_keeps_both_copies() {
        let (repo, pool, _dir) = setup().await;
        let detached = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let mut conn = get_connection(&pool).unwrap();
        diesel::update(accounts_dsl::accounts.find(&detached.id))
            .set((
                accounts_dsl::provider.eq(None::<String>),
                accounts_dsl::provider_account_id.eq(None::<String>),
            ))
            .execute(&mut conn)
            .unwrap();

        let linked = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();

        assert_ne!(linked.id, detached.id);
        assert!(repo.get_by_id(&detached.id).is_ok());
    }

    #[tokio::test]
    async fn manual_account_number_is_trimmed_on_create() {
        let (repo, pool, _dir) = setup().await;
        let mut input = new_account("Checking");
        input.account_number = Some("  DE89 3704 0044 0532 0130 00 ".to_string());
        let account = repo.create(input).await.unwrap();
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some("DE89 3704 0044 0532 0130 00")
        );

        let mut blank = new_account("Blank");
        blank.account_number = Some("   ".to_string());
        let blank = repo.create(blank).await.unwrap();
        assert_eq!(stored_account_number(&pool, &blank.id), None);
    }

    #[tokio::test]
    async fn update_without_account_number_keeps_the_stored_one() {
        let (repo, pool, _dir) = setup().await;
        let mut input = new_account("Checking");
        input.account_number = Some("NL91ABNA0417164300".to_string());
        let account = repo.create(input).await.unwrap();

        let updated = repo
            .update(update_with_number(&account, None))
            .await
            .unwrap();
        assert_eq!(
            updated.account_number.as_deref(),
            Some("NL91ABNA0417164300")
        );
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some("NL91ABNA0417164300")
        );
    }

    #[tokio::test]
    async fn clearing_the_review_mark_keeps_metadata_changed_since_the_page_loaded() {
        let (repo, pool, _dir) = setup().await;
        let mut input = new_account("Brokerage");
        input.meta = Some(r#"{"pending_review":true,"raw_type":"TFSA"}"#.to_string());
        let loaded = repo.create(input).await.unwrap();

        // Another tab or device changes the metadata after the review page loaded.
        let mut newer = update_with_number(&loaded, None);
        newer.meta = Some(r#"{"pending_review":true,"raw_type":"TFSA","cost":"FIFO"}"#.into());
        repo.update(newer).await.unwrap();

        // The review saves what it loaded, without metadata, asking for the mark's removal.
        let mut review = update_with_number(&loaded, None);
        review.meta = None;
        review.clear_pending_review = true;
        let reviewed = repo.update(review).await.unwrap();

        let stored: serde_json::Value =
            serde_json::from_str(reviewed.meta.as_deref().unwrap()).unwrap();
        assert_eq!(
            stored,
            serde_json::json!({ "raw_type": "TFSA", "cost": "FIFO" })
        );
        let mut conn = get_connection(&pool).unwrap();
        let row_meta: Option<String> = accounts_dsl::accounts
            .find(&loaded.id)
            .select(accounts_dsl::meta)
            .first(&mut conn)
            .unwrap();
        assert_eq!(row_meta, reviewed.meta);
    }

    #[test]
    fn metadata_without_a_mark_is_left_as_stored() {
        let plain = Some(r#"{ "raw_type": "TFSA" }"#.to_string());
        assert_eq!(without_pending_review(plain.clone()), plain);
        let not_an_object = Some("[1,2]".to_string());
        assert_eq!(without_pending_review(not_an_object.clone()), not_an_object);
        assert_eq!(without_pending_review(None), None);
    }

    #[tokio::test]
    async fn update_saves_the_trimmed_account_number() {
        let (repo, pool, _dir) = setup().await;
        let account = repo.create(new_account("Checking")).await.unwrap();

        let updated = repo
            .update(update_with_number(&account, Some("  ••4100 ")))
            .await
            .unwrap();
        assert_eq!(updated.account_number.as_deref(), Some("••4100"));
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some("••4100")
        );
    }

    #[tokio::test]
    async fn blank_account_number_clears_the_stored_one() {
        let (repo, pool, _dir) = setup().await;
        let mut input = new_account("Checking");
        input.account_number = Some("NL91ABNA0417164300".to_string());
        let account = repo.create(input).await.unwrap();

        let updated = repo
            .update(update_with_number(&account, Some("  ")))
            .await
            .unwrap();
        assert_eq!(updated.account_number, None);
        assert_eq!(stored_account_number(&pool, &account.id), None);
    }

    #[tokio::test]
    async fn synced_account_keeps_its_broker_number() {
        let (repo, pool, _dir) = setup().await;
        let mut input = new_account("Brokerage");
        input.provider = Some("SNAPTRADE".to_string());
        input.provider_account_id = Some("broker-acc-1".to_string());
        input.account_number = Some(" BRK-0001 ".to_string());
        let account = repo.create(input).await.unwrap();
        // Create leaves the broker's value as sent.
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some(" BRK-0001 ")
        );

        let too_long = "9".repeat(80);
        for sent in ["NEW-NUMBER", "", too_long.as_str()] {
            let updated = repo
                .update(update_with_number(&account, Some(sent)))
                .await
                .unwrap();
            assert_eq!(updated.account_number.as_deref(), Some(" BRK-0001 "));
        }
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some(" BRK-0001 ")
        );
    }

    #[tokio::test]
    async fn too_long_manual_account_number_is_rejected() {
        let (repo, pool, _dir) = setup().await;
        let too_long = "9".repeat(65);

        let mut input = new_account("Too long");
        input.account_number = Some(too_long.clone());
        assert!(repo.create(input).await.is_err());

        let mut input = new_account("Checking");
        input.account_number = Some("1234".to_string());
        let account = repo.create(input).await.unwrap();
        assert!(repo
            .update(update_with_number(&account, Some(&too_long)))
            .await
            .is_err());
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some("1234")
        );
    }

    #[tokio::test]
    async fn unchanged_legacy_number_does_not_block_a_status_update() {
        let (repo, pool, _dir) = setup().await;
        let account = repo.create(new_account("Checking")).await.unwrap();
        // Before the cap, the API and add-ons could store any length.
        let legacy = "9".repeat(80);
        diesel::update(accounts_dsl::accounts.find(&account.id))
            .set(accounts_dsl::account_number.eq(&legacy))
            .execute(&mut get_connection(&pool).unwrap())
            .unwrap();

        // Archive and Hide send the whole account back, number unchanged.
        let mut archive = update_with_number(&account, Some(&legacy));
        archive.is_archived = Some(true);
        let archived = repo.update(archive).await.unwrap();
        assert!(archived.is_archived);
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some(legacy.as_str())
        );

        // A changed number still has to fit.
        let changed = "8".repeat(80);
        assert!(repo
            .update(update_with_number(&account, Some(&changed)))
            .await
            .is_err());
        assert_eq!(
            stored_account_number(&pool, &account.id).as_deref(),
            Some(legacy.as_str())
        );
    }

    #[tokio::test]
    async fn missing_accounting_settings_resolve_to_defaults() {
        let (repo, pool, _dir) = setup().await;
        insert_account_without_settings(&pool, "acc-missing-settings");

        let setting = repo
            .get_by_id("acc-missing-settings")
            .unwrap()
            .accounting_settings()
            .unwrap();
        assert_eq!(setting.cost_basis_method, CostBasisMethod::Fifo);
        assert_eq!(setting.cost_basis_profile, CostBasisProfile::Generic);
        assert_eq!(setting.pooling_scope, PoolingScope::Account);
        assert_eq!(setting.settings_json, "{}");
    }

    #[tokio::test]
    async fn unreadable_accounting_settings_fail_their_account_alone() {
        let (repo, pool, _dir) = setup().await;
        insert_account_without_settings(&pool, "acc-readable");
        insert_account_without_settings(&pool, "acc-unreadable");
        let mut conn = get_connection(&pool).unwrap();
        diesel::sql_query(
            "UPDATE accounts SET meta = '{\"accounting\":{\"costBasisMethod\":\"ACB\"}}'
             WHERE id = 'acc-unreadable'",
        )
        .execute(&mut conn)
        .unwrap();

        // The read the portfolio job makes: a code this version does not know
        // fails that account's settings, not the read or another account's.
        let listed = repo.list(None, None, None).unwrap();
        let settings = |account_id: &str| {
            listed
                .iter()
                .find(|account| account.id == account_id)
                .unwrap()
                .accounting_settings()
        };
        assert_eq!(
            settings("acc-readable").unwrap().cost_basis_method,
            CostBasisMethod::Fifo
        );
        assert!(settings("acc-unreadable").is_err());
    }

    #[tokio::test]
    async fn explicit_accounting_settings_round_trip() {
        let (repo, pool, _dir) = setup().await;
        insert_account_without_settings(&pool, "acc-explicit-settings");

        let mut conn = get_connection(&pool).unwrap();
        diesel::sql_query(
            "UPDATE accounts
             SET meta = '{\"accounting\":{\"costBasisMethod\":\"LIFO\",\"costBasisProfile\":\"CANADA_ACB\",\"poolingScope\":\"PORTFOLIO\",\"lotSelectionStrategy\":\"HIGHEST_COST\",\"settingsJson\":{\"source\":\"test\"},\"createdAt\":\"2026-01-01T00:00:00.000Z\",\"updatedAt\":\"2026-01-02T00:00:00.000Z\"}}'
             WHERE id = 'acc-explicit-settings'",
        )
        .execute(&mut conn)
        .unwrap();

        let setting = repo
            .get_by_id("acc-explicit-settings")
            .unwrap()
            .accounting_settings()
            .unwrap();
        assert_eq!(setting.cost_basis_method, CostBasisMethod::Lifo);
        assert_eq!(setting.cost_basis_profile, CostBasisProfile::CanadaAcb);
        assert_eq!(setting.pooling_scope, PoolingScope::Portfolio);
        assert_eq!(
            setting.lot_selection_strategy,
            Some(LotSelectionStrategy::HighestCost)
        );
        assert_eq!(setting.settings_json, "{\"source\":\"test\"}");
    }

    #[tokio::test]
    async fn rebind_detach_and_backfill_preserve_permanent_identity_and_clear_cursors() {
        let (repo, pool, _dir) = setup().await;

        let mut initial = new_account("My Retirement");
        initial.group = Some("Retirement".to_string());
        initial.provider = Some("SNAPTRADE".to_string());
        initial.provider_account_id = Some("old-prov-1".to_string());
        initial.meta = Some(
            serde_json::json!({
                "pending_review": true,
                "brokerage_authorization": "auth-old",
                "includeIn": { "spending": false }
            })
            .to_string(),
        );
        let created = repo.create(initial).await.unwrap();
        let permanent_id = created.id.clone();

        // Seed a local broker fetch cursor for this account.
        {
            let mut conn = get_connection(&pool).unwrap();
            diesel::sql_query(
                "INSERT INTO brokers_sync_state (account_id, provider, last_successful_at, sync_status, created_at, updated_at) \
                 VALUES (?, 'SNAPTRADE', '2026-12-01T00:00:00Z', 'SUCCESS', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .bind::<diesel::sql_types::Text, _>(&permanent_id)
            .execute(&mut conn)
            .unwrap();
        }

        // Backfill ignores mismatched expected_provider_account_id.
        let skipped = repo
            .backfill_broker_identity(
                &permanent_id,
                "wrong-prov-id",
                Some("inst-wrong".to_string()),
            )
            .await
            .unwrap();
        assert_eq!(skipped.institution_account_id(), None);

        // Backfill missing institution_account_id into meta locally without
        // disturbing cursor or emitting a sync outbox event / LWW metadata row.
        let backfilled = repo
            .backfill_broker_identity(&permanent_id, "old-prov-1", Some("inst-acc-42".to_string()))
            .await
            .unwrap();
        assert_eq!(
            backfilled.institution_account_id().as_deref(),
            Some("inst-acc-42")
        );
        {
            let mut conn = get_connection(&pool).unwrap();
            let cursor_count: i64 = brokers_sync_state::table
                .filter(brokers_sync_state::account_id.eq(&permanent_id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(cursor_count, 1, "backfill must not clear broker cursor");
            let outbox_count: i64 = crate::schema::sync_outbox::table
                .filter(crate::schema::sync_outbox::entity_id.eq(&permanent_id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(
                outbox_count, 0,
                "background backfill must stay local and emit zero sync outbox events"
            );
            let meta_count: i64 = sync_entity_metadata::table
                .filter(sync_entity_metadata::entity_id.eq(&permanent_id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(
                meta_count, 0,
                "background backfill must not bump LWW sync metadata"
            );
        }

        // Normal user update (even with explicit institution_account_id: null or forged
        // ownership_kind) preserves stored institution_account_id and ownership.
        let renamed = repo
            .update(AccountUpdate {
                id: Some(permanent_id.clone()),
                name: "Renamed Retirement".to_string(),
                account_type: backfilled.account_type.clone(),
                group: Some(Some("Tax-Free".to_string())),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: Some(
                    serde_json::json!({
                        "includeIn": { "spending": false },
                        "institution_account_id": null,
                        "ownership_kind": "JOINT"
                    })
                    .to_string(),
                ),
                provider: None,
                provider_account_id: None,
                is_archived: Some(true),
                tracking_mode: None,
                clear_pending_review: false,
            })
            .await
            .unwrap();
        assert_eq!(
            renamed.institution_account_id().as_deref(),
            Some("inst-acc-42")
        );
        assert_eq!(renamed.ownership_kind(), AccountOwnershipKind::Personal);
        assert!(renamed.is_archived);

        // Rebind to a new SnapTrade provider_account_id: keeps permanent ID,
        // name, group, includeIn/accounting meta, reactivates archived account,
        // updates authorization, removes pending_review, and clears stale cursor.
        let rebound = repo
            .rebind_broker_account(
                &permanent_id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "new-prov-2".to_string(),
                    institution_account_id: Some("inst-acc-42".to_string()),
                    brokerage_authorization: Some("auth-new".to_string()),
                    platform_id: None,
                    account_number: Some("****4242".to_string()),
                    reactivate_if_archived: true,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(rebound.id, permanent_id);
        assert_eq!(rebound.name, "Renamed Retirement");
        assert_eq!(rebound.group.as_deref(), Some("Tax-Free"));
        assert!(!rebound.is_archived);
        assert_eq!(rebound.provider_account_id.as_deref(), Some("new-prov-2"));
        assert_eq!(rebound.account_number.as_deref(), Some("****4242"));
        assert_eq!(
            rebound.institution_account_id().as_deref(),
            Some("inst-acc-42")
        );
        let meta_val: serde_json::Value =
            serde_json::from_str(rebound.meta.as_deref().unwrap()).unwrap();
        assert_eq!(meta_val["brokerage_authorization"], "auth-new");
        assert!(meta_val.get("pending_review").is_none());
        assert_eq!(meta_val["includeIn"]["spending"], false);

        {
            let mut conn = get_connection(&pool).unwrap();
            let cursor_count: i64 = brokers_sync_state::table
                .filter(brokers_sync_state::account_id.eq(&permanent_id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(cursor_count, 0, "rebind must clear stale broker cursor");
        }

        // Detach clears provider_account_id while retaining provider and meta identity.
        let detached = repo.detach_broker_account(&permanent_id).await.unwrap();
        assert_eq!(detached.provider.as_deref(), Some("SNAPTRADE"));
        assert_eq!(detached.provider_account_id, None);
        assert_eq!(
            detached.institution_account_id().as_deref(),
            Some("inst-acc-42")
        );
    }

    #[tokio::test]
    async fn rebind_rejects_legacy_partner_and_enforces_single_owner_binding() {
        let (repo, pool, _dir) = setup().await;

        let mut partner = new_account("Partner TFSA");
        partner.meta =
            Some(serde_json::json!({ "owner": { "is_own_account": false } }).to_string());
        let partner = repo.create(partner).await.unwrap();
        assert_eq!(
            partner.ownership_kind(),
            AccountOwnershipKind::LegacyPartner
        );

        // An ordinary AccountUpdate attempting to forge ownership_kind or owner cannot bypass
        // the LegacyPartner guard.
        let updated_partner = repo
            .update(AccountUpdate {
                id: Some(partner.id.clone()),
                name: "Partner TFSA Renamed".to_string(),
                account_type: partner.account_type.clone(),
                group: None,
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: Some(
                    serde_json::json!({
                        "ownership_kind": "PERSONAL",
                        "owner": { "is_own_account": true }
                    })
                    .to_string(),
                ),
                provider: None,
                provider_account_id: None,
                is_archived: None,
                tracking_mode: None,
                clear_pending_review: false,
            })
            .await
            .unwrap();
        assert_eq!(
            updated_partner.ownership_kind(),
            AccountOwnershipKind::LegacyPartner
        );

        let err = repo
            .rebind_broker_account(
                &partner.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "prov-x".to_string(),
                    institution_account_id: None,
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .expect_err("must refuse rebinding legacy partner account");
        assert!(matches!(err, Error::Validation(_)));

        let mut holder = new_account("Existing Holder");
        holder.provider = Some("SNAPTRADE".to_string());
        holder.provider_account_id = Some("prov-shared".to_string());
        let holder = repo.create(holder).await.unwrap();

        let target = repo.create(new_account("Manual Target")).await.unwrap();
        {
            let mut conn = get_connection(&pool).unwrap();
            diesel::sql_query(
                "INSERT INTO brokers_sync_state (account_id, provider, last_successful_at, sync_status, created_at, updated_at) \
                 VALUES (?, 'SNAPTRADE', '2026-12-01T00:00:00Z', 'SUCCESS', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .bind::<diesel::sql_types::Text, _>(&holder.id)
            .execute(&mut conn)
            .unwrap();
        }

        let conflict = repo
            .rebind_broker_account(
                &target.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "prov-shared".to_string(),
                    institution_account_id: None,
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .expect_err("must reject duplicate active provider_account_id");
        assert!(matches!(
            conflict,
            Error::Database(DatabaseError::UniqueViolation(_))
        ));

        let bound = repo
            .rebind_broker_account(
                &target.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "prov-shared".to_string(),
                    institution_account_id: Some("U12345".to_string()),
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(bound.provider_account_id.as_deref(), Some("prov-shared"));
        assert_eq!(bound.institution_account_id().as_deref(), Some("U12345"));

        let displaced = repo.get_by_id(&holder.id).unwrap();
        assert_eq!(displaced.provider_account_id, None);
        assert_eq!(displaced.provider.as_deref(), Some("SNAPTRADE"));
        {
            let mut conn = get_connection(&pool).unwrap();
            let holder_cursor: i64 = brokers_sync_state::table
                .filter(brokers_sync_state::account_id.eq(&holder.id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(holder_cursor, 0);
        }
    }
}
