//! Storage adapter for `wealthfolio-spending::settings`.
//! Backed by the existing `app_settings` k/v table and the accounts.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use diesel::prelude::*;

use crate::accounts::AccountDB;
use crate::db::{get_connection, write_actor::DbWriteTx, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::schema::accounts;
use crate::schema::app_settings::dsl::*;
use crate::settings::model::AppSettingDB;
use wealthfolio_core::accounts::{is_spending_account_type, meta_with_spending_choice, Account};
use wealthfolio_core::errors::Result as CoreResult;
use wealthfolio_spending::settings::SpendingSettingsRepositoryTrait;

pub struct SpendingSettingsRepository {
    pool: Arc<DbPool>,
    writer: WriteHandle,
}

impl SpendingSettingsRepository {
    pub fn new(pool: Arc<DbPool>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }
}

#[async_trait]
impl SpendingSettingsRepositoryTrait for SpendingSettingsRepository {
    async fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let mut conn = get_connection(&self.pool).map_err(|e| anyhow::anyhow!(e))?;
        let value = app_settings
            .filter(setting_key.eq(key))
            .select(setting_value)
            .first::<String>(&mut conn)
            .optional()
            .map_err(StorageError::from)
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(value)
    }

    async fn included_account_ids(&self) -> Result<Vec<String>> {
        let mut conn = get_connection(&self.pool).map_err(|e| anyhow::anyhow!(e))?;
        let stored = accounts::table
            .select(AccountDB::as_select())
            .order((accounts::name.asc(), accounts::id.asc()))
            .load::<AccountDB>(&mut conn)
            .map_err(StorageError::from)
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(stored
            .into_iter()
            .map(Account::from)
            .filter(Account::is_included_in_spending)
            .map(|account| account.id)
            .collect())
    }

    async fn save(
        &self,
        values: Vec<(String, String)>,
        included_account_ids: Option<Vec<String>>,
    ) -> Result<()> {
        let rows: Vec<AppSettingDB> = values
            .into_iter()
            .map(|(key, value)| AppSettingDB {
                setting_key: key,
                setting_value: value,
            })
            .collect();
        self.writer
            .exec_tx(move |tx| {
                for mut row in rows {
                    if let Some(taxonomy) =
                        super::category_merge::exclusion_taxonomy(&row.setting_key)
                    {
                        row.setting_value = super::category_merge::normalize_exclusions(
                            tx.conn(),
                            taxonomy,
                            &row.setting_value,
                        )?;
                    }
                    diesel::replace_into(app_settings)
                        .values(&row)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.update(&row)?;
                }
                if let Some(included) = included_account_ids {
                    save_included_accounts(tx, &included)?;
                }
                Ok(())
            })
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(())
    }
}

