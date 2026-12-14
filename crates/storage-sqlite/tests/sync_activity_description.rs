#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! An activity's description reaches other devices as this device saved it.
//!
//! A receiver copies the note of an older app's CSV create into its
//! description, because those apps leave the description out. So this app
//! always sends it, and an import that refreshes a row sends the description
//! it kept, not none.

mod common;

use std::sync::Arc;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use serde_json::Value;
use wealthfolio_core::activities::{ActivityRepositoryTrait, ActivityUpsert, NewActivity};
use wealthfolio_core::sync::{SyncEntity, SyncOperation};
use wealthfolio_storage_sqlite::activities::ActivityRepository;
use wealthfolio_storage_sqlite::db::{self, get_connection};
use wealthfolio_storage_sqlite::schema::{activities, sync_outbox};
use wealthfolio_storage_sqlite::sync::app_sync::AppSyncRepository;

const CHECKING: &str = "acc-checking";

struct Device {
    pool: Arc<db::DbPool>,
    activities: ActivityRepository,
    sync: AppSyncRepository,
    _dir: common::TestDir,
}

impl Device {
    fn new() -> Self {
        let dir = common::TestDir::new();
        let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let pool = access.create_pool().unwrap();
        let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
            (*pool).clone(),
            Arc::new(|| {}),
            Arc::default(),
        )
        .unwrap();
        get_connection(&pool)
            .unwrap()
            .batch_execute(&format!(
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
                 created_at, updated_at, is_archived, tracking_mode) \
                 VALUES ('{CHECKING}', 'Checking', 'CASH', 'USD', 0, 1, \
                 '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0, 'TRANSACTIONS');"
            ))
            .unwrap();
        Self {
            activities: ActivityRepository::new(pool.clone(), writer.clone()),
            sync: AppSyncRepository::new(pool.clone(), writer),
            pool,
            _dir: dir,
        }
    }

    fn description(&self, id: &str) -> Option<String> {
        activities::table
            .find(id)
            .select(activities::description)
            .first(&mut get_connection(&self.pool).unwrap())
            .unwrap()
    }

    /// The activity events this device queued, oldest first.
    fn sent(&self, id: &str) -> Vec<(SyncOperation, Value)> {
        sync_outbox::table
            .filter(sync_outbox::entity.eq("activity"))
            .filter(sync_outbox::entity_id.eq(id))
            .order(sync_outbox::created_at.asc())
            .select((sync_outbox::op, sync_outbox::payload))
            .load::<(String, String)>(&mut get_connection(&self.pool).unwrap())
            .unwrap()
            .into_iter()
            .map(|(op, payload)| {
                (
                    serde_json::from_value(Value::String(op)).unwrap(),
                    serde_json::from_str(&payload).unwrap(),
                )
            })
            .collect()
    }

    async fn receive(&self, id: &str, events: Vec<(SyncOperation, Value)>) {
        let batch = events
            .into_iter()
            .enumerate()
            .map(|(index, (op, payload))| {
                (
                    SyncEntity::Activity,
                    id.to_string(),
                    op,
                    format!("event-{id}-{index}"),
                    format!("2026-04-01T10:{index:02}:00Z"),
                    index as i64 + 1,
                    payload,
                )
            })
            .collect();
        self.sync
            .apply_remote_events_lww_batch(batch)
            .await
            .unwrap();
    }
}

fn csv_withdrawal(description: Option<&str>) -> NewActivity {
    serde_json::from_value(serde_json::json!({
        "accountId": CHECKING,
        "activityType": "WITHDRAWAL",
        "activityDate": "2026-03-10T00:00:00Z",
        "amount": "4.5",
        "currency": "USD",
        "notes": "Coffee with Sam",
        "description": description,
        "sourceSystem": "CSV",
    }))
    .unwrap()
}

#[tokio::test]
async fn a_csv_create_with_a_note_and_no_description_stays_without_one_elsewhere() {
    let phone = Device::new();
    let laptop = Device::new();

    let created = phone
        .activities
        .create_activity(csv_withdrawal(None))
        .await
        .unwrap();
    let sent = phone.sent(&created.id);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1["description"], Value::Null);
    laptop.receive(&created.id, sent).await;

    assert_eq!(phone.description(&created.id), None);
    assert_eq!(laptop.description(&created.id), None);
}

#[tokio::test]
async fn an_import_refresh_keeps_the_description_on_other_devices() {
    let phone = Device::new();
    let laptop = Device::new();

    let created = phone
        .activities
        .create_activity(csv_withdrawal(Some("CARD CAFE 3021")))
        .await
        .unwrap();
    let refresh: ActivityUpsert = serde_json::from_value(serde_json::json!({
        "id": created.id,
        "accountId": CHECKING,
        "activityType": "WITHDRAWAL",
        "activityDate": "2026-03-10T00:00:00Z",
        "amount": "4.75",
        "currency": "USD",
        "notes": "Coffee with Sam",
        "sourceSystem": "CSV",
    }))
    .unwrap();
    let result = phone.activities.bulk_upsert(vec![refresh]).await.unwrap();
    assert_eq!(result.updated, 1);

    let sent = phone.sent(&created.id);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].1["description"], "CARD CAFE 3021");
    laptop.receive(&created.id, sent).await;

    assert_eq!(
        phone.description(&created.id).as_deref(),
        Some("CARD CAFE 3021")
    );
    assert_eq!(
        laptop.description(&created.id).as_deref(),
        Some("CARD CAFE 3021")
    );
}
