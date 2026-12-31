//! Tombstones for broker-sourced activities the user deleted.
//!
//! A broker re-sync walks the same window and upserts on the same keys, so a
//! hard delete is undone by the next sync. Recording the delete lets
//! [`super::repository::ActivityRepository::bulk_upsert`] suppress the row
//! instead of resurrecting it, and lets the user put it back deliberately.
//!
//! Only a *user* delete tombstones. A provider that stops returning a record
//! deletes nothing locally, so it never reaches this module — which is the
//! distinction the two events need.

use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;
use wealthfolio_core::activities::ActivityError;
use wealthfolio_core::{Error, Result};
use wealthfolio_spending::payees::PAYEE_SOURCE_IMPORT;

use super::model::ActivityDB;
use crate::errors::StorageError;
use crate::schema::{
    activities, activity_deletions, activity_taxonomy_assignments, assets, import_runs,
    spending_activity_events, spending_activity_payees, spending_activity_splits, spending_events,
    spending_payees, taxonomy_categories,
};
use crate::spending::activity_assignments::ActivityTaxonomyAssignmentDB;
use crate::spending::activity_events::ActivityEventDB;
use crate::spending::activity_splits::ActivitySplitDB;
use crate::spending::category_merge::redirected_category;
use crate::spending::payees::ActivityPayeeDB;
use crate::taxonomies::sync::{category_merge_redirects, CategoryMergeRedirect};

/// A recorded deletion, carrying the row that was removed so the suppression
/// list can describe it and a restore can put it back unchanged.
#[derive(Queryable, Insertable, Selectable, Debug, Clone)]
#[diesel(table_name = crate::schema::activity_deletions)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct ActivityDeletionDB {
    pub id: String,
    pub account_id: String,
    pub source_system: String,
    pub source_record_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub activity_snapshot: String,
    pub spending_snapshot: Option<String>,
    pub deleted_at: String,
}

/// What the user recorded about a row in Spending. It lives in tables that
/// cascade with the row, so a restore can only put back what is kept here.
#[derive(Debug, Default, Serialize, Deserialize)]
struct SpendingSnapshot {
    assignments: Vec<ActivityTaxonomyAssignmentDB>,
    splits: Vec<ActivitySplitDB>,
    event: Option<ActivityEventDB>,
    payee: Option<ActivityPayeeDB>,
}

impl SpendingSnapshot {
    fn load_tx(conn: &mut SqliteConnection, activity_id: &str) -> Result<Self> {
        Ok(Self {
            assignments: activity_taxonomy_assignments::table
                .filter(activity_taxonomy_assignments::activity_id.eq(activity_id))
                .select(ActivityTaxonomyAssignmentDB::as_select())
                .load(conn)
                .map_err(StorageError::from)?,
            splits: spending_activity_splits::table
                .filter(spending_activity_splits::activity_id.eq(activity_id))
                .select(ActivitySplitDB::as_select())
                .load(conn)
                .map_err(StorageError::from)?,
            event: spending_activity_events::table
                .find(activity_id)
                .select(ActivityEventDB::as_select())
                .first(conn)
                .optional()
                .map_err(StorageError::from)?,
            payee: spending_activity_payees::table
                .find(activity_id)
                .select(ActivityPayeeDB::as_select())
                .first(conn)
                .optional()
                .map_err(StorageError::from)?,
        })
    }

    fn is_empty(&self) -> bool {
        self.assignments.is_empty()
            && self.splits.is_empty()
            && self.event.is_none()
            && self.payee.is_none()
    }