/// Stores the Spending choice on each account it changes for, so paired devices
/// get one account change per choice.
fn save_included_accounts(tx: &mut DbWriteTx<'_>, included: &[String]) -> CoreResult<()> {
    let stored = accounts::table
        .select(AccountDB::as_select())
        .load::<AccountDB>(tx.conn())
        .map_err(StorageError::from)?;
    for mut row in stored {
        let account = Account::from(row.clone());
        let include = included.contains(&account.id);
        if !is_spending_account_type(&account.account_type)
            || account.is_included_in_spending() == include
        {
            continue;
        }
        row.meta = Some(meta_with_spending_choice(row.meta.as_deref(), include));
        row.updated_at = chrono::Utc::now().naive_utc();
        diesel::update(accounts::table.find(&row.id))
            .set(&row)
            .execute(tx.conn())
            .map_err(StorageError::from)?;
        tx.update(&row)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use diesel::connection::SimpleConnection;

    use super::*;
    use crate::db::{create_pool, init, run_migrations, write_actor::spawn_writer, TestDir};
    use crate::schema::sync_outbox;
    use crate::sync::app_sync::AppSyncRepository;
    use wealthfolio_core::sync::{SyncEntity, SyncOperation};

    const MIGRATION: &str =
        include_str!("../../migrations/2026-12-23-000001_spending_on_account/up.sql");

    struct Device {
        pool: Arc<DbPool>,
        writer: WriteHandle,
        settings: SpendingSettingsRepository,
        _dir: TestDir,
    }

    impl Device {
        fn new() -> Self {
            std::env::set_var("CONNECT_API_URL", "http://test.local");
            let dir = TestDir::new();
            let db_path = init(&dir.path().to_string_lossy()).expect("init db");
            run_migrations(&db_path).expect("migrate db");
            let pool = create_pool(&db_path).expect("create pool");
            let writer = spawn_writer(pool.as_ref().clone()).expect("spawn writer");
            Self {
                settings: SpendingSettingsRepository::new(pool.clone(), writer.clone()),
                pool,
                writer,
                _dir: dir,
            }
        }

        fn execute(&self, sql: &str) {
            let mut conn = get_connection(&self.pool).expect("conn");
            conn.batch_execute(sql).expect("execute");
        }

        fn add_account(&self, account_id: &str, account_type: &str, broker_id: Option<&str>) {
            let broker_id = broker_id.map_or("NULL".to_string(), |value| format!("'{value}'"));
            self.execute(&format!(
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
                 created_at, updated_at, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('{account_id}', '{account_id}', '{account_type}', 'USD', 0, 1, \
                 CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, {broker_id}, 0, 'TRANSACTIONS')"
            ));
        }

        fn meta(&self, account_id: &str) -> Option<String> {
            accounts::table
                .find(account_id)
                .select(accounts::meta)
                .first(&mut get_connection(&self.pool).expect("conn"))
                .expect("meta")
        }

        async fn included(&self) -> Vec<String> {
            self.settings.included_account_ids().await.expect("ids")
        }

        async fn include(&self, ids: &[&str]) {
            let ids = ids.iter().map(|value| value.to_string()).collect();
            self.settings.save(vec![], Some(ids)).await.expect("save");
        }

        /// The queued account changes, as account id and payload.
        fn account_events(&self) -> Vec<(String, serde_json::Value)> {
            sync_outbox::table
                .filter(sync_outbox::entity.eq("account"))
                .order(sync_outbox::created_at.asc())
                .select((sync_outbox::entity_id, sync_outbox::payload))
                .load::<(String, String)>(&mut get_connection(&self.pool).expect("conn"))
                .expect("outbox")
                .into_iter()
                .map(|(key, payload)| (key, serde_json::from_str(&payload).expect("payload")))
                .collect()
        }
    }

    #[tokio::test]
    async fn saving_writes_only_the_accounts_whose_choice_changes() {
        let device = Device::new();
        for (account_id, account_type) in [
            ("card", "CREDIT_CARD"),
            ("checking", "CASH"),
            ("brokerage", "SECURITIES"),
        ] {
            device.add_account(account_id, account_type, None);
        }
        assert_eq!(device.included().await, ["card", "checking"]);

        device.include(&["checking", "brokerage", "deleted"]).await;
        assert_eq!(device.included().await, ["checking"]);
        assert_eq!(device.meta("checking"), None);
        assert_eq!(device.meta("brokerage"), None);
        let events = device.account_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "card");

        device.include(&["checking"]).await;
        assert_eq!(device.account_events().len(), 1);
    }

    #[tokio::test]
    async fn a_choice_reaches_paired_devices_for_manual_and_broker_accounts() {
        let sender = Device::new();
        let receiver = Device::new();
        // An older device can hold its own copy of a broker account, under its own id.
        sender.add_account("sender-card", "CREDIT_CARD", Some("broker-card"));
        receiver.add_account("receiver-card", "CREDIT_CARD", Some("broker-card"));
        for device in [&sender, &receiver] {
            device.add_account("checking", "CASH", None);
        }

        sender.include(&[]).await;
        let sync = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        for (seq, (account_id, payload)) in sender.account_events().into_iter().enumerate() {
            sync.apply_remote_event_lww(
                SyncEntity::Account,
                account_id,
                SyncOperation::Update,
                format!("event-{seq}"),
                "2099-01-01T00:00:00Z".to_string(),
                seq as i64 + 1,
                payload,
            )
            .await
            .expect("apply account");
        }
        assert!(receiver.included().await.is_empty());
    }

    #[tokio::test]
    async fn migration_keeps_the_accounts_that_were_in_spending() {
        let kept = r#"{"accounting":{"costBasisMethod":"FIFO"},"allocation":{"cashCategoryId":"FIXED_INCOME"}}"#;
        for (list, expected) in [
            (Some(r#"["listed","gone"]"#), vec!["listed"]),
            (Some("[]"), vec![]),
            (Some("damaged"), vec![]),
            (None, vec![]),
        ] {
            let device = Device::new();
            for account_id in ["listed", "unlisted", "no-meta", "empty", "damaged"] {
                device.add_account(account_id, "CASH", None);
            }
            device.add_account("brokerage", "SECURITIES", None);
            device.execute(&format!(
                "UPDATE accounts SET meta = '{kept}' WHERE id IN ('listed', 'unlisted', 'brokerage');
                 UPDATE accounts SET meta = '' WHERE id = 'empty';
                 UPDATE accounts SET meta = '{{' WHERE id = 'damaged';"
            ));
            if let Some(list) = list {
                device.execute(&format!(
                    "INSERT INTO app_settings VALUES ('spending.account_ids', '{list}')"
                ));
            }

            device.execute(MIGRATION);

            assert_eq!(device.included().await, expected, "list {list:?}");
            let unlisted: serde_json::Value =
                serde_json::from_str(&device.meta("unlisted").expect("meta")).expect("json");
            assert_eq!(unlisted["accounting"]["costBasisMethod"], "FIFO");
            assert_eq!(unlisted["allocation"]["cashCategoryId"], "FIXED_INCOME");
            assert_eq!(device.meta("brokerage").as_deref(), Some(kept));
            let left = device.settings.get_setting("spending.account_ids").await;
            assert_eq!(left.expect("setting"), None);
        }
    }
    #[tokio::test]
    async fn migration_lets_unused_spending_start_with_every_active_account() {
        for (list, expected) in [
            (None, vec!["card", "checking"]),
            (Some("[]"), vec!["card", "checking"]),
            // Turned off after use: the choices are kept.
            (Some(r#"["checking"]"#), vec!["checking"]),
        ] {
            let device = Device::new();
            device.add_account("checking", "CASH", None);
            device.add_account("card", "CREDIT_CARD", None);
            device.add_account("hidden", "CASH", None);
            device.execute(
                "UPDATE accounts SET is_active = 0 WHERE id = 'hidden';
                 UPDATE app_settings SET setting_value = 'false' \
                 WHERE setting_key = 'spending.enabled';",
            );
            if let Some(list) = list {
                device.execute(&format!(
                    "INSERT INTO app_settings VALUES ('spending.account_ids', '{list}')"
                ));
            }

            device.execute(MIGRATION);

            assert_eq!(device.included().await, expected, "list {list:?}");
        }
    }
}
