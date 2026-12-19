#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Device sync of payees.
//!
//! References to a payee are plain IDs with no foreign key, so a row that
//! names a payee the device does not have is stored as it arrived, in any
//! order, and replay never repairs one. These tests replay the same events on
//! several devices in different orders and compare the rows they end with.

mod common;

use std::sync::Arc;

use diesel::connection::SimpleConnection;
use diesel::prelude::*;
use serde_json::{json, Value};
use wealthfolio_core::sync::{SyncEntity, SyncOperation, APP_SYNC_TABLES};
use wealthfolio_storage_sqlite::db::{self, get_connection};
use wealthfolio_storage_sqlite::schema::{
    activities, spending_activity_payees, spending_categorization_rules, spending_payee_merges,
    spending_payees, spending_subscriptions,
};
use wealthfolio_storage_sqlite::sync::app_sync::AppSyncRepository;

const CHECKING: &str = "acc-checking";
const COFFEE: &str = "act-coffee";
const BROKER_ROW: &str = "act-broker";
const CAFE: &str = "payee-cafe";
const ROASTER: &str = "payee-roaster";
const RULE: &str = "rule-coffee";

struct Device {
    pool: Arc<db::DbPool>,
    sync: AppSyncRepository,
    _dir: common::TestDir,
}

impl Device {
    fn new() -> Self {
        let device = Self::empty();
        device
            .conn()
            .batch_execute(&format!(
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
                 created_at, updated_at, is_archived, tracking_mode) \
                 VALUES ('{CHECKING}', 'Checking', 'CASH', 'USD', 0, 1, \
                 '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0, 'TRANSACTIONS');
                 INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
                 amount, currency, description, source_system, source_record_id, \
                 is_user_modified, needs_review, created_at, updated_at) VALUES \
                 ('{COFFEE}', '{CHECKING}', 'WITHDRAWAL', 'POSTED', '2026-03-10T00:00:00Z', \
                 '4.5', 'USD', 'CARD CAFE 3021', 'CSV', NULL, 0, 0, \
                 '2026-03-10T00:00:00Z', '2026-03-10T00:00:00Z'), \
                 ('{BROKER_ROW}', '{CHECKING}', 'WITHDRAWAL', 'POSTED', '2026-03-11T00:00:00Z', \
                 '9', 'USD', NULL, 'SNAPTRADE', 'provider-1', 0, 0, \
                 '2026-03-11T00:00:00Z', '2026-03-11T00:00:00Z');"
            ))
            .expect("seed account and activities");
        device
    }

    fn empty() -> Self {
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
        let sync = AppSyncRepository::new(pool.clone(), writer);
        Self {
            pool,
            sync,
            _dir: dir,
        }
    }

    fn conn(&self) -> db::DbConnection {
        get_connection(&self.pool).expect("open a connection")
    }

    /// Replays the events as one page each, in the given order. Every event
    /// keeps its own clock, so delivery order and clock order can differ.
    async fn replay_pages(&self, events: &[Event]) {
        for (index, event) in events.iter().enumerate() {
            self.sync
                .apply_remote_events_lww_batch(vec![event.at_seq(index as i64 + 1)])
                .await
                .expect("replay page");
        }
    }

    /// Replays the events as a single page, in the given order.
    async fn replay_page(&self, events: &[Event]) -> usize {
        let batch = events
            .iter()
            .enumerate()
            .map(|(index, event)| event.at_seq(index as i64 + 1))
            .collect();
        self.sync
            .apply_remote_events_lww_batch(batch)
            .await
            .expect("replay page")
    }

    fn payee_names(&self) -> Vec<(String, String)> {
        spending_payees::table
            .select((spending_payees::id, spending_payees::name))
            .order(spending_payees::id.asc())
            .load(&mut self.conn())
            .unwrap()
    }

    /// (payee, imported name, source) of an activity's row.
    fn link(&self, activity_id: &str) -> Option<(Option<String>, Option<String>, String)> {
        spending_activity_payees::table
            .find(activity_id)
            .select((
                spending_activity_payees::payee_id,
                spending_activity_payees::imported_name,
                spending_activity_payees::source,
            ))
            .first(&mut self.conn())
            .optional()
            .unwrap()
    }

    /// The recurring payment an activity's row is kept with.
    fn kept_with(&self, activity_id: &str) -> Option<String> {
        spending_activity_payees::table
            .find(activity_id)
            .select(spending_activity_payees::subscription_id)
            .first(&mut self.conn())
            .unwrap()
    }

    fn merges(&self) -> Vec<(String, String)> {
        spending_payee_merges::table
            .select((
                spending_payee_merges::source_id,
                spending_payee_merges::target_id,
            ))
            .order(spending_payee_merges::source_id.asc())
            .load(&mut self.conn())
            .unwrap()
    }

    /// (match type, pattern, payee set, payee tested) of the rule.
    fn rule(&self) -> Option<(String, String, Option<String>, Option<String>)> {
        spending_categorization_rules::table
            .find(RULE)
            .select((
                spending_categorization_rules::match_type,
                spending_categorization_rules::pattern,
                spending_categorization_rules::payee_id,
                spending_categorization_rules::match_payee_id,
            ))
            .first(&mut self.conn())
            .optional()
            .unwrap()
    }
}