    /// Puts the rows back, under the category theirs was merged into since and
    /// without one whose category or event is gone. The splits add up to the
    /// row's amount, so they come back all together or not at all. No other
    /// device is told, because the delete was not sent to one either.
    fn restore_tx(mut self, conn: &mut SqliteConnection) -> Result<()> {
        let merges = category_merge_redirects(conn)?;
        for row in &mut self.assignments {
            let recorded = row.category_id.clone();
            if follow_category_tx(conn, &merges, &row.taxonomy_id, &mut row.category_id)? {
                // As the merge itself does, so that no rule undoes it.
                if row.category_id != recorded {
                    row.source = "manual".to_string();
                }
                diesel::insert_or_ignore_into(activity_taxonomy_assignments::table)
                    .values(&*row)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            }
        }
        let mut all_there = true;
        for row in &mut self.splits {
            all_there &= follow_category_tx(conn, &merges, &row.taxonomy_id, &mut row.category_id)?;
        }
        if all_there {
            diesel::insert_or_ignore_into(spending_activity_splits::table)
                .values(&self.splits)
                .execute(conn)
                .map_err(StorageError::from)?;
        }
        if let Some(row) = &self.event {
            let event_exists: bool = diesel::select(diesel::dsl::exists(
                spending_events::table.find(&row.event_id),
            ))
            .get_result(conn)
            .map_err(StorageError::from)?;
            if event_exists {
                diesel::insert_or_ignore_into(spending_activity_events::table)
                    .values(row)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            }
        }
        if let Some(mut row) = self.payee {
            // As deleting the payee does: a rule can name another, but an imported
            // name keeps the link, or it would create the payee again.
            let payee_is_gone = match &row.payee_id {
                Some(payee_id) if row.imported_name.is_none() => {
                    !diesel::select(diesel::dsl::exists(spending_payees::table.find(payee_id)))
                        .get_result::<bool>(conn)
                        .map_err(StorageError::from)?
                }
                _ => false,
            };
            if payee_is_gone {
                row.payee_id = None;
                row.source = PAYEE_SOURCE_IMPORT.to_string();
            }
            if !payee_is_gone || row.subscription_id.is_some() {
                diesel::insert_or_ignore_into(spending_activity_payees::table)
                    .values(&row)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            }
        }
        Ok(())
    }
}

/// Moves a recorded category on to the one it was merged into, if it was.
/// Returns whether that one is still there.
fn follow_category_tx(
    conn: &mut SqliteConnection,
    merges: &[CategoryMergeRedirect],
    taxonomy_id: &str,
    category_id: &mut String,
) -> Result<bool> {
    *category_id = redirected_category(merges, taxonomy_id, category_id)?.to_string();
    diesel::select(diesel::dsl::exists(
        taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq(taxonomy_id))
            .filter(taxonomy_categories::id.eq(&*category_id)),
    ))
    .get_result(conn)
    .map_err(StorageError::from)
    .map_err(Error::from)
}

/// The keys a re-sync is matched against, mirroring the order `bulk_upsert`
/// itself matches in: provider identity first, semantic idempotency key as the
/// fallback for feeds that carry no record id.
#[derive(Debug, Default, Clone)]
pub(crate) struct SuppressedActivityKeys {
    source_identities: HashSet<(String, String, String)>,
    idempotency_keys: HashSet<String>,
}

impl SuppressedActivityKeys {
    pub(crate) fn is_empty(&self) -> bool {
        self.source_identities.is_empty() && self.idempotency_keys.is_empty()
    }

    pub(crate) fn suppresses(&self, activity: &ActivityDB) -> bool {
        if let Some(source_record_id) = normalized(activity.source_record_id.as_deref()) {
            if let Some(source_system) = normalized_source_system(activity.source_system.as_deref())
            {
                if self.source_identities.contains(&(
                    source_system,
                    activity.account_id.clone(),
                    source_record_id,
                )) {
                    return true;
                }
            }
        }

        normalized(activity.idempotency_key.as_deref())
            .is_some_and(|key| self.idempotency_keys.contains(&key))
    }
}

/// A row's source system, record id and idempotency key.
type SuppressionKeys = (String, Option<String>, Option<String>);

