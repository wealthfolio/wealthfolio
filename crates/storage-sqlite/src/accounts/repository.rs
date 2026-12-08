use async_trait::async_trait;
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use std::sync::Arc;

use super::lifecycle;
use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::accounts;
use crate::schema::accounts::dsl::*;

use super::model::AccountDB;
use wealthfolio_core::accounts::{
    normalize_account_number, Account, AccountRepositoryTrait, AccountUpdate, DeletedBrokerAccount,
    NewAccount, PENDING_REVIEW_META_KEY,
};
use wealthfolio_core::errors::{DatabaseError, Error, Result};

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

        let result = self
            .writer
            .exec_tx(move |tx| {
                let mut account_db: AccountDB = new_account.into();
                if !lifecycle::prepare_import(tx, &mut account_db)? {
                    return Ok(None);
                }
                // Another device's edit can add this broker account after broker
                // sync checked for it; refuse a second copy.
                if let Some(broker_id) = account_db.provider_account_id.as_deref() {
                    let copies: i64 = accounts
                        .filter(provider_account_id.eq(broker_id))
                        .count()
                        .get_result(tx.conn())
                        .map_err(StorageError::from)?;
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

                Ok(Some(account))
            })
            .await?;
        result.ok_or_else(|| {
            DatabaseError::UniqueViolation("Broker account is already known".into()).into()
        })
    }

    async fn update(&self, account_update: AccountUpdate) -> Result<Account> {
        account_update.validate()?;

        // Capture which optional fields were explicitly set before conversion
        let is_archived_provided = account_update.is_archived.is_some();
        let tracking_mode_provided = account_update.tracking_mode.is_some();
        let group_provided = account_update.group.is_some();
        let clear_pending_review = account_update.clear_pending_review;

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
                account_db.provider_account_id = existing.provider_account_id;
                account_db.platform_id = existing.platform_id;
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
                if account_db.meta.is_none() {
                    account_db.meta = existing.meta;
                }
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

    fn list_deleted_broker_accounts(&self) -> Result<Vec<DeletedBrokerAccount>> {
        let mut conn = get_connection(&self.pool)?;
        lifecycle::deleted_accounts(&mut conn)
    }

    async fn restore_broker_account(&self, deleted_id: &str) -> Result<Account> {
        let deleted_id = deleted_id.to_string();
        self.writer
            .exec_tx(move |tx| lifecycle::restore(tx, &deleted_id).map(Account::from))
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
        self.writer
            .exec_tx(move |tx| {
                let existing = accounts
                    .find(&id_to_delete_owned)
                    .select(AccountDB::as_select())
                    .first(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;
                if let Some(account) = existing {
                    lifecycle::record_local_delete(tx, &account)?;
                }

                super::delete_account_references(tx.conn(), &id_to_delete_owned)?;
                let affected_rows = diesel::delete(accounts.find(&id_to_delete_owned))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                if affected_rows > 0 {
                    tx.delete::<AccountDB>(id_to_delete_owned);
                }
                Ok(affected_rows)
            })
            .await
    }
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
            platform_id: account.platform_id.clone(),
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
    async fn broker_import_skips_deleted_account_until_explicit_restore() {
        let (repo, _pool, _dir) = setup().await;
        let deleted = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        repo.delete(&deleted.id).await.unwrap();

        assert!(matches!(
            repo.create(broker_account("Brokerage", "broker-1")).await,
            Err(Error::Database(DatabaseError::UniqueViolation(_)))
        ));
        assert_eq!(
            repo.list_deleted_broker_accounts().unwrap()[0].id,
            deleted.id
        );

        let recreated = repo.restore_broker_account(&deleted.id).await.unwrap();
        assert!(repo.list_deleted_broker_accounts().unwrap().is_empty());
        assert_ne!(recreated.id, deleted.id);
    }

    #[tokio::test]
    async fn broker_import_does_not_replace_or_duplicate_a_detached_row() {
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

        assert!(matches!(
            repo.create(broker_account("Brokerage", "broker-1")).await,
            Err(Error::Database(DatabaseError::UniqueViolation(_)))
        ));
        assert_eq!(repo.get_by_id(&detached.id).unwrap().provider, None);
    }

    #[tokio::test]
    async fn broker_rebind_keeps_a_restored_row_detached_without_creating_a_duplicate() {
        let (repo, pool, _dir) = setup().await;
        let original = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        repo.delete(&original.id).await.unwrap();
        let restored = repo.restore_broker_account(&original.id).await.unwrap();

        crate::sync::app_sync::AppSyncRepository::new(pool, repo.writer.clone())
            .clear_connect_binding_state()
            .await
            .unwrap();

        assert!(repo.list_deleted_broker_accounts().unwrap().is_empty());
        assert_eq!(repo.get_by_id(&restored.id).unwrap().provider, None);
        assert!(matches!(
            repo.create(broker_account("Brokerage", "broker-1")).await,
            Err(Error::Database(DatabaseError::UniqueViolation(_)))
        ));
        assert!(repo.get_by_id(&original.id).is_err());
    }

    #[tokio::test]
    async fn broker_import_promotes_a_pre_upgrade_tombstone_to_a_restorable_deletion() {
        let (repo, pool, _dir) = setup().await;
        let original = repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .unwrap();
        let mut conn = get_connection(&pool).unwrap();
        diesel::delete(accounts_dsl::accounts.find(&original.id))
            .execute(&mut conn)
            .unwrap();
        diesel::sql_query(
            "INSERT INTO sync_entity_metadata
             (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq)
             VALUES ('account', ?, 'legacy-delete', '2026-01-01T00:00:00Z', 'delete', 1)",
        )
        .bind::<diesel::sql_types::Text, _>(&original.id)
        .execute(&mut conn)
        .unwrap();
        drop(conn);

        assert!(repo
            .create(broker_account("Brokerage", "broker-1"))
            .await
            .is_err());
        assert_eq!(
            repo.list_deleted_broker_accounts().unwrap()[0].id,
            original.id
        );
        assert_ne!(
            repo.restore_broker_account(&original.id).await.unwrap().id,
            original.id
        );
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
}