#[derive(Clone)]
struct Event {
    entity: SyncEntity,
    id: String,
    op: SyncOperation,
    /// Minutes after 10:00, the event's clock.
    minute: u32,
    payload: Value,
}

type ReplayEvent = (
    SyncEntity,
    String,
    SyncOperation,
    String,
    String,
    i64,
    Value,
);

impl Event {
    fn at_seq(&self, seq: i64) -> ReplayEvent {
        (
            self.entity,
            self.id.clone(),
            self.op,
            format!("event-{:?}-{}-{}", self.entity, self.id, self.minute),
            format!("2026-04-01T10:{:02}:00Z", self.minute),
            seq,
            self.payload.clone(),
        )
    }
}

fn put(entity: SyncEntity, id: &str, minute: u32, payload: Value) -> Event {
    Event {
        entity,
        id: id.to_string(),
        op: SyncOperation::Update,
        minute,
        payload,
    }
}

fn delete(entity: SyncEntity, id: &str, minute: u32) -> Event {
    Event {
        entity,
        id: id.to_string(),
        op: SyncOperation::Delete,
        minute,
        payload: json!({ "id": id }),
    }
}

fn payee(id: &str, name: &str, minute: u32) -> Event {
    put(
        SyncEntity::SpendingPayee,
        id,
        minute,
        json!({
            "id": id, "name": name, "normalizedName": name.to_lowercase(),
            "brandKey": null, "icon": null, "color": null,
            "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
        }),
    )
}

fn link(payee_id: Option<&str>, imported_name: Option<&str>, source: &str, minute: u32) -> Event {
    put(
        SyncEntity::SpendingActivityPayee,
        COFFEE,
        minute,
        json!({
            "activityId": COFFEE, "payeeId": payee_id, "importedName": imported_name,
            "source": source, "subscriptionId": "sub-1",
            "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
        }),
    )
}

fn merge(source: &str, target: &str, minute: u32) -> Event {
    put(
        SyncEntity::SpendingPayeeMerge,
        source,
        minute,
        json!({
            "sourceId": source, "targetId": target,
            "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
        }),
    )
}

/// A whole rule payload from an app without the payee columns.
fn old_rule_payload(pattern: &str, match_type: &str) -> Value {
    json!({
        "id": RULE, "name": "Coffee", "pattern": pattern, "matchType": match_type,
        "taxonomyId": null, "categoryId": null, "activityType": null, "priority": 5,
        "isGlobal": 1, "accountId": null, "presetId": null, "presetRuleKey": null,
        "presetVersion": null, "presetModified": 0,
        "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
    })
}

fn rule(
    pattern: &str,
    match_type: &str,
    payee_id: Option<&str>,
    match_payee_id: Option<&str>,
    minute: u32,
) -> Event {
    let mut payload = old_rule_payload(pattern, match_type);
    payload["payeeId"] = json!(payee_id);
    payload["matchPayeeId"] = json!(match_payee_id);
    put(
        SyncEntity::SpendingCategorizationRule,
        RULE,
        minute,
        payload,
    )
}

