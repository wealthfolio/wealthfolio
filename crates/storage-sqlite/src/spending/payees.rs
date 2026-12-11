//! Storage adapter for spending::payees: the catalog, its merges and the
//! per-activity payee row.
//!
//! References to payees have no foreign keys, so every write that selects a
//! payee checks, in its own transaction, that the payee exists.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{get_connection, write_actor::DbWriteTx, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::schema::{
    activities, spending_activity_payees, spending_categorization_rules, spending_payee_merges,
    spending_payees, spending_subscriptions,
};
use crate::spending::activity_sync::should_sync_activity_local_id_outbox;
use crate::utils::chunk_for_sqlite;
use wealthfolio_core::errors::ValidationError;
use wealthfolio_core::sync::SyncEntity;
use wealthfolio_spending::payees::{
    accepts_automatic_payee, bank_text, brands, normalize_payee_name, validate_payee_name,
    ActivityPayee, AutomaticPayee, AutomaticPayeeAssignment, ClearedPayee, NewPayee, Payee,
    PayeeDirectory, PayeeHistoryLink, PayeeLinkState, PayeeMerge, PayeeRepositoryTrait,
    UpdatePayee, PAYEE_SOURCE_IMPORT, PAYEE_SOURCE_MANUAL, PAYEE_SOURCE_RULE,
};

/// Every field is in every payload, null included, so a cleared one is
/// cleared on the other devices too.
#[derive(Queryable, Selectable, Insertable, AsChangeset, Serialize, Deserialize, Debug, Clone)]
#[diesel(table_name = crate::schema::spending_payees)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[diesel(treat_none_as_null = true)]
#[serde(rename_all = "camelCase")]
pub struct PayeeDB {
    pub id: String,
    pub name: String,
    pub normalized_name: String,
    pub brand_key: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Queryable, Selectable, Insertable, AsChangeset, Serialize, Deserialize, Debug, Clone)]
#[diesel(table_name = crate::schema::spending_activity_payees)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[diesel(treat_none_as_null = true)]
#[serde(rename_all = "camelCase")]
pub struct ActivityPayeeDB {
    pub activity_id: String,
    pub payee_id: Option<String>,
    pub imported_name: Option<String>,
    pub source: String,
    pub subscription_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Queryable, Selectable, Insertable, AsChangeset, Serialize, Deserialize, Debug, Clone)]
#[diesel(table_name = crate::schema::spending_payee_merges)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[serde(rename_all = "camelCase")]
pub struct PayeeMergeDB {
    pub source_id: String,
    pub target_id: String,
    pub created_at: String,
    pub updated_at: String,
}

impl crate::sync::SyncOutboxModel for PayeeDB {
    const ENTITY: SyncEntity = SyncEntity::SpendingPayee;
    fn sync_entity_id(&self) -> &str {
        &self.id
    }
}

impl crate::sync::SyncOutboxModel for ActivityPayeeDB {
    const ENTITY: SyncEntity = SyncEntity::SpendingActivityPayee;
    fn sync_entity_id(&self) -> &str {
        &self.activity_id
    }
}

impl crate::sync::SyncOutboxModel for PayeeMergeDB {
    const ENTITY: SyncEntity = SyncEntity::SpendingPayeeMerge;
    fn sync_entity_id(&self) -> &str {
        &self.source_id
    }
}

fn parse_dt(s: &str) -> chrono::NaiveDateTime {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.naive_utc())
        .unwrap_or_default()
}

impl From<PayeeDB> for Payee {
    fn from(db: PayeeDB) -> Self {
        Self {
            id: db.id,
            name: db.name,
            normalized_name: db.normalized_name,
            brand_key: db.brand_key,
            icon: db.icon,
            color: db.color,
            created_at: parse_dt(&db.created_at),
            updated_at: parse_dt(&db.updated_at),
        }
    }
}

