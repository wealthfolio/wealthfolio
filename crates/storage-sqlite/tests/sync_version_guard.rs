#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
//! Synced data changes only with a new sync version.
//!
//! Uploads carry `SNAPSHOT_SCHEMA_VERSION`, and the cloud stops an older app's
//! download before a change it cannot read. That works only if the number goes
//! up whenever what is synced changes: a new synced type, or a column added to
//! or removed from a synced table. Older apps would otherwise skip or reject
//! the new data, as apps up to 3.13.1 do.
//!
//! The synced types and columns of each version are saved in
//! `fixtures/sync-schema/v{N}.txt`. When this test fails, raise
//! `SNAPSHOT_SCHEMA_VERSION` and save the printed list as the new version's
//! file. Do not edit an existing version's file.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use diesel::prelude::*;
use diesel::sql_types::Text;
use wealthfolio_core::sync::{SyncEntity, APP_SYNC_TABLES, SNAPSHOT_SCHEMA_VERSION};
use wealthfolio_storage_sqlite::db::{self, get_connection};

/// Lists every synced type once. The match does not compile until a new type
/// is listed, and a listed one changes the saved list.
macro_rules! sync_entities {
    ($($variant:ident),* $(,)?) => {
        const SYNC_ENTITIES: &[SyncEntity] = &[$(SyncEntity::$variant),*];

        #[allow(dead_code)]
        fn every_sync_entity_is_listed(entity: SyncEntity) {
            match entity {
                $(SyncEntity::$variant)|* => {}
            }
        }
    };
}

sync_entities!(
    Account,
    Asset,
    Quote,
    AssetTaxonomyAssignment,
    Activity,
    BrokerActivityUserPatch,
    ActivityImportProfile,
    ImportTemplate,
    Goal,
    GoalPlan,
    GoalsAllocation,
    AiThread,
    AiMessage,
    AiThreadTag,
    ContributionLimit,
    ContributionLimitV2,
    Platform,
    Snapshot,
    CustomProvider,
    CustomTaxonomy,
    ImportRun,
    Portfolio,
    PortfolioAccount,
    AllocationTarget,
    AllocationTargetWeight,
    AllocationTargetConstraint,
    SpendingSetting,
    AppPreference,
    ActivityTaxonomyAssignment,
    SpendingActivitySplit,
    SpendingActivityEvent,
    SpendingCategorizationRule,
    SpendingPresetRuleDeletion,
    SpendingEvent,
    SpendingEventType,
    SpendingPayee,
    SpendingActivityPayee,
    SpendingPayeeMerge,
    SpendingSubscription,
    BudgetGroup,
    BudgetGroupAssignment,
    BudgetTarget,
    BudgetRolloverSetting,
    AddonStorage,
    AssetLogo,
    EntityImage,
);

#[derive(QueryableByName)]
struct Column {
    #[diesel(sql_type = Text)]
    name: String,
}

fn synced_schema() -> String {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    let mut conn = get_connection(&pool).unwrap();

    let mut lines = vec![format!(
        "# Synced types and columns at sync version {SNAPSHOT_SCHEMA_VERSION}. \
         Written by tests/sync_version_guard.rs; do not edit."
    )];

    let entities: BTreeSet<String> = SYNC_ENTITIES
        .iter()
        .map(|entity| {
            let name = serde_json::to_value(entity).unwrap();
            format!("type {}", name.as_str().unwrap())
        })
        .collect();
    assert_eq!(
        entities.len(),
        SYNC_ENTITIES.len(),
        "a type is listed twice"
    );
    lines.extend(entities);

    // The tables a snapshot carries, which hold every synced type's rows.
    let tables: BTreeSet<&str> = APP_SYNC_TABLES.iter().copied().collect();
    for table in tables {
        let columns: BTreeSet<String> = diesel::sql_query("SELECT name FROM pragma_table_info(?)")
            .bind::<Text, _>(table)
            .load::<Column>(&mut conn)
            .unwrap()
            .into_iter()
            .map(|column| column.name)
            .collect();
        assert!(!columns.is_empty(), "synced table {table} does not exist");
        lines.push(format!(
            "table {table}: {}",
            columns.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    lines.join("\n") + "\n"
}

#[test]
fn synced_data_changes_only_with_a_new_sync_version() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/sync-schema")
        .join(format!("v{SNAPSHOT_SCHEMA_VERSION}.txt"));
    let actual = synced_schema();

    let Ok(saved) = std::fs::read_to_string(&path) else {
        panic!(
            "No saved list for sync version {SNAPSHOT_SCHEMA_VERSION}. Save this as {}:\n\n{actual}",
            path.display()
        );
    };
    assert!(
        saved == actual,
        "Synced types or columns changed without a new sync version. Raise \
         SNAPSHOT_SCHEMA_VERSION and save this as the new version's file in {}:\n\n{actual}",
        path.parent().unwrap().display()
    );
}