#[tokio::test]
async fn references_arriving_before_their_payee_are_kept_and_the_activity_is_untouched() {
    let subscription = put(
        SyncEntity::SpendingSubscription,
        "sub-1",
        3,
        json!({
            "id": "sub-1", "payeeId": CAFE, "direction": "outflow", "currency": "USD",
            "cadence": "monthly", "anchorDate": "2026-03-10", "expectedAmount": "4.5",
            "status": "active",
            "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
        }),
    );
    let early = [
        link(Some(CAFE), Some("CAFE*3021"), "import", 1),
        merge(ROASTER, CAFE, 2),
        subscription,
        rule("CAFE", "contains", Some(CAFE), None, 4),
        payee(CAFE, "Cafe", 5),
    ];

    let (by_page, in_one_page) = (Device::new(), Device::new());
    by_page.replay_pages(&early).await;
    assert_eq!(in_one_page.replay_page(&early).await, early.len());

    for device in [&by_page, &in_one_page] {
        assert_eq!(device.payee_names(), [(CAFE.into(), "Cafe".into())]);
        assert_eq!(
            device.link(COFFEE),
            Some((Some(CAFE.into()), Some("CAFE*3021".into()), "import".into()))
        );
        assert_eq!(device.kept_with(COFFEE).as_deref(), Some("sub-1"));
        assert_eq!(device.merges(), [(ROASTER.into(), CAFE.into())]);
        assert_eq!(device.rule().unwrap().2.as_deref(), Some(CAFE));
        let subscriptions: i64 = spending_subscriptions::table
            .count()
            .get_result(&mut device.conn())
            .unwrap();
        assert_eq!(subscriptions, 1);
        let description: Option<String> = activities::table
            .find(COFFEE)
            .select(activities::description)
            .first(&mut device.conn())
            .unwrap();
        assert_eq!(description.as_deref(), Some("CARD CAFE 3021"));
    }
}

/// A delete wins permanently over a payee, and the rows that name it are kept
/// as they are, whichever arrives first.
#[tokio::test]
async fn a_deleted_payee_stays_deleted_and_leaves_its_references_alone() {
    let create = payee(CAFE, "Cafe", 1);
    let gone = delete(SyncEntity::SpendingPayee, CAFE, 3);
    let late_rename = payee(CAFE, "Cafe Nero", 9);
    let assignment = link(Some(CAFE), Some("CAFE*3021"), "manual", 5);

    let orders: [Vec<Event>; 3] = [
        vec![
            create.clone(),
            assignment.clone(),
            gone.clone(),
            late_rename.clone(),
        ],
        vec![
            create.clone(),
            gone.clone(),
            late_rename.clone(),
            assignment.clone(),
        ],
        vec![assignment, gone, create, late_rename],
    ];
    for order in orders {
        let device = Device::new();
        device.replay_pages(&order).await;
        assert!(device.payee_names().is_empty());
        assert_eq!(
            device.link(COFFEE),
            Some((Some(CAFE.into()), Some("CAFE*3021".into()), "manual".into()))
        );
    }
}

/// Links and merges have natural keys, so a delete is one more write to them.
#[tokio::test]
async fn links_and_merges_can_be_written_again_after_a_delete() {
    let device = Device::new();
    device
        .replay_pages(&[
            link(Some(CAFE), None, "manual", 1),
            delete(SyncEntity::SpendingActivityPayee, COFFEE, 2),
            link(Some(ROASTER), None, "manual", 3),
            link(Some(CAFE), None, "rule", 2),
            merge(CAFE, ROASTER, 1),
            delete(SyncEntity::SpendingPayeeMerge, CAFE, 2),
            merge(CAFE, "payee-other", 3),
        ])
        .await;
    assert_eq!(
        device.link(COFFEE),
        Some((Some(ROASTER.into()), None, "manual".into())),
        "the older rule assignment loses to the newer manual one"
    );
    assert_eq!(device.merges(), [(CAFE.into(), "payee-other".into())]);
}