impl From<ActivityPayeeDB> for ActivityPayee {
    fn from(db: ActivityPayeeDB) -> Self {
        Self {
            activity_id: db.activity_id,
            payee_id: db.payee_id,
            imported_name: db.imported_name,
            source: db.source,
            subscription_id: db.subscription_id,
        }
    }
}

fn invalid(message: &str) -> wealthfolio_core::Error {
    ValidationError::InvalidInput(message.to_string()).into()
}

/// The directory as it is on this connection: inside a transaction, what the
/// transaction sees.
pub(crate) fn load_directory(
    conn: &mut SqliteConnection,
) -> wealthfolio_core::Result<PayeeDirectory> {
    let payees = spending_payees::table
        .select(PayeeDB::as_select())
        .load::<PayeeDB>(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .map(Payee::from)
        .collect();
    let merges: Vec<PayeeMerge> = spending_payee_merges::table
        .select((
            spending_payee_merges::source_id,
            spending_payee_merges::target_id,
        ))
        .load::<(String, String)>(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .map(|(source_id, target_id)| PayeeMerge {
            source_id,
            target_id,
        })
        .collect();
    Ok(PayeeDirectory::new(payees, &merges))
}

/// The ID to store for a payee a write selects: the payee it is shown as.
/// Rejects one this device does not have.
pub(crate) fn require_payee(
    directory: &PayeeDirectory,
    id: &str,
) -> wealthfolio_core::Result<String> {
    directory
        .canonical_id(id)
        .map(str::to_string)
        .ok_or_else(|| invalid("Payee no longer exists"))
}

/// Creates a payee and matches its brand. The name must not be in use.
fn create_payee(tx: &mut DbWriteTx<'_>, new_payee: NewPayee) -> wealthfolio_core::Result<Payee> {
    let now = chrono::Utc::now().to_rfc3339();
    let row = PayeeDB {
        id: Uuid::now_v7().to_string(),
        normalized_name: normalize_payee_name(&new_payee.name),
        brand_key: brands::match_name(&new_payee.name).map(|brand| brand.key.clone()),
        name: new_payee.name,
        icon: new_payee.icon,
        color: new_payee.color,
        created_at: now.clone(),
        updated_at: now,
    };
    diesel::insert_into(spending_payees::table)
        .values(&row)
        .execute(tx.conn())
        .map_err(StorageError::from)?;
    tx.insert(&row)?;
    Ok(Payee::from(row))
}

pub(crate) fn find_link(
    conn: &mut SqliteConnection,
    activity_id: &str,
) -> wealthfolio_core::Result<Option<ActivityPayeeDB>> {
    Ok(spending_activity_payees::table
        .find(activity_id)
        .select(ActivityPayeeDB::as_select())
        .first(conn)
        .optional()
        .map_err(StorageError::from)?)
}

fn activity_exists(
    conn: &mut SqliteConnection,
    activity_id: &str,
) -> wealthfolio_core::Result<bool> {
    Ok(
        diesel::select(diesel::dsl::exists(activities::table.find(activity_id)))
            .get_result(conn)
            .map_err(StorageError::from)?,
    )
}

/// The shown payee with this name, or the one created for it. None when the
/// name cannot be a payee's.
fn payee_named(
    tx: &mut DbWriteTx<'_>,
    directory: &PayeeDirectory,
    by_name: &mut HashMap<String, String>,
    name: &str,
) -> wealthfolio_core::Result<Option<String>> {
    let Ok(name) = validate_payee_name(name) else {
        return Ok(None);
    };
    let normalized = normalize_payee_name(&name);
    if let Some(id) = by_name.get(&normalized) {
        return Ok(Some(id.clone()));
    }
    let id = match directory.find_by_name(&name) {
        Some(payee) => payee.id.clone(),
        None => {
            let new_payee = NewPayee {
                name,
                ..NewPayee::default()
            };
            create_payee(tx, new_payee)?.id
        }
    };
    by_name.insert(normalized, id.clone());
    Ok(Some(id))
}

/// A link as the user's choice leaves it. The imported name and the recurring
/// payment are kept.
fn by_hand(
    existing: Option<ActivityPayeeDB>,
    activity_id: String,
    payee_id: Option<String>,
    now: &str,
) -> ActivityPayeeDB {
    let (imported_name, subscription_id, created_at) = match existing {
        Some(link) => (link.imported_name, link.subscription_id, link.created_at),
        None => (None, None, now.to_string()),
    };
    ActivityPayeeDB {
        activity_id,
        payee_id,
        imported_name,
        source: PAYEE_SOURCE_MANUAL.to_string(),
        subscription_id,
        created_at,
        updated_at: now.to_string(),
    }
}

/// Makes a row unresolved, so the next pass can assign a payee. The row stays
/// while it holds something besides the payee: the imported name, or the
/// recurring payment.
fn unresolve(
    tx: &mut DbWriteTx<'_>,
    existing: ActivityPayeeDB,
    now: &str,
) -> wealthfolio_core::Result<()> {
    if existing.imported_name.is_some() || existing.subscription_id.is_some() {
        let row = ActivityPayeeDB {
            payee_id: None,
            source: PAYEE_SOURCE_IMPORT.to_string(),
            updated_at: now.to_string(),
            ..existing
        };
        return save_link(tx, &row);
    }
    let activity_id = existing.activity_id;
    let should_sync = should_sync_activity_local_id_outbox(tx.conn(), &activity_id)?;
    diesel::delete(spending_activity_payees::table.find(&activity_id))
        .execute(tx.conn())
        .map_err(StorageError::from)?;
    if should_sync {
        tx.delete::<ActivityPayeeDB>(activity_id);
    }
    Ok(())
}

/// Writes an activity's payee row and sends it when the activity's rows sync.
pub(crate) fn save_link(
    tx: &mut DbWriteTx<'_>,
    row: &ActivityPayeeDB,
) -> wealthfolio_core::Result<()> {
    diesel::insert_into(spending_activity_payees::table)
        .values(row)
        .on_conflict(spending_activity_payees::activity_id)
        .do_update()
        .set(row)
        .execute(tx.conn())
        .map_err(StorageError::from)?;
    if should_sync_activity_local_id_outbox(tx.conn(), &row.activity_id)? {
        tx.update(row)?;
    }
    Ok(())
}

/// Drops the payee and recurring payment of an activity made a transfer:
/// money moved between accounts has neither. The row stays while it holds the
/// name the source gave, as an unresolved import. An active recurring payment
/// it paid is paused, as it would count and be late without that payment.
pub(crate) fn clear_transfer_payee_tx(
    tx: &mut DbWriteTx<'_>,
    activity_id: &str,
) -> wealthfolio_core::Result<()> {
    let Some(existing) = find_link(tx.conn(), activity_id)? else {
        return Ok(());
    };
    crate::spending::subscriptions::pause_paid_by_transfer_tx(tx, &existing)?;
    let now = chrono::Utc::now().to_rfc3339();
    unresolve(
        tx,
        ActivityPayeeDB {
            subscription_id: None,
            ..existing
        },
        &now,
    )
}

/// Stores the name a new activity's source gives its payee. Every path that
/// creates activities calls it, also when Spending is off, so the name is
/// there when it is turned on. A blank name is none.
pub(crate) fn save_imported_name_tx(
    tx: &mut DbWriteTx<'_>,
    activity_id: &str,
    name: Option<String>,
) -> wealthfolio_core::Result<()> {
    let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
        return Ok(());
    };
    let now = chrono::Utc::now().to_rfc3339();
    save_link(
        tx,
        &ActivityPayeeDB {
            activity_id: activity_id.to_string(),
            payee_id: None,
            imported_name: Some(name),
            source: PAYEE_SOURCE_IMPORT.to_string(),
            subscription_id: None,
            created_at: now.clone(),
            updated_at: now,
        },
    )
}

/// The names the activities' sources gave their payees.
pub(crate) fn imported_names(
    conn: &mut SqliteConnection,
    activity_ids: &[String],
) -> wealthfolio_core::Result<HashMap<String, String>> {
    let mut names = HashMap::new();
    for chunk in chunk_for_sqlite(activity_ids) {
        names.extend(
            spending_activity_payees::table
                .filter(spending_activity_payees::activity_id.eq_any(chunk))
                .filter(spending_activity_payees::imported_name.is_not_null())
                .select((
                    spending_activity_payees::activity_id,
                    spending_activity_payees::imported_name.assume_not_null(),
                ))
                .load::<(String, String)>(conn)
                .map_err(StorageError::from)?,
        );
    }
    Ok(names)
}

pub struct PayeeRepository {
    pool: Arc<DbPool>,
    writer: WriteHandle,
}

impl PayeeRepository {
    pub fn new(pool: Arc<DbPool>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }
}

#[async_trait]
impl PayeeRepositoryTrait for PayeeRepository {
    async fn directory(&self) -> Result<PayeeDirectory> {
        let mut conn = get_connection(&self.pool)?;
        Ok(load_directory(&mut conn)?)
    }

    async fn find_or_create(&self, new_payee: NewPayee) -> Result<Payee> {
        let payee = self
            .writer
            .exec_tx(move |tx| {
                // Only a payee with the name, shown or merged, can be found,
                // so a new name, the usual case, skips reading every payee.
                let named = spending_payees::table
                    .filter(
                        spending_payees::normalized_name.eq(normalize_payee_name(&new_payee.name)),
                    )
                    .select(spending_payees::id)
                    .first::<String>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;
                if named.is_some() {
                    let directory = load_directory(tx.conn())?;
                    if let Some(existing) = directory.find_by_name(&new_payee.name) {
                        return Ok(existing.clone());
                    }
                }
                create_payee(tx, new_payee)
            })
            .await?;
        Ok(payee)
    }

    async fn update(&self, id: &str, patch: UpdatePayee) -> Result<Payee> {
        let id = id.to_string();
        let payee = self
            .writer
            .exec_tx(move |tx| {
                let mut row: PayeeDB = spending_payees::table
                    .find(&id)
                    .select(PayeeDB::as_select())
                    .first(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?
                    .ok_or_else(|| invalid("Payee no longer exists"))?;
                if let Some(name) = patch.name {
                    let normalized = normalize_payee_name(&name);
                    // A synced duplicate keeps its name; only taking another
                    // payee's name is rejected.
                    if normalized != row.normalized_name
                        && load_directory(tx.conn())?
                            .shown()
                            .any(|other| other.id != id && other.normalized_name == normalized)
                    {
                        return Err(invalid("Another payee already has this name"));
                    }
                    // A new name that is a brand's attaches it, as creating
                    // the payee does. A brand chosen in the same edit wins.
                    if normalized != row.normalized_name {
                        if let Some(brand) = brands::match_name(&name) {
                            row.brand_key = Some(brand.key.clone());
                        }
                    }
                    row.name = name;
                    row.normalized_name = normalized;
                }
                if let Some(brand_key) = patch.brand_key {
                    row.brand_key = brand_key;
                }
                if let Some(icon) = patch.icon {
                    row.icon = icon;
                }
                if let Some(color) = patch.color {
                    row.color = color;
                }
                row.updated_at = chrono::Utc::now().to_rfc3339();
                diesel::update(spending_payees::table.find(&id))
                    .set(&row)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&row)?;
                Ok(Payee::from(row))
            })
            .await?;
        Ok(payee)
    }

    async fn merge(&self, source_id: &str, target_id: &str) -> Result<()> {
        let (source_id, target_id) = (source_id.to_string(), target_id.to_string());
        self.writer
            .exec_tx(move |tx| {
                let directory = load_directory(tx.conn())?;
                let source = require_payee(&directory, &source_id)?;
                let target = require_payee(&directory, &target_id)?;
                if source != source_id {
                    return Err(invalid("This payee is already merged into another"));
                }
                // Covers a merge into itself and one that would close a cycle.
                if source == target {
                    return Err(invalid("These payees are already merged"));
                }
                let now = chrono::Utc::now().to_rfc3339();
                let row = PayeeMergeDB {
                    source_id: source,
                    target_id: target,
                    created_at: now.clone(),
                    updated_at: now,
                };
                // The source may have an old row whose target is gone.
                diesel::insert_into(spending_payee_merges::table)
                    .values(&row)
                    .on_conflict(spending_payee_merges::source_id)
                    .do_update()
                    .set(&row)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&row)?;
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.writer
            .exec_tx(move |tx| {
                let directory = load_directory(tx.conn())?;
                if require_payee(&directory, &id)? != id {
                    return Err(invalid("This payee is already merged into another"));
                }
                let group: Vec<String> = directory
                    .group(&id)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
                for member in &group {
                    diesel::delete(spending_payees::table.find(member))
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.delete::<PayeeDB>(member.clone());
                }
                // Its transactions are left unresolved, not cleared by hand,
                // so a rule can fill them again. One with an imported name
                // keeps naming the deleted payee: unresolved, the next pass
                // would create the payee again from that name.
                let links = spending_activity_payees::table
                    .filter(spending_activity_payees::payee_id.eq_any(&group))
                    .filter(spending_activity_payees::imported_name.is_null())
                    .select(ActivityPayeeDB::as_select())
                    .load::<ActivityPayeeDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let now = chrono::Utc::now().to_rfc3339();
                for link in links {
                    unresolve(tx, link, &now)?;
                }
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn delete_if_unused(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        let deleted = self
            .writer
            .exec_tx(move |tx| {
                let conn = tx.conn();
                let exists = spending_payees::table
                    .find(&id)
                    .count()
                    .get_result::<i64>(conn)
                    .map_err(StorageError::from)?
                    > 0;
                let merged = spending_payee_merges::table
                    .filter(
                        spending_payee_merges::source_id
                            .eq(&id)
                            .or(spending_payee_merges::target_id.eq(&id)),
                    )
                    .count()
                    .get_result::<i64>(conn)
                    .map_err(StorageError::from)?
                    > 0;
                let linked = spending_activity_payees::table
                    .filter(spending_activity_payees::payee_id.eq(&id))
                    .count()
                    .get_result::<i64>(conn)
                    .map_err(StorageError::from)?
                    > 0;
                let in_rules = spending_categorization_rules::table
                    .filter(
                        spending_categorization_rules::payee_id
                            .eq(&id)
                            .or(spending_categorization_rules::match_payee_id.eq(&id)),
                    )
                    .count()
                    .get_result::<i64>(conn)
                    .map_err(StorageError::from)?
                    > 0;
                let recurring = spending_subscriptions::table
                    .filter(spending_subscriptions::payee_id.eq(&id))
                    .count()
                    .get_result::<i64>(conn)
                    .map_err(StorageError::from)?
                    > 0;
                if !exists || merged || linked || in_rules || recurring {
                    return Ok(false);
                }
                diesel::delete(spending_payees::table.find(&id))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.delete::<PayeeDB>(id);
                Ok(true)
            })
            .await?;
        Ok(deleted)
    }

    async fn links_for_activities(&self, ids: &[String]) -> Result<HashMap<String, ActivityPayee>> {
        let mut conn = get_connection(&self.pool)?;
        let mut links = HashMap::new();
        for chunk in chunk_for_sqlite(ids) {
            let rows: Vec<ActivityPayeeDB> = spending_activity_payees::table
                .filter(spending_activity_payees::activity_id.eq_any(chunk))
                .select(ActivityPayeeDB::as_select())
                .load(&mut conn)
                .map_err(StorageError::from)?;
            links.extend(
                rows.into_iter()
                    .map(|row| (row.activity_id.clone(), row.into())),
            );
        }
        Ok(links)
    }

    async fn set_manual(&self, activity_ids: &[String], payee_id: Option<String>) -> Result<()> {
        let activity_ids = activity_ids.to_vec();
        self.writer
            .exec_tx(move |tx| {
                let payee_id = match payee_id {
                    Some(id) => Some(require_payee(&load_directory(tx.conn())?, &id)?),
                    None => None,
                };
                let now = chrono::Utc::now().to_rfc3339();
                for activity_id in activity_ids {
                    let existing = find_link(tx.conn(), &activity_id)?;
                    save_link(tx, &by_hand(existing, activity_id, payee_id.clone(), &now))?;
                }
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn set_manual_if_unresolved(
        &self,
        activity_ids: &[String],
        payee_id: String,
    ) -> Result<Vec<String>> {
        let activity_ids = activity_ids.to_vec();
        let set = self
            .writer
            .exec_tx(move |tx| {
                let directory = load_directory(tx.conn())?;
                let payee_id = require_payee(&directory, &payee_id)?;
                let now = chrono::Utc::now().to_rfc3339();
                let mut set = Vec::new();
                for activity_id in activity_ids {
                    let existing = find_link(tx.conn(), &activity_id)?;
                    let current = existing.clone().map(ActivityPayee::from);
                    if !accepts_automatic_payee(current.as_ref(), &directory, false)
                        || (existing.is_none() && !activity_exists(tx.conn(), &activity_id)?)
                    {
                        continue;
                    }
                    let payee_id = Some(payee_id.clone());
                    save_link(tx, &by_hand(existing, activity_id.clone(), payee_id, &now))?;
                    set.push(activity_id);
                }
                Ok(set)
            })
            .await?;
        Ok(set)
    }

    async fn resume_automatic(&self, activity_ids: &[String]) -> Result<()> {
        let activity_ids = activity_ids.to_vec();
        self.writer
            .exec_tx(move |tx| {
                let now = chrono::Utc::now().to_rfc3339();
                for activity_id in activity_ids {
                    if let Some(existing) = find_link(tx.conn(), &activity_id)? {
                        unresolve(tx, existing, &now)?;
                    }
                }
                Ok(())
            })
            .await?;
        Ok(())
    }

    async fn restore_cleared(&self, cleared: Vec<ClearedPayee>) -> Result<usize> {
        let restored = self
            .writer
            .exec_tx(move |tx| {
                let now = chrono::Utc::now().to_rfc3339();
                let by_hand = |link: &PayeeLinkState| link.source == PAYEE_SOURCE_MANUAL;
                let payees = load_directory(tx.conn())?;
                let mut restored = 0;
                for ClearedPayee { activity_id, link } in cleared {
                    let Some(existing) = find_link(tx.conn(), &activity_id)? else {
                        continue;
                    };
                    // A payee chosen since, or another change, is newer.
                    if existing.source != PAYEE_SOURCE_MANUAL || existing.payee_id.is_some() {
                        continue;
                    }
                    match link {
                        // It was cleared by hand before, as it is now.
                        Some(link) if link.payee_id.is_none() && by_hand(&link) => continue,
                        // A payee deleted since, or one this device never
                        // had, is not put back: the row stays cleared.
                        Some(link)
                            if link
                                .payee_id
                                .as_deref()
                                .is_some_and(|id| payees.get(id).is_none()) =>
                        {
                            continue
                        }
                        Some(link) => {
                            let row = ActivityPayeeDB {
                                payee_id: link.payee_id,
                                source: link.source,
                                updated_at: now.clone(),
                                ..existing
                            };
                            save_link(tx, &row)?;
                        }
                        None => unresolve(tx, existing, &now)?,
                    }
                    restored += 1;
                }
                Ok(restored)
            })
            .await?;
        Ok(restored)
    }

    async fn clear_rule_payees(&self, activity_ids: &[String]) -> Result<usize> {
        let activity_ids = activity_ids.to_vec();
        let cleared = self
            .writer
            .exec_tx(move |tx| {
                let now = chrono::Utc::now().to_rfc3339();
                let mut cleared = 0;
                for activity_id in activity_ids {
                    let Some(existing) = find_link(tx.conn(), &activity_id)? else {
                        continue;
                    };
                    if existing.source != PAYEE_SOURCE_RULE || existing.payee_id.is_none() {
                        continue;
                    }
                    unresolve(tx, existing, &now)?;
                    cleared += 1;
                }
                Ok(cleared)
            })
            .await?;
        Ok(cleared)
    }

    async fn history(&self) -> Result<Vec<PayeeHistoryLink>> {
        let mut conn = get_connection(&self.pool)?;
        let rows: Vec<(ActivityPayeeDB, Option<String>, Option<String>)> =
            spending_activity_payees::table
                .inner_join(activities::table)
                // A row the user cleared is a hand-set link to no payee.
                .filter(
                    spending_activity_payees::source.eq(PAYEE_SOURCE_MANUAL).or(
                        spending_activity_payees::source
                            .eq(PAYEE_SOURCE_IMPORT)
                            .and(spending_activity_payees::payee_id.is_not_null()),
                    ),
                )
                .select((
                    ActivityPayeeDB::as_select(),
                    activities::description,
                    activities::notes,
                ))
                .load(&mut conn)
                .map_err(StorageError::from)?;
        Ok(rows
            .into_iter()
            .filter_map(|(row, description, notes)| {
                let text = bank_text(
                    row.imported_name.as_deref(),
                    description.as_deref(),
                    notes.as_deref(),
                )?;
                Some(PayeeHistoryLink {
                    text: text.to_string(),
                    imported: bank_text(row.imported_name.as_deref(), None, None).is_some(),
                    payee_id: row.payee_id,
                    by_hand: row.source == PAYEE_SOURCE_MANUAL,
                    updated_at: parse_dt(&row.updated_at).and_utc(),
                })
            })
            .collect())
    }

    async fn assign_automatic(
        &self,
        assignments: Vec<AutomaticPayeeAssignment>,
        overwrite: bool,
    ) -> Result<usize> {
        let changed = self
            .writer
            .exec_tx(move |tx| {
                let mut changed = 0;
                let directory = load_directory(tx.conn())?;
                // The payee of each name this run looked up or created one for.
                let mut by_name: HashMap<String, String> = HashMap::new();
                let now = chrono::Utc::now().to_rfc3339();
                for AutomaticPayeeAssignment { activity_id, payee } in assignments {
                    let existing = find_link(tx.conn(), &activity_id)?;
                    let link = existing.clone().map(ActivityPayee::from);
                    if !accepts_automatic_payee(link.as_ref(), &directory, overwrite) {
                        continue;
                    }
                    if existing.is_none() && !activity_exists(tx.conn(), &activity_id)? {
                        continue;
                    }
                    let source = payee.source();
                    let payee_id = match payee {
                        AutomaticPayee::Rule(id) | AutomaticPayee::History(id) => {
                            directory.canonical_id(&id).map(str::to_string)
                        }
                        AutomaticPayee::Named(name) => {
                            payee_named(tx, &directory, &mut by_name, &name)?
                        }
                    };
                    let Some(payee_id) = payee_id else {
                        continue;
                    };
                    let current = link.as_ref().and_then(|link| link.payee_id.as_deref());
                    if current.and_then(|id| directory.canonical_id(id)) == Some(payee_id.as_str())
                    {
                        continue;
                    }
                    let row = ActivityPayeeDB {
                        payee_id: Some(payee_id),
                        source: source.to_string(),
                        updated_at: now.clone(),
                        ..existing.unwrap_or_else(|| ActivityPayeeDB {
                            activity_id,
                            payee_id: None,
                            imported_name: None,
                            source: String::new(),
                            subscription_id: None,
                            created_at: now.clone(),
                            updated_at: String::new(),
                        })
                    };
                    save_link(tx, &row)?;
                    changed += 1;
                }
                Ok(changed)
            })
            .await?;
        Ok(changed)
    }
}
