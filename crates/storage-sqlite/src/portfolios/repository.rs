use async_trait::async_trait;
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::{portfolio_accounts, portfolios};
use wealthfolio_core::errors::Error;

use super::model::{build_portfolio_with_accounts, PortfolioAccountDB, PortfolioDB};
use wealthfolio_core::errors::Result;
use wealthfolio_core::portfolios::{
    AccountScope, NewPortfolio, PortfolioRepositoryTrait, PortfolioUpdate, PortfolioWithAccounts,
};

pub struct PortfolioRepository {
    pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl PortfolioRepository {
    pub fn new(
        pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        writer: WriteHandle,
    ) -> Self {
        Self { pool, writer }
    }

    fn load_memberships_for_portfolios(
        conn: &mut SqliteConnection,
        portfolio_ids: &[String],
    ) -> Result<Vec<PortfolioAccountDB>> {
        use crate::schema::portfolio_accounts::dsl::*;
        portfolio_accounts
            .filter(portfolio_id.eq_any(portfolio_ids))
            .order((portfolio_id.asc(), sort_order.asc(), account_id.asc()))
            .select(PortfolioAccountDB::as_select())
            .load::<PortfolioAccountDB>(conn)
            .map_err(|e| Error::from(StorageError::from(e)))
    }
}

#[async_trait]
impl PortfolioRepositoryTrait for PortfolioRepository {
    async fn create(&self, new: NewPortfolio) -> Result<PortfolioWithAccounts> {
        self.writer
            .exec_tx(move |tx| {
                let portfolio_id = Uuid::new_v4().to_string();
                let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

                let portfolio_db = PortfolioDB {
                    id: portfolio_id.clone(),
                    name: new.name.clone(),
                    description: new.description.clone(),
                    sort_order: new.sort_order,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                };

                diesel::insert_into(portfolios::table)
                    .values(&portfolio_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                tx.insert(&portfolio_db)?;

                let mut memberships = Vec::new();
                for (i, account_id) in new.account_ids.iter().enumerate() {
                    let membership = PortfolioAccountDB {
                        id: format!("pfm_{}_{}", portfolio_id, account_id),
                        portfolio_id: portfolio_id.clone(),
                        account_id: account_id.clone(),
                        sort_order: i as i32,
                        created_at: now.clone(),
                    };
                    diesel::insert_into(portfolio_accounts::table)
                        .values(&membership)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.insert(&membership)?;
                    memberships.push(membership);
                }

                Ok(build_portfolio_with_accounts(portfolio_db, memberships))
            })
            .await
    }

    async fn update(&self, update: PortfolioUpdate) -> Result<PortfolioWithAccounts> {
        self.writer
            .exec_tx(move |tx| {
                let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

                // Load existing to preserve created_at
                let existing = portfolios::table
                    .find(&update.id)
                    .select(PortfolioDB::as_select())
                    .first::<PortfolioDB>(tx.conn())
                    .map_err(StorageError::from)?;

                let portfolio_db = PortfolioDB {
                    id: update.id.clone(),
                    name: update.name.clone(),
                    description: update.description.clone(),
                    sort_order: update.sort_order,
                    created_at: existing.created_at,
                    updated_at: now.clone(),
                };

                diesel::update(portfolios::table.find(&update.id))
                    .set(&portfolio_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                tx.update(&portfolio_db)?;

                // Remove old memberships and replace
                let old_memberships = portfolio_accounts::table
                    .filter(portfolio_accounts::portfolio_id.eq(&update.id))
                    .select(PortfolioAccountDB::as_select())
                    .load::<PortfolioAccountDB>(tx.conn())
                    .map_err(StorageError::from)?;

                for old in &old_memberships {
                    diesel::delete(
                        portfolio_accounts::table.filter(portfolio_accounts::id.eq(&old.id)),
                    )
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                    tx.delete::<PortfolioAccountDB>(old.id.clone());
                }

                let mut memberships = Vec::new();
                for (i, account_id) in update.account_ids.iter().enumerate() {
                    let membership = PortfolioAccountDB {
                        id: format!("pfm_{}_{}", update.id, account_id),
                        portfolio_id: update.id.clone(),
                        account_id: account_id.clone(),
                        sort_order: i as i32,
                        created_at: now.clone(),
                    };
                    diesel::insert_into(portfolio_accounts::table)
                        .values(&membership)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.insert(&membership)?;
                    memberships.push(membership);
                }

                Ok(build_portfolio_with_accounts(portfolio_db, memberships))
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<usize> {
        let id_owned = id.to_string();
        self.writer
            .exec_tx(move |tx| {
                let affected = diesel::delete(portfolios::table.find(&id_owned))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                if affected > 0 {
                    tx.delete::<PortfolioDB>(id_owned.clone());
                }

                Ok(affected)
            })
            .await
    }

    fn get_by_id(&self, id: &str) -> Result<PortfolioWithAccounts> {
        let mut conn = get_connection(&self.pool)?;

        let portfolio = portfolios::table
            .find(id)
            .select(PortfolioDB::as_select())
            .first::<PortfolioDB>(&mut conn)
            .map_err(StorageError::from)?;

        let memberships =
            Self::load_memberships_for_portfolios(&mut conn, std::slice::from_ref(&portfolio.id))?;

        Ok(build_portfolio_with_accounts(portfolio, memberships))
    }

    fn list(&self) -> Result<Vec<PortfolioWithAccounts>> {
        let mut conn = get_connection(&self.pool)?;

        let all_portfolios = portfolios::table
            .select(PortfolioDB::as_select())
            .order((portfolios::sort_order.asc(), portfolios::name.asc()))
            .load::<PortfolioDB>(&mut conn)
            .map_err(StorageError::from)?;

        if all_portfolios.is_empty() {
            return Ok(vec![]);
        }

        let ids: Vec<String> = all_portfolios.iter().map(|p| p.id.clone()).collect();
        let all_memberships = Self::load_memberships_for_portfolios(&mut conn, &ids)?;

        let mut by_portfolio: HashMap<String, Vec<PortfolioAccountDB>> = HashMap::new();
        for m in all_memberships {
            by_portfolio
                .entry(m.portfolio_id.clone())
                .or_default()
                .push(m);
        }

        let result = all_portfolios
            .into_iter()
            .map(|p| {
                let mems = by_portfolio.remove(&p.id).unwrap_or_default();
                build_portfolio_with_accounts(p, mems)
            })
            .collect();

        Ok(result)
    }

    fn resolve_account_ids(&self, filter: &AccountScope) -> Result<Vec<String>> {
        let mut conn = get_connection(&self.pool)?;

        match filter {
            AccountScope::All => {
                use crate::schema::accounts::dsl::*;
                let ids = accounts
                    .filter(is_archived.eq(false))
                    .order(name.asc())
                    .select(id)
                    .load::<String>(&mut conn)
                    .map_err(StorageError::from)?;
                Ok(ids)
            }
            AccountScope::Account { account_id } => Ok(vec![account_id.clone()]),
            AccountScope::Portfolio { portfolio_id: pfid } => {
                use crate::schema::portfolio_accounts::dsl::*;
                let ids = portfolio_accounts
                    .filter(portfolio_id.eq(pfid))
                    .order((sort_order.asc(), account_id.asc()))
                    .select(account_id)
                    .load::<String>(&mut conn)
                    .map_err(StorageError::from)?;
                Ok(ids)
            }
            AccountScope::Accounts { account_ids } => Ok(account_ids.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::AccountRepository;
    use crate::db::{
        create_pool, get_connection, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::schema::sync_outbox;
    use crate::sync::app_sync::AppSyncRepository;
    use diesel::sql_query;
    use diesel::sql_types::{Bool, Text};
    use wealthfolio_core::accounts::{AccountRepositoryTrait, NewAccount, TrackingMode};
    use wealthfolio_core::sync::{SyncEntity, SyncOperation};

    fn setup() -> (PortfolioRepository, TestDir) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = dir.path().join("test.db").to_string_lossy().to_string();
        run_migrations(&db_path).unwrap();
        let pool = create_pool(&db_path).unwrap();
        let writer = spawn_writer((*pool).clone()).unwrap();
        let repo = PortfolioRepository::new(pool, writer);
        (repo, dir)
    }

    fn insert_account(
        repo: &PortfolioRepository,
        account_id: &str,
        name: &str,
        active: bool,
        archived: bool,
    ) {
        let mut conn = get_connection(&repo.pool).unwrap();
        sql_query(
            "INSERT INTO accounts (
                id, name, account_type, currency, is_default, is_active, created_at, updated_at,
                is_archived, tracking_mode
             ) VALUES (?, ?, 'SECURITIES', 'USD', 0, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, ?, 'TRANSACTIONS')",
        )
        .bind::<Text, _>(account_id)
        .bind::<Text, _>(name)
        .bind::<Bool, _>(active)
        .bind::<Bool, _>(archived)
        .execute(&mut conn)
        .unwrap();
    }

    #[tokio::test]
    async fn resolve_all_keeps_hidden_and_excludes_archived_accounts() {
        let (repo, _dir) = setup();
        insert_account(&repo, "active", "Active", true, false);
        insert_account(&repo, "hidden", "Hidden", false, false);
        insert_account(&repo, "archived", "Archived", true, true);

        let ids = repo.resolve_account_ids(&AccountScope::All).unwrap();

        assert_eq!(ids, vec!["active", "hidden"]);
    }

    type ReplayEvent = (
        SyncEntity,
        String,
        SyncOperation,
        String,
        String,
        i64,
        serde_json::Value,
    );

    fn outbox_events(repo: &PortfolioRepository) -> Vec<ReplayEvent> {
        let mut conn = get_connection(&repo.pool).unwrap();
        sync_outbox::table
            .select((
                sync_outbox::entity,
                sync_outbox::entity_id,
                sync_outbox::op,
                sync_outbox::event_id,
                sync_outbox::payload,
            ))
            .order(sync_outbox::created_at.asc())
            .load::<(String, String, String, String, String)>(&mut conn)
            .unwrap()
            .into_iter()
            .enumerate()
            .map(|(seq, (entity, entity_id, op, event_id, payload))| {
                (
                    serde_json::from_value(serde_json::Value::String(entity)).unwrap(),
                    entity_id,
                    serde_json::from_value(serde_json::Value::String(op)).unwrap(),
                    event_id,
                    "2099-01-01T00:00:00Z".to_string(),
                    seq as i64 + 1,
                    serde_json::from_str(&payload).unwrap(),
                )
            })
            .collect()
    }

    fn broker_account_input() -> NewAccount {
        NewAccount {
            id: None,
            name: "Brokerage".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("broker-1".to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Holdings,
        }
    }

    fn account_repository(repo: &PortfolioRepository) -> AccountRepository {
        AccountRepository::new(repo.pool.clone(), repo.writer.clone())
    }

    async fn create_broker_account(repo: &PortfolioRepository) -> String {
        account_repository(repo)
            .create(broker_account_input())
            .await
            .unwrap()
            .id
    }

    async fn create_portfolio(
        repo: &PortfolioRepository,
        name: &str,
        account_id: &str,
    ) -> PortfolioWithAccounts {
        repo.create(NewPortfolio {
            name: name.to_string(),
            description: None,
            sort_order: 0,
            account_ids: vec![account_id.to_string()],
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn portfolio_membership_of_a_broker_account_reaches_the_paired_device() {
        // Each device's broker sync creates its own copy of the broker account.
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let broker_account = create_broker_account(&sender).await;
        create_broker_account(&receiver).await;
        // Broker account creates don't sync: older devices would make a second copy.
        assert!(outbox_events(&sender).is_empty());

        let portfolio = sender
            .create(NewPortfolio {
                name: "Family".to_string(),
                description: None,
                sort_order: 0,
                account_ids: vec![broker_account],
            })
            .await
            .unwrap();
        AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone())
            .apply_remote_events_lww_batch(outbox_events(&sender))
            .await
            .unwrap();

        assert_eq!(
            receiver
                .resolve_account_ids(&AccountScope::Portfolio {
                    portfolio_id: portfolio.id.clone(),
                })
                .unwrap(),
            portfolio.account_ids
        );
    }
    #[tokio::test]
    async fn broker_delete_before_first_import_survives_both_bootstrap_paths() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let (snapshot_peer, _snapshot_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let original = create_broker_account(&sender).await;
        sender_accounts.delete(&original).await.unwrap();

        let receiver_sync = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        receiver_sync
            .apply_remote_events_lww_batch(outbox_events(&sender))
            .await
            .unwrap();
        receiver_sync
            .reset_and_mark_bootstrap_complete("receiver".into(), Some(1))
            .await
            .unwrap();
        assert!(receiver_accounts
            .create(broker_account_input())
            .await
            .is_err());
        assert_eq!(
            receiver_accounts.list_deleted_broker_accounts().unwrap()[0].id,
            original
        );

        receiver_sync
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::Account,
                original.clone(),
                SyncOperation::Update,
                "older-lifetime-offline-edit".into(),
                "2099-02-01T00:00:00Z".into(),
                3,
                serde_json::json!({
                    "id": original,
                    "name": "Offline edit of deleted account",
                    "currency": "USD",
                    "provider": "SNAPTRADE",
                    "providerAccountId": "broker-1"
                }),
            )])
            .await
            .unwrap();
        assert!(receiver_accounts.get_by_id(&original).is_err());

        let sender_sync = AppSyncRepository::new(sender.pool.clone(), sender.writer.clone());
        let tables = vec![
            "accounts".to_string(),
            "broker_account_lifecycles".to_string(),
        ];
        let image = sender_sync
            .export_snapshot_sqlite_image(tables.clone())
            .await
            .unwrap();
        let snapshot = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(snapshot.path(), image).unwrap();
        AppSyncRepository::new(snapshot_peer.pool.clone(), snapshot_peer.writer.clone())
            .restore_snapshot_tables_from_file(
                snapshot.path().to_str().unwrap().into(),
                tables,
                2,
                "snapshot-peer".into(),
                Some(1),
            )
            .await
            .unwrap();
        assert!(account_repository(&snapshot_peer)
            .create(broker_account_input())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn broker_snapshot_can_skip_retired_epochs_but_cannot_undo_a_delete() {
        let (local, _local_dir) = setup();
        let (peer, _peer_dir) = setup();
        let local_sync = AppSyncRepository::new(local.pool.clone(), local.writer.clone());
        let peer_sync = AppSyncRepository::new(peer.pool.clone(), peer.writer.clone());
        let accounts = account_repository(&local);
        let (behind, _behind_dir) = setup();
        let behind_sync = AppSyncRepository::new(behind.pool.clone(), behind.writer.clone());
        let original = create_broker_account(&local).await;
        assert_eq!(original, create_broker_account(&peer).await);

        let tables = vec!["accounts".into(), "broker_account_lifecycles".into()];
        let stale_snapshot = tempfile::NamedTempFile::new().unwrap();
        let restore = |path: &std::path::Path, cursor| {
            local_sync.restore_snapshot_tables_from_file(
                path.to_str().unwrap().into(),
                tables.clone(),
                cursor,
                "local".into(),
                Some(1),
            )
        };
        let export = || peer_sync.export_snapshot_sqlite_image(tables.clone());
        std::fs::write(stale_snapshot.path(), export().await.unwrap()).unwrap();
        accounts.delete(&original).await.unwrap();
        let pending_before = local_sync.list_pending_outbox(20).unwrap();

        let error = restore(stale_snapshot.path(), 1).await.unwrap_err();
        assert!(error
            .to_string()
            .contains("Snapshot predates local broker account lifecycle changes"));
        assert!(accounts.get_by_id(&original).is_err());
        assert!(pending_before.iter().any(|event| {
            event.entity == SyncEntity::BrokerAccountLifecycle && event.op == SyncOperation::Delete
        }));
        assert_eq!(
            local_sync.list_pending_outbox(20).unwrap().len(),
            pending_before.len()
        );

        let second = accounts.restore_broker_account(&original).await.unwrap();
        behind_sync
            .apply_remote_events_lww_batch(outbox_events(&local))
            .await
            .unwrap();
        assert!(account_repository(&behind).get_by_id(&second.id).is_ok());

        accounts.delete(&second.id).await.unwrap();
        let third = accounts.restore_broker_account(&second.id).await.unwrap();
        let third_restore = outbox_events(&local)
            .into_iter()
            .find(|event| event.1 == third.id)
            .unwrap();
        peer_sync
            .apply_remote_events_lww_batch(vec![third_restore])
            .await
            .unwrap();

        let latest = export().await.unwrap();
        let snapshot = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(snapshot.path(), &latest).unwrap();
        restore(snapshot.path(), 4).await.unwrap();
        assert!(accounts.get_by_id(&third.id).is_ok());
        assert!(accounts.get_by_id(&second.id).is_err());
        let second_copy = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(second_copy.path(), latest).unwrap();
        behind_sync
            .restore_snapshot_tables_from_file(
                second_copy.path().to_str().unwrap().into(),
                tables,
                4,
                "behind".into(),
                Some(1),
            )
            .await
            .unwrap();
        assert!(account_repository(&behind).get_by_id(&second.id).is_err());
        assert!(account_repository(&behind).get_by_id(&third.id).is_ok());
        for receiver in [&local, &behind] {
            let mut conn = get_connection(&receiver.pool).unwrap();
            assert!(crate::accounts::lifecycle::retired_account(&mut conn, &second.id).unwrap());
        }
    }

    #[tokio::test]
    async fn unsent_broker_delete_and_restore_survive_same_identity_bootstrap() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let sender_sync = AppSyncRepository::new(sender.pool.clone(), sender.writer.clone());
        let receiver_sync = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        sender_sync
            .upsert_device_config("old-device".into(), Some(2), "trusted".into())
            .await
            .unwrap();
        let original = create_broker_account(&sender).await;
        assert_eq!(original, create_broker_account(&receiver).await);
        sender_accounts.delete(&original).await.unwrap();
        let restored = sender_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();

        let lifecycle_ids: Vec<_> = sender_sync
            .list_pending_outbox(10)
            .unwrap()
            .into_iter()
            .filter(|event| event.entity == SyncEntity::BrokerAccountLifecycle)
            .map(|event| {
                assert_eq!(event.payload_key_version, 2);
                event.event_id
            })
            .collect();
        assert_eq!(lifecycle_ids.len(), 2);

        sender_sync.reset_local_sync_session().await.unwrap();
        sender_sync
            .reset_and_mark_bootstrap_complete("repaired-device".into(), Some(7))
            .await
            .unwrap();

        let pending = sender_sync.list_pending_outbox(10).unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|event| &event.event_id)
                .collect::<Vec<_>>(),
            lifecycle_ids.iter().collect::<Vec<_>>()
        );
        assert_eq!(pending[0].op, SyncOperation::Delete);
        assert_eq!(pending[1].op, SyncOperation::Create);
        assert!(pending.iter().all(|event| event.payload_key_version == 7));
        let mut conn = get_connection(&sender.pool).unwrap();
        let device_ids = sync_outbox::table
            .select(sync_outbox::device_id)
            .load::<Option<String>>(&mut conn)
            .unwrap();
        assert!(device_ids
            .iter()
            .all(|id| id.as_deref() == Some("repaired-device")));
        drop(conn);

        let portfolio = create_portfolio(&sender, "After pairing", &restored.id).await;
        receiver_sync
            .apply_remote_events_lww_batch(outbox_events(&sender))
            .await
            .unwrap();
        assert!(receiver_accounts.get_by_id(&original).is_err());
        assert!(receiver_accounts.get_by_id(&restored.id).is_ok());
        assert_eq!(
            receiver.get_by_id(&portfolio.id).unwrap().account_ids,
            vec![restored.id]
        );
    }

    #[tokio::test]
    async fn broker_restore_recovers_a_missing_delete_and_new_portfolio_membership() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let receiver_sync = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        let original = create_broker_account(&sender).await;
        assert_eq!(original, create_broker_account(&receiver).await);
        let peer_portfolio = create_portfolio(&receiver, "Old local membership", &original).await;
        let old_portfolio = create_portfolio(&sender, "Old synced membership", &original).await;
        let old_events = outbox_events(&sender);

        sender_accounts.delete(&original).await.unwrap();
        let restored = sender_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();
        let new_portfolio = create_portfolio(&sender, "New synced membership", &restored.id).await;
        let sender_sync = AppSyncRepository::new(sender.pool.clone(), sender.writer.clone());
        let mut conn = get_connection(&sender.pool).unwrap();
        diesel::update(
            sync_outbox::table
                .filter(sync_outbox::entity.eq("broker_account_lifecycle"))
                .filter(sync_outbox::op.eq("create")),
        )
        .set(sync_outbox::next_retry_at.eq(Some("2099-01-01T00:00:00Z")))
        .execute(&mut conn)
        .unwrap();
        assert!(sender_sync
            .list_pending_outbox(20)
            .unwrap()
            .iter()
            .all(|event| event.entity_id != new_portfolio.id));
        diesel::update(
            sync_outbox::table
                .filter(sync_outbox::entity.eq("broker_account_lifecycle"))
                .filter(sync_outbox::op.eq("create")),
        )
        .set(sync_outbox::next_retry_at.eq(None::<String>))
        .execute(&mut conn)
        .unwrap();
        assert!(sender_sync
            .list_pending_outbox(20)
            .unwrap()
            .iter()
            .any(|event| event.entity_id == new_portfolio.id));
        drop(conn);

        let new_events = outbox_events(&sender)
            .into_iter()
            .filter(|event| event.2 != SyncOperation::Delete && event.5 > old_events.len() as i64)
            .collect::<Vec<_>>();
        receiver_sync
            .apply_remote_events_lww_batch(new_events.clone())
            .await
            .unwrap();

        assert!(receiver_accounts.get_by_id(&original).is_err());
        assert!(receiver_accounts.get_by_id(&restored.id).is_ok());
        assert!(receiver
            .get_by_id(&peer_portfolio.id)
            .unwrap()
            .account_ids
            .is_empty());
        assert_eq!(
            receiver.get_by_id(&new_portfolio.id).unwrap().account_ids,
            vec![restored.id.clone()]
        );

        let mut replayed_restore = new_events
            .into_iter()
            .find(|event| event.0 == SyncEntity::BrokerAccountLifecycle)
            .unwrap();
        replayed_restore.3.push_str("-duplicate");
        receiver_sync
            .apply_remote_events_lww_batch(vec![replayed_restore])
            .await
            .unwrap();
        receiver_sync
            .apply_remote_events_lww_batch(old_events)
            .await
            .unwrap();
        assert!(receiver
            .get_by_id(&old_portfolio.id)
            .unwrap()
            .account_ids
            .is_empty());
        assert_eq!(
            receiver.get_by_id(&new_portfolio.id).unwrap().account_ids,
            vec![restored.id]
        );
    }
    #[tokio::test]
    async fn concurrent_explicit_broker_restores_use_the_same_row_id() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let original = create_broker_account(&sender).await;
        sender_accounts.delete(&original).await.unwrap();
        let receiver_sync = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        receiver_sync
            .apply_remote_events_lww_batch(outbox_events(&sender))
            .await
            .unwrap();

        let first = sender_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();
        let second = receiver_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();
        assert_eq!(first.id, second.id);
        receiver_sync
            .apply_remote_events_lww_batch(outbox_events(&sender))
            .await
            .unwrap();

        assert_eq!(receiver_accounts.list(None, None, None).unwrap().len(), 1);
        assert_eq!(
            receiver_accounts.get_by_id(&first.id).unwrap().name,
            first.name
        );
    }
    #[tokio::test]
    async fn detached_broker_lifecycle_conflicts_do_not_block_unrelated_replay() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let replay = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        let original = create_broker_account(&sender).await;
        assert_eq!(original, create_broker_account(&receiver).await);
        let membership = create_portfolio(&receiver, "Detached membership", &original).await;

        replay.clear_connect_binding_state().await.unwrap();
        assert!(receiver_accounts
            .get_by_id(&original)
            .unwrap()
            .provider_account_id
            .is_none());
        sender_accounts.delete(&original).await.unwrap();
        let restored = sender_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();
        let unrelated = sender
            .create(NewPortfolio {
                name: "Unrelated change".into(),
                description: None,
                sort_order: 0,
                account_ids: vec![],
            })
            .await
            .unwrap();
        let events: Vec<_> = outbox_events(&sender)
            .into_iter()
            .filter(|event| {
                event.0 == SyncEntity::BrokerAccountLifecycle || event.1 == unrelated.id
            })
            .collect();
        let lifecycle_events: Vec<_> = events
            .iter()
            .filter(|event| event.0 == SyncEntity::BrokerAccountLifecycle)
            .map(|event| event.3.clone())
            .collect();
        assert_eq!(lifecycle_events.len(), 2);

        assert_eq!(
            replay.apply_remote_events_lww_batch(events).await.unwrap(),
            1
        );
        for event in lifecycle_events {
            assert!(replay.has_applied_event(&event).unwrap());
        }
        assert!(receiver.get_by_id(&unrelated.id).is_ok());
        assert!(receiver_accounts
            .get_by_id(&original)
            .unwrap()
            .provider_account_id
            .is_none());
        assert_eq!(
            receiver.get_by_id(&membership.id).unwrap().account_ids,
            vec![original]
        );
        assert!(receiver_accounts.get_by_id(&restored.id).is_err());
    }

    #[tokio::test]
    async fn broker_restore_preserves_an_unreconciled_legacy_copy() {
        let (sender, _sender_dir) = setup();
        let (receiver, _receiver_dir) = setup();
        let sender_accounts = account_repository(&sender);
        let receiver_accounts = account_repository(&receiver);
        let original = create_broker_account(&sender).await;
        assert_eq!(original, create_broker_account(&receiver).await);
        let existing_portfolio =
            create_portfolio(&receiver, "Original membership", &original).await;
        let legacy = "legacy-local-id";
        insert_account(&receiver, legacy, "Existing broker account", true, false);
        let mut conn = get_connection(&receiver.pool).unwrap();
        use crate::schema::accounts;
        diesel::update(accounts::table.find(legacy))
            .set((
                accounts::provider.eq(Some("SNAPTRADE")),
                accounts::provider_account_id.eq(Some("broker-1")),
            ))
            .execute(&mut conn)
            .unwrap();
        drop(conn);

        sender_accounts.delete(&original).await.unwrap();
        let restored = sender_accounts
            .restore_broker_account(&original)
            .await
            .unwrap();
        let unrelated = sender
            .create(NewPortfolio {
                name: "Unrelated portfolio".into(),
                description: None,
                sort_order: 0,
                account_ids: vec![],
            })
            .await
            .unwrap();
        let events = outbox_events(&sender)
            .into_iter()
            .filter(|event| event.2 != SyncOperation::Delete)
            .collect::<Vec<_>>();
        let restore_event_id = events
            .iter()
            .find(|event| event.0 == SyncEntity::BrokerAccountLifecycle)
            .unwrap()
            .3
            .clone();
        let replay = AppSyncRepository::new(receiver.pool.clone(), receiver.writer.clone());
        assert_eq!(
            replay.apply_remote_events_lww_batch(events).await.unwrap(),
            1
        );
        assert!(replay.has_applied_event(&restore_event_id).unwrap());
        assert!(receiver.get_by_id(&unrelated.id).is_ok());
        assert!(receiver_accounts.get_by_id(legacy).is_ok());
        assert_eq!(
            receiver
                .get_by_id(&existing_portfolio.id)
                .unwrap()
                .account_ids,
            vec![original]
        );
        assert!(receiver_accounts.get_by_id(&restored.id).is_err());
    }
}