/// A clears the rule's payee, B edits the rule later, then A edits again
/// before it has B's edit. B rejects the clear as older, so A's last edit has
/// to carry the null itself.
#[tokio::test]
async fn a_cleared_rule_payee_converges_past_a_later_edit_elsewhere() {
    let start = rule("CAFE", "contains", Some(CAFE), None, 1);
    let a_clears = rule("CAFE", "contains", None, None, 2);
    let b_edits = rule("CAFE NERO", "contains", Some(CAFE), None, 3);
    let a_edits_again = rule("CAFE NERO ROMA", "contains", None, None, 4);

    let (a, b) = (Device::new(), Device::new());
    a.replay_pages(&[
        start.clone(),
        a_clears.clone(),
        a_edits_again.clone(),
        b_edits.clone(),
    ])
    .await;
    b.replay_pages(&[start, b_edits, a_clears, a_edits_again])
        .await;

    let expected = Some(("contains".into(), "CAFE NERO ROMA".into(), None, None));
    assert_eq!(a.rule(), expected);
    assert_eq!(b.rule(), expected);
}

/// An app without the payee columns sends the rule as it knows it. Keeping
/// the stored columns would fail the table's check and drop the event.
#[tokio::test]
async fn a_rule_payload_without_the_payee_columns_writes_null_for_them() {
    for stored in [
        rule("", "payee", None, Some(CAFE), 1),
        rule("CAFE", "contains", Some(CAFE), None, 1),
    ] {
        let device = Device::new();
        let old_edit = put(
            SyncEntity::SpendingCategorizationRule,
            RULE,
            2,
            old_rule_payload("ROASTER", "contains"),
        );
        device.replay_pages(&[stored]).await;
        assert_eq!(
            device.replay_page(&[old_edit]).await,
            1,
            "not dead-lettered"
        );
        assert_eq!(
            device.rule(),
            Some(("contains".into(), "ROASTER".into(), None, None))
        );
    }
}

/// A rule turned into "payee is" on one device while another deletes the
/// payee is the same inert rule everywhere, and no order drops the event.
#[tokio::test]
async fn a_payee_rule_whose_payee_is_deleted_is_the_same_rule_everywhere() {
    let text = rule("CAFE", "contains", None, None, 1);
    let create = payee(CAFE, "Cafe", 1);
    for (edit_minute, delete_minute) in [(2, 3), (3, 2)] {
        let edit = rule("", "payee", None, Some(CAFE), edit_minute);
        let gone = delete(SyncEntity::SpendingPayee, CAFE, delete_minute);
        for order in [
            [text.clone(), create.clone(), edit.clone(), gone.clone()],
            [text.clone(), create.clone(), gone, edit],
        ] {
            let device = Device::new();
            device.replay_pages(&order).await;
            assert!(device.payee_names().is_empty());
            assert_eq!(
                device.rule(),
                Some(("payee".into(), String::new(), None, Some(CAFE.into())))
            );
        }
    }
}

#[tokio::test]
async fn a_subscription_with_an_unreadable_amount_is_not_stored() {
    let device = Device::new();
    device
        .replay_page(&[put(
            SyncEntity::SpendingSubscription,
            "sub-bad",
            1,
            json!({
                "id": "sub-bad", "payeeId": CAFE, "direction": "outflow", "currency": "USD",
                "cadence": "monthly", "anchorDate": "2026-03-10",
                "expectedAmount": "not a number", "status": "active",
                "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
            }),
        )])
        .await;
    let subscriptions: i64 = spending_subscriptions::table
        .count()
        .get_result(&mut device.conn())
        .unwrap();
    assert_eq!(subscriptions, 0);
}