/// Broker-sourced rows are the only ones a re-sync can bring back. A manual or
/// CSV row is deleted once and stays deleted, so tombstoning it would only add
/// a row nothing ever reads.
fn suppression_keys_tx(
    conn: &mut SqliteConnection,
    activity: &ActivityDB,
) -> Result<Option<SuppressionKeys>> {
    let Some(source_system) = source_system_tx(conn, activity)? else {
        return Ok(None);
    };
    if matches!(source_system.as_str(), "MANUAL" | "CSV") {
        return Ok(None);
    }

    let source_record_id = normalized(activity.source_record_id.as_deref());
    let idempotency_key =
        normalized(activity.idempotency_key.as_deref()).filter(|key| !key.starts_with("manual:"));

    if source_record_id.is_none() && idempotency_key.is_none() {
        return Ok(None);
    }

    Ok(Some((source_system, source_record_id, idempotency_key)))
}

/// The system a row came from: its own, or its import run's when it names none.
/// `Activity::is_broker_synced` counts such a row as synced too.
fn source_system_tx(conn: &mut SqliteConnection, activity: &ActivityDB) -> Result<Option<String>> {
    if let Some(source_system) = normalized_source_system(activity.source_system.as_deref()) {
        return Ok(Some(source_system));
    }
    let Some(import_run_id) = normalized(activity.import_run_id.as_deref()) else {
        return Ok(None);
    };
    let source_system: Option<String> = import_runs::table
        .find(import_run_id)
        .select(import_runs::source_system)
        .first(conn)
        .optional()
        .map_err(StorageError::from)?;
    Ok(normalized_source_system(source_system.as_deref()))
}

/// Records a user deletion. Call it before the row is deleted, while the rows
/// that cascade with it can still be read. Returns `false` when the row is not
/// one a re-sync could return.
pub(crate) fn record_activity_deletion_tx(
    conn: &mut SqliteConnection,
    activity: &ActivityDB,
) -> Result<bool> {
    let Some((source_system, source_record_id, idempotency_key)) =
        suppression_keys_tx(conn, activity)?
    else {
        return Ok(false);
    };
    let spending = SpendingSnapshot::load_tx(conn, &activity.id)?;

    // A second local row can share the identity of one already tombstoned (the
    // same record imported twice). Keep the newer tombstone rather than failing
    // the delete on the unique index.
    if let Some(ref source_record_id) = source_record_id {
        diesel::delete(
            activity_deletions::table
                .filter(activity_deletions::account_id.eq(&activity.account_id))
                .filter(activity_deletions::source_system.eq(&source_system))
                .filter(activity_deletions::source_record_id.eq(source_record_id)),
        )
        .execute(conn)
        .map_err(StorageError::from)?;
    }
    if let Some(ref idempotency_key) = idempotency_key {
        diesel::delete(
            activity_deletions::table
                .filter(activity_deletions::idempotency_key.eq(idempotency_key)),
        )
        .execute(conn)
        .map_err(StorageError::from)?;
    }

    let row = ActivityDeletionDB {
        id: Uuid::new_v4().to_string(),
        account_id: activity.account_id.clone(),
        source_system,
        source_record_id,
        idempotency_key,
        activity_snapshot: serde_json::to_string(activity)?,
        spending_snapshot: (!spending.is_empty())
            .then(|| serde_json::to_string(&spending))
            .transpose()?,
        deleted_at: chrono::Utc::now().to_rfc3339(),
    };

    diesel::insert_into(activity_deletions::table)
        .values(&row)
        .execute(conn)
        .map_err(StorageError::from)?;

    Ok(true)
}

