//! Storage adapter for `wealthfolio-spending::settings`.
//! Backed by the existing `app_settings` k/v table.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use diesel::prelude::*;

use crate::db::{get_connection, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::schema::accounts;
use crate::schema::app_settings::dsl::*;
use crate::settings::model::AppSettingDB;
use wealthfolio_core::errors::Result as CoreResult;
use wealthfolio_spending::settings::{SpendingSettingsRepositoryTrait, SETTING_KEY_ACCOUNT_IDS};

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

    async fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.set_settings(vec![(key.to_string(), value.to_string())])
            .await
    }

    async fn set_settings(&self, values: Vec<(String, String)>) -> Result<()> {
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
                    if row.setting_key
                        == wealthfolio_spending::settings::SETTING_KEY_EXCLUDED_CATEGORY_IDS
                    {
                        row.setting_value = super::category_merge::normalize_exclusions(
                            tx.conn(),
                            &row.setting_value,
                        )?;
                    }
                    diesel::replace_into(app_settings)
                        .values(&row)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    if row.setting_key == SETTING_KEY_ACCOUNT_IDS {
                        row.setting_value =
                            spending_account_ids_for_sync(tx.conn(), &row.setting_value)?;
                    }
                    tx.update(&row)?;
                }
                Ok(())
            })
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        Ok(())
    }
}

/// Each device has its own id for a broker account, so the Spending list
/// names broker accounts by their broker account id on the way to paired
/// devices, and each device turns that back into its own id.
const BROKER_ACCOUNT_PREFIX: &str = "broker-account:";

fn spending_account_ids_for_sync(conn: &mut SqliteConnection, value: &str) -> CoreResult<String> {
    let Ok(ids) = serde_json::from_str::<Vec<String>>(value) else {
        return Ok(value.to_string());
    };
    let broker_ids: HashMap<String, Option<String>> = accounts::table
        .filter(accounts::id.eq_any(&ids))
        .select((accounts::id, accounts::provider_account_id))
        .load(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .collect();
    let mut synced = Vec::with_capacity(ids.len());
    for account_id in ids {
        let broker_id = broker_ids.get(&account_id).and_then(Option::as_deref);
        if let Some(broker_id) = broker_id.filter(|id| !id.trim().is_empty()) {
            if !crate::accounts::lifecycle::is_restored_account(conn, &account_id)? {
                synced.push(format!("{BROKER_ACCOUNT_PREFIX}{broker_id}"));
                continue;
            }
        }
        synced.push(account_id);
    }
    Ok(serde_json::to_string(&unique(synced))?)
}

/// A broker account this device lacks, or holds more than one copy of, is left
/// out: broker sync adds a card to Spending when it creates this device's copy.
pub(crate) fn spending_account_ids_from_sync(
    conn: &mut SqliteConnection,
    value: &str,
) -> CoreResult<String> {
    let Ok(ids) = serde_json::from_str::<Vec<String>>(value) else {
        return Ok(value.to_string());
    };
    let mut local = Vec::with_capacity(ids.len());
    for entry in ids {
        let Some(broker_id) = entry.strip_prefix(BROKER_ACCOUNT_PREFIX) else {
            if !crate::accounts::lifecycle::retired_account(conn, &entry)? {
                local.push(entry);
            }
            continue;
        };
        let copies: Vec<String> = accounts::table
            .filter(accounts::provider_account_id.eq(broker_id))
            .select(accounts::id)
            .limit(2)
            .load(conn)
            .map_err(StorageError::from)?;
        if let [account_id] = copies.as_slice() {
            // Broker-keyed legacy settings belong to the initial lifetime.
            if !crate::accounts::lifecycle::is_restored_account(conn, account_id)? {
                local.push(account_id.clone());
            }
        }
    }
    Ok(serde_json::to_string(&unique(local))?)
}

fn unique(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_pool, init, run_migrations, write_actor::spawn_writer, TestDir};
    use crate::schema::sync_outbox;
    use crate::sync::app_sync::AppSyncRepository;
    use wealthfolio_core::sync::{SyncEntity, SyncOperation};

    fn setup_db() -> (Arc<DbPool>, WriteHandle, TestDir) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = init(&dir.path().to_string_lossy()).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let writer = spawn_writer(pool.as_ref().clone()).expect("spawn writer");
        (pool, writer, dir)
    }

    fn insert_broker_card(pool: &DbPool, account_id: &str, broker_account_id: &str) {
        let mut conn = get_connection(pool).expect("conn");
        diesel::sql_query(format!(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('{account_id}', 'Card', 'CREDIT_CARD', 'USD', 0, 1, CURRENT_TIMESTAMP, \
             CURRENT_TIMESTAMP, 'SNAPTRADE', '{broker_account_id}', 0, 'TRANSACTIONS')"
        ))
        .execute(&mut conn)
        .expect("insert broker card");
    }

    fn stored_account_ids(pool: &DbPool) -> Vec<String> {
        let mut conn = get_connection(pool).expect("conn");
        let value = app_settings
            .find(SETTING_KEY_ACCOUNT_IDS)
            .select(setting_value)
            .first::<String>(&mut conn)
            .expect("spending accounts");
        serde_json::from_str(&value).expect("account ids")
    }

    #[tokio::test]
    async fn spending_accounts_reach_the_paired_devices_own_broker_cards() {
        // Each device made its own copy of the broker cards, under its own ids.
        let (receiver_pool, receiver_writer, _receiver_dir) = setup_db();
        insert_broker_card(&receiver_pool, "receiver-card", "card-1");
        SpendingSettingsRepository::new(receiver_pool.clone(), receiver_writer.clone())
            .set_setting(SETTING_KEY_ACCOUNT_IDS, r#"["checking","receiver-card"]"#)
            .await
            .expect("receiver's list");

        let (pool, writer, _dir) = setup_db();
        insert_broker_card(&pool, "sender-card", "card-1");
        insert_broker_card(&pool, "sender-card-2", "card-2");
        let ids = r#"["checking","sender-card","sender-card-2"]"#;
        SpendingSettingsRepository::new(pool.clone(), writer)
            .set_setting(SETTING_KEY_ACCOUNT_IDS, ids)
            .await
            .expect("sender's list");
        assert_eq!(
            stored_account_ids(&pool),
            ["checking", "sender-card", "sender-card-2"]
        );

        let payload: serde_json::Value = {
            let mut conn = get_connection(&pool).expect("conn");
            let payload = sync_outbox::table
                .select(sync_outbox::payload)
                .first::<String>(&mut conn)
                .expect("outbox row");
            serde_json::from_str(&payload).expect("payload")
        };
        AppSyncRepository::new(receiver_pool.clone(), receiver_writer)
            .apply_remote_event_lww(
                SyncEntity::SpendingSetting,
                SETTING_KEY_ACCOUNT_IDS.to_string(),
                SyncOperation::Update,
                "spending-accounts-event".to_string(),
                "2099-01-01T00:00:00Z".to_string(),
                1,
                payload,
            )
            .await
            .expect("apply spending accounts");

        // The receiver lacks card-2 until its own broker sync creates it.
        assert_eq!(
            stored_account_ids(&receiver_pool),
            ["checking", "receiver-card"]
        );
    }
}