async fn restore_into_new_device(source: &Device) -> Device {
    let tables: Vec<String> = APP_SYNC_TABLES.iter().map(|t| t.to_string()).collect();
    let image = source
        .sync
        .export_snapshot_sqlite_image(tables.clone())
        .await
        .expect("export snapshot");
    let dir = common::TestDir::new();
    let path = dir.path().join("snapshot.db");
    std::fs::write(&path, image).unwrap();
    let restored = Device::empty();
    restored
        .sync
        .restore_snapshot_tables_from_file(
            path.to_string_lossy().to_string(),
            tables,
            1,
            "device-restored".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");
    restored
}

/// A snapshot carries every payee row, the rules' payees, rows that name a
/// payee the device does not have, and rows on broker activities.
#[tokio::test]
async fn a_snapshot_round_trip_keeps_payees_and_what_names_them() {
    let source = Device::new();
    source
        .replay_pages(&[
            payee(CAFE, "Cafe", 1),
            link(Some("payee-missing"), Some("CAFE*3021"), "manual", 2),
            merge(ROASTER, CAFE, 3),
            rule("", "payee", None, Some(CAFE), 4),
        ])
        .await;
    source
        .conn()
        .batch_execute(&format!(
            "INSERT INTO spending_activity_payees VALUES \
             ('{BROKER_ROW}', '{CAFE}', NULL, 'manual', 'sub-1', '2026-04-01', '2026-04-01');
             INSERT INTO spending_subscriptions VALUES \
             ('sub-1', '{CAFE}', 'outflow', 'USD', 'monthly', '2026-03-10', '4.5', \
             'dismissed', '2026-04-01', '2026-04-01', 1);"
        ))
        .unwrap();

    let restored = restore_into_new_device(&source).await;

    assert_eq!(restored.payee_names(), source.payee_names());
    for activity in [COFFEE, BROKER_ROW] {
        assert!(restored.link(activity).is_some());
        assert_eq!(restored.link(activity), source.link(activity));
    }
    assert_eq!(restored.merges(), source.merges());
    assert_eq!(restored.rule(), source.rule());
    assert_eq!(restored.kept_with(BROKER_ROW).as_deref(), Some("sub-1"));
    let status: String = spending_subscriptions::table
        .find("sub-1")
        .select(spending_subscriptions::status)
        .first(&mut restored.conn())
        .unwrap();
    assert_eq!(status, "dismissed");
    assert!(varies(&restored, "sub-1"), "a snapshot carries the setting");
}

fn varies(device: &Device, id: &str) -> bool {
    spending_subscriptions::table
        .find(id)
        .select(spending_subscriptions::varies)
        .first(&mut device.conn())
        .unwrap()
}

/// The amount-varies setting is applied from another device's write, and a
/// write that omits it, as an app without the setting sends, leaves it.
#[tokio::test]
async fn a_subscription_event_carries_whether_its_amount_varies() {
    let payload = |varies: Option<bool>, minute: u32| {
        let mut payload = json!({
            "id": "sub-1", "payeeId": CAFE, "direction": "outflow", "currency": "USD",
            "cadence": "monthly", "anchorDate": "2026-03-10", "expectedAmount": "4.5",
            "status": "active",
            "createdAt": "2026-04-01T09:00:00Z", "updatedAt": "2026-04-01T09:00:00Z",
        });
        if let Some(varies) = varies {
            payload["varies"] = json!(varies);
        }
        put(SyncEntity::SpendingSubscription, "sub-1", minute, payload)
    };
    let device = Device::new();
    device.replay_page(&[payload(None, 1)]).await;
    assert!(!varies(&device, "sub-1"), "off unless it says so");
    device.replay_page(&[payload(Some(true), 2)]).await;
    assert!(varies(&device, "sub-1"));
    device.replay_page(&[payload(None, 3)]).await;
    assert!(varies(&device, "sub-1"));
}

/// Snapshots carry delete tombstones (`sync_entity_metadata`), so an edit made
/// offline before its device learned of the delete does not recreate the payee
/// on a restored device either.
#[tokio::test]
async fn a_late_edit_does_not_recreate_a_deleted_payee_after_a_restore() {
    let source = Device::new();
    source
        .replay_pages(&[
            payee(CAFE, "Cafe", 1),
            link(Some(CAFE), Some("CAFE*3021"), "manual", 2),
            delete(SyncEntity::SpendingPayee, CAFE, 3),
        ])
        .await;
    let restored = restore_into_new_device(&source).await;
    assert!(restored.payee_names().is_empty());

    let late = [
        link(Some(CAFE), Some("CAFE*3021"), "manual", 6),
        payee(CAFE, "Cafe Nero", 7),
    ];
    for device in [&source, &restored] {
        device
            .sync
            .apply_remote_events_lww_batch(
                late.iter()
                    .enumerate()
                    .map(|(index, event)| event.at_seq(index as i64 + 10))
                    .collect(),
            )
            .await
            .unwrap();
    }

    assert!(source.payee_names().is_empty(), "the tombstone holds");
    assert!(
        restored.payee_names().is_empty(),
        "restored snapshot preserves the tombstone"
    );
    assert_eq!(restored.link(COFFEE), source.link(COFFEE));
}