/// Loads the suppression keys covering the accounts an upsert batch touches.
pub(crate) fn load_suppressed_activity_keys_tx(
    conn: &mut SqliteConnection,
    account_ids: &[String],
) -> Result<SuppressedActivityKeys> {
    let mut keys = SuppressedActivityKeys::default();
    if account_ids.is_empty() {
        return Ok(keys);
    }

    for chunk in crate::utils::chunk_for_sqlite(account_ids) {
        let rows: Vec<(String, String, Option<String>, Option<String>)> = activity_deletions::table
            .filter(activity_deletions::account_id.eq_any(chunk))
            .select((
                activity_deletions::account_id,
                activity_deletions::source_system,
                activity_deletions::source_record_id,
                activity_deletions::idempotency_key,
            ))
            .load(conn)
            .map_err(StorageError::from)?;

        for (account_id, source_system, source_record_id, idempotency_key) in rows {
            if let Some(source_record_id) = source_record_id {
                keys.source_identities
                    .insert((source_system, account_id, source_record_id));
            }
            if let Some(idempotency_key) = idempotency_key {
                keys.idempotency_keys.insert(idempotency_key);
            }
        }
    }

    Ok(keys)
}

pub(crate) fn list_activity_deletions_tx(
    conn: &mut SqliteConnection,
    account_ids: Option<&[String]>,
) -> Result<Vec<(ActivityDeletionDB, ActivityDB)>> {
    let rows: Vec<ActivityDeletionDB> = match account_ids {
        Some(account_ids) => {
            if account_ids.is_empty() {
                return Ok(Vec::new());
            }
            let mut rows = Vec::new();
            for chunk in crate::utils::chunk_for_sqlite(account_ids) {
                rows.extend(
                    activity_deletions::table
                        .filter(activity_deletions::account_id.eq_any(chunk))
                        .select(ActivityDeletionDB::as_select())
                        .load::<ActivityDeletionDB>(conn)
                        .map_err(StorageError::from)?,
                );
            }
            rows
        }
        None => activity_deletions::table
            .select(ActivityDeletionDB::as_select())
            .load::<ActivityDeletionDB>(conn)
            .map_err(StorageError::from)?,
    };

    let mut deletions: Vec<(ActivityDeletionDB, ActivityDB)> = rows
        .into_iter()
        .map(|row| {
            let snapshot = parse_activity_snapshot(&row.activity_snapshot)?;
            Ok((row, snapshot))
        })
        .collect::<Result<Vec<_>>>()?;

    deletions.sort_by(|(left, _), (right, _)| right.deleted_at.cmp(&left.deleted_at));
    Ok(deletions)
}

/// Adds the tombstones of every row that shares a `source_group_id` with a
/// requested one. A delete removes a linked group together, so a restore must
/// put it back together: one leg on its own is half a transfer.
pub(crate) fn expand_to_source_groups_tx(
    conn: &mut SqliteConnection,
    deletion_ids: &[String],
) -> Result<Vec<String>> {
    let mut groups = HashSet::new();
    for chunk in crate::utils::chunk_for_sqlite(deletion_ids) {
        let snapshots: Vec<String> = activity_deletions::table
            .filter(activity_deletions::id.eq_any(chunk))
            .select(activity_deletions::activity_snapshot)
            .load(conn)
            .map_err(StorageError::from)?;
        for snapshot in snapshots {
            if let Some(group_id) = parse_activity_snapshot(&snapshot)?.source_group_id {
                groups.insert(group_id);
            }
        }
    }

    let mut expanded = deletion_ids.to_vec();
    if groups.is_empty() {
        return Ok(expanded);
    }

    // The group id lives only in the snapshot, and a transfer's legs can sit in
    // different accounts, so every tombstone is a candidate.
    let all: Vec<(String, String)> = activity_deletions::table
        .select((
            activity_deletions::id,
            activity_deletions::activity_snapshot,
        ))
        .load(conn)
        .map_err(StorageError::from)?;
    let mut seen: HashSet<String> = expanded.iter().cloned().collect();
    for (id, snapshot) in all {
        let in_group = parse_activity_snapshot(&snapshot)?
            .source_group_id
            .is_some_and(|group_id| groups.contains(&group_id));
        if in_group && seen.insert(id.clone()) {
            expanded.push(id);
        }
    }
    Ok(expanded)
}

/// Drops the tombstone and puts the recorded row back, so the next sync updates
/// it in place instead of inserting a duplicate.
///
/// Returns `None` when the snapshot's asset has since been deleted. The snapshot
/// cannot go back without it, but with the tombstone gone the next sync imports
/// the record again and resolves its asset afresh. What was recorded about it in
/// Spending is lost then.
pub(crate) fn restore_activity_deletion_tx(
    conn: &mut SqliteConnection,
    deletion_id: &str,
) -> Result<Option<ActivityDB>> {
    let row = activity_deletions::table
        .find(deletion_id)
        .select(ActivityDeletionDB::as_select())
        .first::<ActivityDeletionDB>(conn)
        .optional()
        .map_err(StorageError::from)?
        .ok_or_else(|| {
            Error::from(ActivityError::NotFound(format!(
                "No suppressed activity with id {deletion_id}"
            )))
        })?;

    let mut snapshot = parse_activity_snapshot(&row.activity_snapshot)?;

    diesel::delete(activity_deletions::table.find(&row.id))
        .execute(conn)
        .map_err(StorageError::from)?;

    // Nothing references an asset once its last activity is deleted, so the
    // user can delete it too.
    if let Some(asset_id) = snapshot.asset_id.as_deref() {
        let asset_exists: bool = diesel::select(diesel::dsl::exists(assets::table.find(asset_id)))
            .get_result(conn)
            .map_err(StorageError::from)?;
        if !asset_exists {
            return Ok(None);
        }
    }
    // The column is ON DELETE SET NULL; do what the delete would have done.
    if let Some(import_run_id) = snapshot.import_run_id.as_deref() {
        let run_exists: bool =
            diesel::select(diesel::dsl::exists(import_runs::table.find(import_run_id)))
                .get_result(conn)
                .map_err(StorageError::from)?;
        if !run_exists {
            snapshot.import_run_id = None;
        }
    }

    let inserted = diesel::insert_or_ignore_into(activities::table)
        .values(&snapshot)
        .execute(conn)
        .map_err(StorageError::from)?;
    // A row the broker sent again under other keys keeps its own Spending data: the
    // old splits need not add up to its amount.
    if let Some(spending) = row.spending_snapshot.as_deref().filter(|_| inserted > 0) {
        match serde_json::from_str::<SpendingSnapshot>(spending) {
            Ok(spending) => spending.restore_tx(conn)?,
            // As for the row's own snapshot: one from an older version must not
            // leave the activity impossible to restore.
            Err(error) => log::warn!("Restoring an activity without its Spending data: {error}"),
        }
    }

    activities::table
        .find(&snapshot.id)
        .select(ActivityDB::as_select())
        .first::<ActivityDB>(conn)
        .map(Some)
        .map_err(StorageError::from)
        .map_err(Error::from)
}

/// A snapshot is read back long after it was written, so a column added to
/// `activities` in the meantime must not make the deletion unreadable — and an
/// unreadable deletion is one that suppresses a row nothing can restore.
fn parse_activity_snapshot(snapshot: &str) -> Result<ActivityDB> {
    let mut value = serde_json::from_str::<serde_json::Value>(snapshot)?;
    let defaults = serde_json::to_value(ActivityDB::default())?;
    if let (Some(fields), Some(defaults)) = (value.as_object_mut(), defaults.as_object()) {
        for (field, default) in defaults {
            fields
                .entry(field.clone())
                .or_insert_with(|| default.clone());
        }
    }
    Ok(serde_json::from_value::<ActivityDB>(value)?)
}

fn normalized(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn normalized_source_system(value: Option<&str>) -> Option<String> {
    normalized(value).map(|value| value.to_ascii_uppercase())
}
