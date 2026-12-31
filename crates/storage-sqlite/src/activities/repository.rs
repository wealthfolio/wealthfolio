use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use diesel::expression_methods::ExpressionMethods;
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, Pool};
use diesel::sql_query;
use diesel::sql_types::{Bool, Nullable, Text};
use diesel::sqlite::Sqlite;
use diesel::sqlite::SqliteConnection;
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use uuid::Uuid;

use wealthfolio_core::accounts::{account_supports_purpose, AccountPurpose};
use wealthfolio_core::activities::ActivityError;
use wealthfolio_core::activities::{
    import_type, is_cash_symbol, stored_type_override, type_override, violates_final_cash_floor,
    Activity, ActivityBulkIdentifierMapping, ActivityBulkMutationResult, ActivityDetails,
    ActivityFinalCashMigrationUpdate, ActivityFinalCashMigrationWriteResult,
    ActivityRepositoryTrait, ActivitySearchResponse, ActivitySearchResponseMeta,
    ActivitySplitEffect, ActivityUpdate, ActivityUpsert, BulkUpsertResult, CashLedgerActivity,
    ImportMapping, ImportTemplate, IncomeData, NewActivity, Sort, SuppressedActivity,
    ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT, INCOME_ACTIVITY_TYPES,
    TRADING_ACTIVITY_TYPES,
};
use wealthfolio_core::assets::{contract_multiplier_from_asset_metadata, InstrumentType};
use wealthfolio_core::limits::ContributionActivity;
use wealthfolio_core::{Error, Result};

use super::deletions::{
    expand_to_source_groups_tx, list_activity_deletions_tx, load_suppressed_activity_keys_tx,
    record_activity_deletion_tx, restore_activity_deletion_tx,
};
use super::model::{
    ActivityDB, ActivityDetailsDB, CashLedgerActivityDB, ImportAccountTemplateDB, ImportTemplateDB,
};
use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::{
    accounts, activities, activity_taxonomy_assignments, assets, import_account_templates,
    import_runs, import_templates, spending_activity_splits,
};
use crate::spending::activity_assignments::ActivityTaxonomyAssignmentDB;
use crate::spending::activity_splits::ActivitySplitDB;
use crate::spending::activity_sync::should_sync_activity_local_id_outbox;
use crate::spending::payees::{clear_transfer_payee_tx, imported_names, save_imported_name_tx};
use crate::sync::broker_activity_patch::{
    apply_pending_broker_activity_user_patches_tx, broker_activity_identity,
    broker_activity_user_overlay_changed, broker_activity_user_patch_request,
};
use crate::sync::should_sync_outbox_for_activity;
use crate::utils::{chunk_for_sqlite, SQLITE_MAX_PARAMS_CHUNK};
use async_trait::async_trait;
use diesel::dsl::{max, min, sql};
use num_traits::Zero;
use sha2::{Digest, Sha256};
use wealthfolio_spending::cash_activities::model::CashFlowBucket;

/// Repository for managing activity data in the database
pub struct ActivityRepository {
    pool: Arc<Pool<ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

/// Shared physical deletion and outbox policy. Reviewed callers must name every
/// row the existing source-group cascade would remove; validate before any write.
fn delete_activity_rows_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    delete_ids: &[String],
    checked: bool,
) -> Result<Vec<Activity>> {
    if checked {
        let expected: HashSet<&str> = delete_ids.iter().map(String::as_str).collect();
        if expected.is_empty() || expected.len() != delete_ids.len() {
            return Err(ActivityError::InvalidData(
                "Deletion requires distinct activity ids".into(),
            )
            .into());
        }
        let rows = activities::table
            .filter(activities::id.eq_any(delete_ids))
            .select(ActivityDB::as_select())
            .load::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        if rows.len() != expected.len() {
            return Err(ActivityError::InvalidData(
                "Activity changed; prepare deletion again".into(),
            )
            .into());
        }
        let groups: HashSet<&str> = rows
            .iter()
            .filter_map(|row| row.source_group_id.as_deref())
            .collect();
        let grouped_ids = activities::table
            .filter(activities::source_group_id.eq_any(groups))
            .select(activities::id)
            .load::<String>(tx.conn())
            .map_err(StorageError::from)?;
        if grouped_ids.iter().any(|id| !expected.contains(id.as_str())) {
            return Err(ActivityError::InvalidData(
                "Activity group contains unreviewed rows; prepare deletion again or void the activity instead"
                    .into(),
            )
            .into());
        }
    }
    let mut deleted = Vec::new();
    let delete_id_set: std::collections::HashSet<&str> =
        delete_ids.iter().map(|s| s.as_str()).collect();
    let mut already_deleted: std::collections::HashSet<String> = std::collections::HashSet::new();

    for delete_id in delete_ids {
        if already_deleted.contains(delete_id) {
            continue;
        }
        let activity_db = activities::table
            .select(ActivityDB::as_select())
            .find(delete_id)
            .first::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        if let Some(ref group_id) = activity_db.source_group_id.clone() {
            let counterpart_ids: Vec<String> = activities::table
                .filter(activities::source_group_id.eq(group_id))
                .filter(activities::id.ne(delete_id))
                .select(activities::id)
                .load::<String>(tx.conn())
                .map_err(StorageError::from)?;
            for cid in counterpart_ids {
                if already_deleted.contains(&cid) {
                    continue;
                }
                if delete_id_set.contains(cid.as_str()) {
                    // Explicitly in delete list — main loop will handle it
                    continue;
                }
                let cp_db = activities::table
                    .select(ActivityDB::as_select())
                    .find(&cid)
                    .first::<ActivityDB>(tx.conn())
                    .map_err(StorageError::from)?;
                record_activity_deletion_tx(tx.conn(), &cp_db)?;
                diesel::delete(activities::table.filter(activities::id.eq(&cid)))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                if should_sync_raw_activity_outbox(&cp_db) {
                    tx.delete::<ActivityDB>(cid.clone());
                }
                deleted.push(Activity::from(cp_db));
                already_deleted.insert(cid);
            }
        }
        record_activity_deletion_tx(tx.conn(), &activity_db)?;
        diesel::delete(activities::table.filter(activities::id.eq(delete_id)))
            .execute(tx.conn())
            .map_err(StorageError::from)?;
        if should_sync_raw_activity_outbox(&activity_db) {
            tx.delete::<ActivityDB>(delete_id.clone());
        }
        deleted.push(Activity::from(activity_db));
        already_deleted.insert(delete_id.clone());
    }
    Ok(deleted)
}

fn apply_string_patch(existing: Option<String>, patch: Option<Option<String>>) -> Option<String> {
    match patch {
        None => existing,
        Some(value) => value,
    }
}

fn apply_decimal_patch(existing: Option<String>, patch: Option<Option<Decimal>>) -> Option<String> {
    match patch {
        None => existing,
        Some(None) => None,
        Some(Some(value)) => Some(value.to_string()),
    }
}

fn provider_account_id_for_account(
    conn: &mut SqliteConnection,
    account_id: &str,
) -> Result<Option<String>> {
    let provider_account_id = accounts::table
        .find(account_id)
        .select(accounts::provider_account_id)
        .first::<Option<String>>(conn)
        .optional()
        .map_err(StorageError::from)?;
    Ok(provider_account_id.flatten())
}

fn provider_account_id_for_broker_activity(
    conn: &mut SqliteConnection,
    activity: &ActivityDB,
) -> Result<Option<String>> {
    if let Some(import_run_id) = activity.import_run_id.as_deref() {
        if let Some(import_account_id) = import_runs::table
            .find(import_run_id)
            .select(import_runs::account_id)
            .first::<String>(conn)
            .optional()
            .map_err(StorageError::from)?
        {
            if let Some(provider_account_id) =
                provider_account_id_for_account(conn, &import_account_id)?
            {
                return Ok(Some(provider_account_id));
            }
        }
    }

    provider_account_id_for_account(conn, &activity.account_id)
}

fn should_sync_raw_activity_outbox(activity: &ActivityDB) -> bool {
    should_sync_outbox_for_activity(
        activity.source_system.as_deref(),
        activity.is_user_modified != 0,
        activity.import_run_id.as_deref(),
        activity.source_record_id.as_deref(),
    )
}

fn is_broker_origin_activity(activity: &ActivityDB) -> bool {
    let source_system = activity
        .source_system
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_uppercase());

    if matches!(source_system.as_deref(), Some("MANUAL" | "CSV")) {
        return false;
    }

    activity
        .import_run_id
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        || activity
            .source_record_id
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
}

fn should_sync_transfer_pair_raw_outbox(a: &ActivityDB, b: &ActivityDB) -> bool {
    if is_broker_origin_activity(a) || is_broker_origin_activity(b) {
        return false;
    }

    should_sync_raw_activity_outbox(a) && should_sync_raw_activity_outbox(b)
}

fn queue_activity_update_outbox(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    before: &ActivityDB,
    after: &ActivityDB,
    provider_account_id: Option<&str>,
) -> Result<()> {
    if broker_activity_identity(
        after.source_system.as_deref(),
        provider_account_id,
        after.source_record_id.as_deref(),
    )
    .is_some()
    {
        if broker_activity_user_overlay_changed(before, after) {
            if let Some(request) =
                broker_activity_user_patch_request(before, after, provider_account_id)?
            {
                tx.queue_outbox(request);
            }
        }
    } else {
        tx.update(after)?;
    }

    Ok(())
}

pub(crate) fn activity_update_invalidates_spending_splits(
    before: &ActivityDB,
    after: &ActivityDB,
) -> bool {
    before.account_id != after.account_id
        || before.activity_type != after.activity_type
        || type_override(before.activity_type_override.as_deref())
            != type_override(after.activity_type_override.as_deref())
        || before.subtype != after.subtype
        || !same_decimal(before.amount.as_deref(), after.amount.as_deref())
        || before.source_group_id != after.source_group_id
}

/// Whether two stored numbers are the same: "60" and "60.00" are.
pub(crate) fn same_decimal(before: Option<&str>, after: Option<&str>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => {
            match (Decimal::from_str(before), Decimal::from_str(after)) {
                (Ok(before), Ok(after)) => before == after,
                _ => before == after,
            }
        }
        (before, after) => before == after,
    }
}

fn project_activity_update(
    conn: &mut SqliteConnection,
    existing: &ActivityDB,
    update: &ActivityUpdate,
) -> Result<ActivityDB> {
    let existing_type = effective_activity_type(existing);
    let was_transfer = matches!(
        existing_type,
        ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
    );
    // A paired unlink in the same batch (its pair checked before any write)
    // detaches the row, so it may change type.
    if was_transfer
        && update.activity_type != existing_type
        && update.unlink_transfer_pair_id.is_none()
        && source_group_blocks_transfer_link(conn, existing.source_group_id.as_deref())?
    {
        return Err(ActivityError::InvalidData(
            "Unlink the transfer pair before changing its activity type".into(),
        )
        .into());
    }
    let asset_patch_supplied = update.asset.is_some();
    let subtype_patch = update.subtype.clone();
    let existing_activity_type = existing.activity_type.clone();
    let existing_activity_type_override = existing.activity_type_override.clone();
    let provider_account_id = provider_account_id_for_broker_activity(conn, existing)?;
    let existing = existing.clone();
    let mut activity_to_update: ActivityDB = update.clone().into();
    // Preserve fields from existing record that shouldn't be overwritten
    let ActivityDB {
        asset_id,
        created_at,
        fx_rate,
        source_system,
        source_record_id,
        source_group_id,
        idempotency_key,
        import_run_id,
        activity_type_override,
        source_type,
        subtype,
        settlement_date,
        metadata,
        quantity,
        unit_price,
        amount,
        fee,
        tax,
        status,
        needs_review,
        notes,
        ..
    } = existing;

    activity_to_update.created_at = created_at;
    if !asset_patch_supplied {
        activity_to_update.asset_id = asset_id;
    }
    activity_to_update.notes = apply_string_patch(notes, update.notes.clone());
    activity_to_update.quantity = apply_decimal_patch(quantity, update.quantity);
    activity_to_update.unit_price = apply_decimal_patch(unit_price, update.unit_price);
    activity_to_update.amount = apply_decimal_patch(amount, update.amount);
    activity_to_update.fee = apply_decimal_patch(fee, update.fee);
    activity_to_update.tax = apply_decimal_patch(tax, update.tax);
    if update.status.is_none() {
        activity_to_update.status = status;
    }
    activity_to_update.fx_rate = apply_decimal_patch(fx_rate, update.fx_rate);
    activity_to_update.needs_review = update.needs_review.map(i32::from).unwrap_or(needs_review);
    // Preserve source identity fields
    if activity_to_update.source_system.is_none() {
        activity_to_update.source_system = source_system;
    }
    if activity_to_update.source_record_id.is_none() {
        activity_to_update.source_record_id = source_record_id;
    }
    if activity_to_update.source_group_id.is_none() {
        activity_to_update.source_group_id = source_group_id;
    }
    if activity_to_update.idempotency_key.is_none() {
        activity_to_update.idempotency_key = idempotency_key;
    }
    if activity_to_update.import_run_id.is_none() {
        activity_to_update.import_run_id = import_run_id;
    }
    // Preserve classification fields
    if type_override(activity_to_update.activity_type_override.as_deref()).is_none() {
        activity_to_update.activity_type_override = activity_type_override;
    }
    if activity_to_update.source_type.is_none() {
        activity_to_update.source_type = source_type;
    }
    activity_to_update.subtype = match subtype_patch {
        Some(value) if value.trim().is_empty() => None,
        Some(value) => Some(value),
        None => subtype,
    };
    if activity_to_update.settlement_date.is_none() {
        activity_to_update.settlement_date = settlement_date;
    }
    if activity_to_update.metadata.is_none() {
        activity_to_update.metadata = metadata;
    }
    clear_invalid_source_group_for_external_transfer(conn, &mut activity_to_update)?;
    preserve_source_classification(
        &mut activity_to_update,
        &existing_activity_type,
        existing_activity_type_override.as_deref(),
        provider_account_id.as_deref(),
        update.unlink_transfer_pair_id.is_some() || update.retype,
    );
    activity_to_update.activity_type_override =
        stored_type_override(activity_to_update.activity_type_override.as_deref());
    if was_transfer
        && matches!(
            effective_activity_type(&activity_to_update),
            "DEPOSIT" | "WITHDRAWAL" | "CREDIT"
        )
    {
        activity_to_update.source_group_id = None;
    }
    Ok(activity_to_update)
}

fn split_effect(
    conn: &mut SqliteConnection,
    before: &ActivityDB,
    after: &ActivityDB,
) -> Result<ActivitySplitEffect> {
    let splits = spending_activity_splits::table
        .filter(spending_activity_splits::activity_id.eq(&before.id))
        .order(spending_activity_splits::id.asc())
        .select(ActivitySplitDB::as_select())
        .load::<ActivitySplitDB>(conn)
        .map_err(StorageError::from)?;
    let assignments = activity_taxonomy_assignments::table
        .filter(activity_taxonomy_assignments::activity_id.eq(&before.id))
        .order(activity_taxonomy_assignments::id.asc())
        .select(ActivityTaxonomyAssignmentDB::as_select())
        .load::<ActivityTaxonomyAssignmentDB>(conn)
        .map_err(StorageError::from)?;
    let invalidates = activity_update_invalidates_spending_splits(before, after);
    let hidden = invalidates && !splits.is_empty() && !assignments.is_empty();
    let state = serde_json::to_vec(&(before, &splits, &assignments))
        .map_err(|_| ActivityError::InvalidData("Unable to review split effects".into()))?;
    Ok(ActivitySplitEffect {
        activity_id: before.id.clone(),
        removed_splits: if invalidates { splits.len() } else { 0 },
        has_retained_category_assignment: hidden,
        fingerprint: hex::encode(Sha256::digest(state)),
    })
}

fn validate_split_review(
    conn: &mut SqliteConnection,
    before: &ActivityDB,
    after: &ActivityDB,
    update: &ActivityUpdate,
) -> Result<()> {
    if let Some(review) = &update.split_review {
        let current = split_effect(conn, before, after)?;
        if review
            .iter()
            .filter(|effect| effect.activity_id == before.id)
            .count()
            != 1
            || !review.contains(&current)
        {
            return Err(ActivityError::InvalidData(
                "Activity or allocations changed; review this edit again".into(),
            )
            .into());
        }
    }
    Ok(())
}

fn clear_spending_splits_for_activity_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    activity_id: &str,
) -> Result<()> {
    let existing_ids = spending_activity_splits::table
        .filter(spending_activity_splits::activity_id.eq(activity_id))
        .select(spending_activity_splits::id)
        .load::<String>(tx.conn())
        .map_err(StorageError::from)?;
    if existing_ids.is_empty() {
        return Ok(());
    }

    let should_sync = should_sync_activity_local_id_outbox(tx.conn(), activity_id)?;
    diesel::delete(
        spending_activity_splits::table
            .filter(spending_activity_splits::activity_id.eq(activity_id)),
    )
    .execute(tx.conn())
    .map_err(StorageError::from)?;

    if should_sync {
        for id in existing_ids {
            tx.delete::<ActivitySplitDB>(id);
        }
    }

    Ok(())
}

/// A linked transfer is neither spending nor income, so its legs drop those
/// categories. Savings categories stay: they label a transfer out of Spending.
fn clear_cash_flow_categories_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    activity_id: &str,
) -> Result<()> {
    let taxonomies: Vec<&str> = [CashFlowBucket::Spending, CashFlowBucket::Income]
        .into_iter()
        .filter_map(CashFlowBucket::taxonomy_id)
        .collect();
    let existing_ids = activity_taxonomy_assignments::table
        .filter(activity_taxonomy_assignments::activity_id.eq(activity_id))
        .filter(activity_taxonomy_assignments::taxonomy_id.eq_any(taxonomies))
        .select(activity_taxonomy_assignments::id)
        .load::<String>(tx.conn())
        .map_err(StorageError::from)?;
    if existing_ids.is_empty() {
        return Ok(());
    }

    let should_sync = should_sync_activity_local_id_outbox(tx.conn(), activity_id)?;
    diesel::delete(
        activity_taxonomy_assignments::table
            .filter(activity_taxonomy_assignments::id.eq_any(&existing_ids)),
    )
    .execute(tx.conn())
    .map_err(StorageError::from)?;

    if should_sync {
        for id in existing_ids {
            tx.delete::<ActivityTaxonomyAssignmentDB>(id);
        }
    }

    Ok(())
}

fn preserve_source_classification(
    activity: &mut ActivityDB,
    existing_activity_type: &str,
    existing_activity_type_override: Option<&str>,
    provider_account_id: Option<&str>,
    type_chosen: bool,
) {
    // Echoing the displayed type is not a reclassification. Keep both source
    // facts intact, including legacy manual rows with a type override.
    if activity.activity_type
        == type_override(existing_activity_type_override).unwrap_or(existing_activity_type)
    {
        activity.activity_type = existing_activity_type.to_string();
        activity.activity_type_override = existing_activity_type_override.map(str::to_string);
        return;
    }
    if broker_activity_identity(
        activity.source_system.as_deref(),
        provider_account_id,
        activity.source_record_id.as_deref(),
    )
    .is_none()
    {
        // A legacy override goes when the row is given a type of its own: a
        // type that is neither the stored nor the displayed one, a type the
        // user chose (a retype, or a leg leaving its pair under a new type),
        // or a cash reclassification. Sending the stored type alone, as plain
        // edits may, keeps the override.
        let effective =
            type_override(existing_activity_type_override).unwrap_or(existing_activity_type);
        let retyped = activity.activity_type != existing_activity_type || type_chosen;
        if retyped
            || matches!(
                (effective, activity.activity_type.as_str()),
                ("WITHDRAWAL", ACTIVITY_TYPE_TRANSFER_OUT)
                    | (ACTIVITY_TYPE_TRANSFER_OUT, "WITHDRAWAL")
                    | ("DEPOSIT", ACTIVITY_TYPE_TRANSFER_IN)
                    | (ACTIVITY_TYPE_TRANSFER_IN, "DEPOSIT")
                    | ("CREDIT", ACTIVITY_TYPE_TRANSFER_IN)
                    | (ACTIVITY_TYPE_TRANSFER_IN, "CREDIT")
            )
        {
            activity.activity_type_override = None;
        }
        return;
    }

    let requested_activity_type = activity.activity_type.clone();
    activity.activity_type = existing_activity_type.to_string();
    activity.activity_type_override = if requested_activity_type == activity.activity_type {
        None
    } else {
        Some(requested_activity_type)
    };
}

fn set_transfer_flow_external(metadata: Option<String>, is_external: bool) -> Option<String> {
    let mut value = metadata
        .and_then(|metadata| serde_json::from_str::<serde_json::Value>(&metadata).ok())
        .unwrap_or_else(|| serde_json::json!({}));

    if !value.is_object() {
        value = serde_json::json!({});
    }

    let object = value
        .as_object_mut()
        .expect("transfer metadata value should be an object");
    let flow = object
        .entry("flow")
        .or_insert_with(|| serde_json::json!({}));
    if !flow.is_object() {
        *flow = serde_json::json!({});
    }
    if let Some(flow_object) = flow.as_object_mut() {
        flow_object.insert("is_external".to_string(), serde_json::json!(is_external));
    }

    Some(value.to_string())
}

fn transfer_flow_is_external(metadata: Option<&str>) -> bool {
    metadata
        .and_then(|metadata| serde_json::from_str::<serde_json::Value>(metadata).ok())
        .and_then(|value| {
            value
                .get("flow")
                .and_then(|flow| flow.get("is_external"))
                .and_then(|value| value.as_bool())
        })
        .unwrap_or(false)
}

fn link_transfer_tolerance() -> Decimal {
    Decimal::new(1, 6)
}

fn non_cash_transfer_asset_key(activity: &ActivityDB) -> Option<String> {
    activity
        .asset_id
        .as_deref()
        .map(str::trim)
        .filter(|asset_id| !asset_id.is_empty())
        .filter(|asset_id| !is_cash_symbol(asset_id))
        .map(str::to_uppercase)
}

fn effective_activity_type(activity: &ActivityDB) -> &str {
    wealthfolio_core::activities::effective_activity_type(
        &activity.activity_type,
        activity.activity_type_override.as_deref(),
    )
}

/// The characters Rust's `str::trim` strips (Unicode White_Space), as a
/// SQLite list, so SQL and Rust agree on what a blank override is. The
/// projection triggers trim the same list.
pub(crate) const SQL_WHITESPACE: &str = "char(9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288)";

/// An activity's effective type in SQL, `table` naming the activities table:
/// its override when not blank, else its stored type, as core's
/// `effective_activity_type` and the engine read it (engine rules §5). Every
/// query reads the type through this.
pub(crate) fn effective_type_sql(table: &str) -> String {
    format!(
        "COALESCE(NULLIF(TRIM({table}.activity_type_override, {SQL_WHITESPACE}), ''), {table}.activity_type)"
    )
}

fn source_group_blocks_transfer_link(
    conn: &mut SqliteConnection,
    source_group_id: Option<&str>,
) -> Result<bool> {
    let Some(group_id) = source_group_id.filter(|group_id| !group_id.trim().is_empty()) else {
        return Ok(false);
    };

    let group_activities = activities::table
        .filter(activities::source_group_id.eq(group_id))
        .select(ActivityDB::as_select())
        .load::<ActivityDB>(conn)
        .map_err(StorageError::from)?;
    if group_activities.len() != 2 {
        return Ok(false);
    }

    let transfer_in = group_activities
        .iter()
        .find(|activity| effective_activity_type(activity) == ACTIVITY_TYPE_TRANSFER_IN);
    let transfer_out = group_activities
        .iter()
        .find(|activity| effective_activity_type(activity) == ACTIVITY_TYPE_TRANSFER_OUT);

    let (Some(transfer_in), Some(transfer_out)) = (transfer_in, transfer_out) else {
        return Ok(false);
    };
    if transfer_in.account_id == transfer_out.account_id {
        return Ok(is_same_account_cash_fx_conversion_db(
            transfer_in,
            transfer_out,
        ));
    }

    Ok(validate_link_transfer_asset_shape(transfer_in, transfer_out).is_ok())
}

fn clear_invalid_source_group_for_external_transfer(
    conn: &mut SqliteConnection,
    activity: &mut ActivityDB,
) -> Result<()> {
    let is_transfer = matches!(
        effective_activity_type(activity),
        ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
    );
    if !is_transfer || !transfer_flow_is_external(activity.metadata.as_deref()) {
        return Ok(());
    }
    if !source_group_blocks_transfer_link(conn, activity.source_group_id.as_deref())? {
        activity.source_group_id = None;
    }
    Ok(())
}

fn parse_optional_decimal(value: Option<&String>) -> Option<Decimal> {
    value
        .and_then(|value| Decimal::from_str(value.trim()).ok())
        .map(|value| value.abs())
}

fn has_positive_cash_amount(activity: &ActivityDB) -> bool {
    parse_optional_decimal(activity.amount.as_ref()).is_some_and(|amount| !amount.is_zero())
}

fn is_same_account_cash_fx_conversion_db(
    transfer_in: &ActivityDB,
    transfer_out: &ActivityDB,
) -> bool {
    transfer_in.account_id == transfer_out.account_id
        && non_cash_transfer_asset_key(transfer_in).is_none()
        && non_cash_transfer_asset_key(transfer_out).is_none()
        && has_positive_cash_amount(transfer_in)
        && has_positive_cash_amount(transfer_out)
        && !transfer_in
            .currency
            .trim()
            .eq_ignore_ascii_case(transfer_out.currency.trim())
}

fn validate_link_transfer_asset_shape(
    transfer_in: &ActivityDB,
    transfer_out: &ActivityDB,
) -> Result<()> {
    let in_asset = non_cash_transfer_asset_key(transfer_in);
    let out_asset = non_cash_transfer_asset_key(transfer_out);
    if in_asset.is_none() && out_asset.is_none() {
        return Ok(());
    }

    if in_asset != out_asset {
        return Err(Error::from(ActivityError::InvalidData(
            "Security transfer legs use different assets".to_string(),
        )));
    }

    let in_qty = parse_optional_decimal(transfer_in.quantity.as_ref());
    let out_qty = parse_optional_decimal(transfer_out.quantity.as_ref());
    match (in_qty, out_qty) {
        (Some(in_qty), Some(out_qty)) if (in_qty - out_qty).abs() <= link_transfer_tolerance() => {
            Ok(())
        }
        (Some(_), Some(_)) => Err(Error::from(ActivityError::InvalidData(
            "Security transfer legs use different quantities".to_string(),
        ))),
        _ => Err(Error::from(ActivityError::InvalidData(
            "Security transfer legs must both include quantity".to_string(),
        ))),
    }
}

fn load_transfer_unlink_pair(
    conn: &mut SqliteConnection,
    activity_a_id: &str,
    activity_b_id: &str,
) -> Result<(ActivityDB, ActivityDB)> {
    if activity_a_id == activity_b_id {
        return Err(
            ActivityError::InvalidData("Cannot unlink an activity from itself".into()).into(),
        );
    }
    let a = activities::table
        .select(ActivityDB::as_select())
        .find(activity_a_id)
        .first::<ActivityDB>(conn)
        .map_err(|e| Error::from(ActivityError::NotFound(e.to_string())))?;
    let b = activities::table
        .select(ActivityDB::as_select())
        .find(activity_b_id)
        .first::<ActivityDB>(conn)
        .map_err(|e| Error::from(ActivityError::NotFound(e.to_string())))?;

    let (transfer_in, transfer_out) =
        match (effective_activity_type(&a), effective_activity_type(&b)) {
            (ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT) => (a, b),
            (ACTIVITY_TYPE_TRANSFER_OUT, ACTIVITY_TYPE_TRANSFER_IN) => (b, a),
            _ => {
                return Err(Error::from(ActivityError::InvalidData(
                    "Unlinking requires one TRANSFER_IN and one TRANSFER_OUT activity".to_string(),
                )));
            }
        };

    let Some(in_group_id) = transfer_in.source_group_id.clone() else {
        return Err(Error::from(ActivityError::InvalidData(
            "Both activities must already be linked".to_string(),
        )));
    };
    let Some(out_group_id) = transfer_out.source_group_id.clone() else {
        return Err(Error::from(ActivityError::InvalidData(
            "Both activities must already be linked".to_string(),
        )));
    };
    if in_group_id != out_group_id {
        return Err(Error::from(ActivityError::InvalidData(
            "Selected activities belong to different linked transfers".to_string(),
        )));
    }

    Ok((transfer_in, transfer_out))
}

fn unlink_transfer_pair_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    mut transfer_in: ActivityDB,
    mut transfer_out: ActivityDB,
) -> Result<(ActivityDB, ActivityDB)> {
    let now = chrono::Utc::now().to_rfc3339();
    // A leg retyped in the same save is no longer a transfer, and on a CREDIT
    // the flag would make the row count as an external flow.
    let mark_external = |activity: &ActivityDB, metadata: Option<String>| {
        if matches!(
            effective_activity_type(activity),
            ACTIVITY_TYPE_TRANSFER_IN | ACTIVITY_TYPE_TRANSFER_OUT
        ) {
            set_transfer_flow_external(metadata, true)
        } else {
            metadata
        }
    };
    transfer_in.source_group_id = None;
    transfer_in.metadata = mark_external(&transfer_in, transfer_in.metadata.clone());
    transfer_in.is_user_modified = 1;
    transfer_in.updated_at = now.clone();
    transfer_out.source_group_id = None;
    transfer_out.metadata = mark_external(&transfer_out, transfer_out.metadata.clone());
    transfer_out.is_user_modified = 1;
    transfer_out.updated_at = now;

    let updated_in = diesel::update(activities::table.find(&transfer_in.id))
        .set((
            activities::source_group_id.eq(None::<String>),
            activities::metadata.eq(transfer_in.metadata.clone()),
            activities::is_user_modified.eq(1),
            activities::updated_at.eq(&transfer_in.updated_at),
        ))
        .get_result::<ActivityDB>(tx.conn())
        .map_err(StorageError::from)?;
    let updated_out = diesel::update(activities::table.find(&transfer_out.id))
        .set((
            activities::source_group_id.eq(None::<String>),
            activities::metadata.eq(transfer_out.metadata.clone()),
            activities::is_user_modified.eq(1),
            activities::updated_at.eq(&transfer_out.updated_at),
        ))
        .get_result::<ActivityDB>(tx.conn())
        .map_err(StorageError::from)?;

    Ok((updated_in, updated_out))
}

/// Unlinks a restored transfer leg whose counterpart could not come back,
/// because its account or asset is gone. It still claims to have moved money
/// between the user's own accounts, with nothing on the other side. It is left as
/// unlinking the pair by hand leaves it, which a sync does not undo. Its splits go,
/// as they do when an edit changes the group: they were for a transfer.
fn unlink_lone_transfer_leg_tx(conn: &mut SqliteConnection, leg: ActivityDB) -> Result<ActivityDB> {
    let Some(group_id) = leg.source_group_id.as_deref() else {
        return Ok(leg);
    };
    let counterpart_type = match effective_activity_type(&leg) {
        ACTIVITY_TYPE_TRANSFER_IN => ACTIVITY_TYPE_TRANSFER_OUT,
        ACTIVITY_TYPE_TRANSFER_OUT => ACTIVITY_TYPE_TRANSFER_IN,
        _ => return Ok(leg),
    };
    let group = activities::table
        .filter(activities::source_group_id.eq(group_id))
        .select(ActivityDB::as_select())
        .load::<ActivityDB>(conn)
        .map_err(StorageError::from)?;
    if group
        .iter()
        .any(|row| effective_activity_type(row) == counterpart_type)
    {
        return Ok(leg);
    }
    diesel::delete(
        spending_activity_splits::table.filter(spending_activity_splits::activity_id.eq(&leg.id)),
    )
    .execute(conn)
    .map_err(StorageError::from)?;
    diesel::update(activities::table.find(&leg.id))
        .set((
            activities::source_group_id.eq(None::<String>),
            activities::metadata.eq(set_transfer_flow_external(leg.metadata, true)),
            activities::is_user_modified.eq(1),
            activities::updated_at.eq(chrono::Utc::now().to_rfc3339()),
        ))
        .get_result::<ActivityDB>(conn)
        .map_err(StorageError::from)
        .map_err(Error::from)
}

// Inherent methods for ActivityRepository
impl ActivityRepository {
    /// Creates a new ActivityRepository instance
    pub fn new(pool: Arc<Pool<ConnectionManager<SqliteConnection>>>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }

    fn naive_date_start_utc(date: NaiveDate) -> DateTime<Utc> {
        DateTime::from_naive_utc_and_offset(date.and_time(NaiveTime::MIN), Utc)
    }

    #[allow(clippy::too_many_arguments)]
    fn search_activities_with_utc_bounds(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
        include_archived: bool,
    ) -> Result<ActivitySearchResponse> {
        let mut conn = get_connection(&self.pool)?;

        let offset = page * page_size;

        let create_base_query = |_conn: &SqliteConnection| {
            let mut query = activities::table
                .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
                .left_join(assets::table.on(activities::asset_id.eq(assets::id.nullable())))
                .into_boxed();

            if !include_archived {
                query = query.filter(accounts::is_archived.eq(false));
            }

            if let Some(ref activity_ids) = activity_id_filter {
                query = query.filter(activities::id.eq_any(activity_ids));
            }
            if let Some(ref asset_ids) = asset_id_filter {
                query = query.filter(activities::asset_id.eq_any(asset_ids));
            }
            if let Some(ref account_ids) = account_id_filter {
                query = query.filter(activities::account_id.eq_any(account_ids));
            }
            if let Some(ref activity_types) = activity_type_filter {
                query = query
                    .filter(sql::<Text>(&effective_type_sql("activities")).eq_any(activity_types));
            }
            if let Some(ref keyword) = asset_id_keyword {
                let pattern = format!("%{}%", keyword);
                query = query.filter(
                    assets::id
                        .like(pattern.clone())
                        .or(assets::name.like(pattern.clone()))
                        .or(assets::display_code.like(pattern.clone()))
                        .or(activities::subtype.like(pattern.clone()))
                        .or(activities::notes.like(pattern.clone()))
                        .or(activities::description.like(pattern)),
                );
            }
            if let Some(needs_review) = needs_review_filter {
                query = query.filter(activities::needs_review.eq(i32::from(needs_review)));
            }
            if let Some(from_utc) = date_from_utc {
                query = query.filter(activities::activity_date.ge(from_utc.to_rfc3339()));
            }
            if let Some(to_utc) = date_to_utc_exclusive {
                query = query.filter(activities::activity_date.lt(to_utc.to_rfc3339()));
            }
            if let Some(ref instrument_types) = instrument_type_filter {
                query = query.filter(assets::instrument_type.eq_any(instrument_types));
            }

            if let Some(ref sort) = sort {
                match sort.id.as_str() {
                    "date" => {
                        // Same-instant rows (date-only imports) follow the
                        // engine's application order (created_at, then id),
                        // reversed for newest-first, so a row never appears
                        // above one the engine applied after it.
                        if sort.desc {
                            query = query.order((
                                activities::activity_date.desc(),
                                activities::created_at.desc(),
                                activities::id.desc(),
                            ));
                        } else {
                            query = query.order((
                                activities::activity_date.asc(),
                                activities::created_at.asc(),
                                activities::id.asc(),
                            ));
                        }
                    }
                    "activityType" => {
                        if sort.desc {
                            query =
                                query.order(sql::<Text>(&effective_type_sql("activities")).desc());
                        } else {
                            query =
                                query.order(sql::<Text>(&effective_type_sql("activities")).asc());
                        }
                    }
                    "assetSymbol" => {
                        if sort.desc {
                            query = query.order(activities::asset_id.desc());
                        } else {
                            query = query.order(activities::asset_id.asc());
                        }
                    }
                    "accountName" => {
                        if sort.desc {
                            query = query.order(accounts::name.desc());
                        } else {
                            query = query.order(accounts::name.asc());
                        }
                    }
                    _ => {
                        query = query.order((
                            activities::activity_date.desc(),
                            activities::created_at.desc(),
                            activities::id.desc(),
                        ))
                    }
                }
            } else {
                query = query.order((
                    activities::activity_date.desc(),
                    activities::created_at.desc(),
                    activities::id.desc(),
                ));
            }

            query
        };

        let total_row_count = create_base_query(&conn)
            .count()
            .get_result::<i64>(&mut conn)
            .map_err(StorageError::from)?;

        let results_db = create_base_query(&conn)
            .select((
                (
                    activities::id,
                    activities::account_id,
                    activities::asset_id,
                    sql::<Text>(&effective_type_sql("activities")),
                    activities::subtype,
                    activities::status,
                    activities::activity_date,
                    activities::quantity,
                    activities::unit_price,
                    activities::currency,
                    activities::fee,
                    activities::tax,
                    activities::amount,
                    activities::notes,
                    activities::fx_rate,
                    activities::needs_review,
                    activities::is_user_modified,
                    activities::source_system,
                    activities::source_record_id,
                    activities::source_group_id,
                    activities::idempotency_key,
                    activities::import_run_id,
                    activities::created_at,
                    activities::updated_at,
                    accounts::name,
                    accounts::currency,
                    assets::display_code.nullable(),
                    assets::name.nullable(),
                    assets::instrument_exchange_mic.nullable(),
                    assets::quote_mode.nullable(),
                    assets::instrument_type.nullable(),
                    activities::metadata,
                ),
                assets::metadata.nullable(),
                assets::quote_ccy.nullable(),
                activities::description,
            ))
            .limit(page_size)
            .offset(offset)
            .load::<(
                ActivityDetailsDB,
                Option<String>,
                Option<String>,
                Option<String>,
            )>(&mut conn)
            .map_err(StorageError::from)?;

        let results: Vec<ActivityDetails> = results_db
            .into_iter()
            .map(|(db, asset_metadata, asset_quote_ccy, description)| {
                let has_asset = db.asset_id.is_some();
                let instrument_type = db
                    .instrument_type
                    .as_deref()
                    .and_then(InstrumentType::from_db_str);
                let asset_metadata: Option<serde_json::Value> = asset_metadata
                    .as_deref()
                    .and_then(|value| serde_json::from_str(value).ok());
                let mut activity = ActivityDetails::from(db);
                activity.asset_quote_ccy = asset_quote_ccy;
                activity.description =
                    wealthfolio_core::activities::stored_description(description);
                activity.asset_contract_multiplier = has_asset.then(|| {
                    contract_multiplier_from_asset_metadata(
                        instrument_type.as_ref(),
                        asset_metadata.as_ref(),
                    )
                    .to_string()
                });
                activity
            })
            .collect();

        Ok(ActivitySearchResponse {
            data: results,
            meta: ActivitySearchResponseMeta { total_row_count },
        })
    }
}

/// Merges `final_cash_migration.legacy_amount` into an activity's metadata,
/// first write wins. Returns `None` when nothing should be written: the
/// breadcrumb already exists, or the stored metadata is not a JSON object
/// (never clobber unknown content).
enum LegacyBreadcrumb {
    /// The breadcrumb already exists (crash re-run); keep the original.
    NotNeeded,
    /// Write this metadata alongside the amount rewrite.
    Write(String),
    /// The stored metadata is not a JSON object, so the replaced amount has
    /// nowhere to be preserved - the rewrite must not proceed silently.
    Unrecordable,
}

fn final_cash_legacy_metadata(existing: Option<&str>, legacy_amount: &str) -> LegacyBreadcrumb {
    let mut metadata = match existing.filter(|raw| !raw.trim().is_empty()) {
        Some(raw) => match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(serde_json::Value::Object(map)) => map,
            // Never clobber unknown content - and never lose the replaced
            // amount either; the caller preserves the row instead.
            _ => return LegacyBreadcrumb::Unrecordable,
        },
        None => serde_json::Map::new(),
    };
    let entry = metadata
        .entry("final_cash_migration")
        .or_insert_with(|| serde_json::json!({}));
    let Some(object) = entry.as_object_mut() else {
        return LegacyBreadcrumb::Unrecordable;
    };
    if object.contains_key("legacy_amount") {
        return LegacyBreadcrumb::NotNeeded;
    }
    object.insert(
        "legacy_amount".to_string(),
        serde_json::Value::String(legacy_amount.to_string()),
    );
    LegacyBreadcrumb::Write(serde_json::Value::Object(metadata).to_string())
}

/// Final-cash floor (see `violates_final_cash_floor` in core): refuses to
/// persist a POSTED cash-bearing row that has no amount and no review flag.
/// Applied at every repository write door; the migration door is exempt by
/// design (its rewrites always flag the rows they cannot verify).
fn assert_final_cash_floor(activity_db: &ActivityDB) -> Result<()> {
    let effective_type = effective_activity_type(activity_db);
    let has_amount = activity_db
        .amount
        .as_deref()
        .is_some_and(|amount| !amount.trim().is_empty());
    if violates_final_cash_floor(
        effective_type,
        activity_db.asset_id.as_deref(),
        &activity_db.status,
        has_amount,
        activity_db.needs_review != 0,
    ) {
        return Err(Error::Validation(
            wealthfolio_core::errors::ValidationError::InvalidInput(format!(
                "Refusing to persist activity '{}': a posted {} with no final cash amount must be flagged for review",
                activity_db.id, effective_type
            )),
        ));
    }
    Ok(())
}

fn link_transfer_activities_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    activity_a_id: &str,
    activity_b_id: &str,
) -> Result<(Activity, Activity)> {
    use wealthfolio_core::activities::{ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT};

    if activity_a_id == activity_b_id {
        return Err(Error::from(ActivityError::InvalidData(
            "Cannot link an activity to itself".to_string(),
        )));
    }

    let a = activities::table
        .select(ActivityDB::as_select())
        .find(activity_a_id)
        .first::<ActivityDB>(tx.conn())
        .map_err(|e| Error::from(ActivityError::NotFound(e.to_string())))?;
    let b = activities::table
        .select(ActivityDB::as_select())
        .find(activity_b_id)
        .first::<ActivityDB>(tx.conn())
        .map_err(|e| Error::from(ActivityError::NotFound(e.to_string())))?;

    let (mut transfer_in, mut transfer_out) =
        match (effective_activity_type(&a), effective_activity_type(&b)) {
            (ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT) => (a, b),
            (ACTIVITY_TYPE_TRANSFER_OUT, ACTIVITY_TYPE_TRANSFER_IN) => (b, a),
            _ => {
                return Err(Error::from(ActivityError::InvalidData(
                    "Linking requires one TRANSFER_IN and one TRANSFER_OUT activity".to_string(),
                )));
            }
        };

    let in_group_blocks =
        source_group_blocks_transfer_link(tx.conn(), transfer_in.source_group_id.as_deref())?;
    // Linking a pair already linked to each other repairs it: it keeps
    // the group and clears an external marker left on either leg. Both
    // legs store the same persisted group id, and that group is a valid
    // pair, so it holds exactly these two.
    let shared_group = transfer_in
        .source_group_id
        .clone()
        .filter(|group_id| transfer_out.source_group_id.as_deref() == Some(group_id.as_str()));
    let linked_to_each_other = in_group_blocks && shared_group.is_some();
    if !linked_to_each_other
        && (in_group_blocks
            || source_group_blocks_transfer_link(
                tx.conn(),
                transfer_out.source_group_id.as_deref(),
            )?)
    {
        return Err(Error::from(ActivityError::InvalidData(
            "One or both activities are already linked to another transfer".to_string(),
        )));
    }
    if transfer_in.account_id == transfer_out.account_id
        && !is_same_account_cash_fx_conversion_db(&transfer_in, &transfer_out)
    {
        return Err(Error::from(ActivityError::InvalidData(
            "Same-account transfer links must be cash FX conversions with different currencies"
                .to_string(),
        )));
    }
    validate_link_transfer_asset_shape(&transfer_in, &transfer_out)?;

    let group_id = match shared_group {
        Some(group_id) if linked_to_each_other => group_id,
        _ => Uuid::new_v4().to_string(),
    };
    let now = chrono::Utc::now().to_rfc3339();

    transfer_in.source_group_id = Some(group_id.clone());
    transfer_in.metadata = set_transfer_flow_external(transfer_in.metadata, false);
    transfer_in.is_user_modified = 1;
    transfer_in.updated_at = now.clone();
    transfer_out.source_group_id = Some(group_id);
    transfer_out.metadata = set_transfer_flow_external(transfer_out.metadata, false);
    transfer_out.is_user_modified = 1;
    transfer_out.updated_at = now;

    let updated_in = diesel::update(activities::table.find(&transfer_in.id))
        .set((
            activities::source_group_id.eq(transfer_in.source_group_id.clone()),
            activities::metadata.eq(transfer_in.metadata.clone()),
            activities::is_user_modified.eq(transfer_in.is_user_modified),
            activities::updated_at.eq(&transfer_in.updated_at),
        ))
        .get_result::<ActivityDB>(tx.conn())
        .map_err(StorageError::from)?;
    let updated_out = diesel::update(activities::table.find(&transfer_out.id))
        .set((
            activities::source_group_id.eq(transfer_out.source_group_id.clone()),
            activities::metadata.eq(transfer_out.metadata.clone()),
            activities::is_user_modified.eq(transfer_out.is_user_modified),
            activities::updated_at.eq(&transfer_out.updated_at),
        ))
        .get_result::<ActivityDB>(tx.conn())
        .map_err(StorageError::from)?;

    if should_sync_transfer_pair_raw_outbox(&updated_in, &updated_out) {
        tx.update(&updated_in)?;
        tx.update(&updated_out)?;
    }
    // Money moved between the user's accounts has no payee or recurring
    // payment. A pair repaired keeps what was set on it since.
    if !linked_to_each_other {
        clear_transfer_payee_tx(tx, &updated_in.id)?;
        clear_transfer_payee_tx(tx, &updated_out.id)?;
    }

    Ok((Activity::from(updated_in), Activity::from(updated_out)))
}

fn bulk_mutate_activities_tx(
    tx: &mut crate::db::write_actor::DbWriteTx<'_>,
    creates: Vec<NewActivity>,
    updates: Vec<ActivityUpdate>,
    delete_ids: Vec<String>,
) -> Result<ActivityBulkMutationResult> {
    let mut unlink_pairs = Vec::new();
    let mut unlink_ids = HashSet::new();
    let mut unlink_edited_ids = HashSet::new();
    for update in &updates {
        if let Some(other_id) = &update.unlink_transfer_pair_id {
            unlink_edited_ids.insert(update.id.clone());
            if delete_ids.contains(&update.id)
                || delete_ids.contains(other_id)
                || updates.iter().any(|other| other.id == *other_id)
                || updates.iter().filter(|other| other.id == update.id).count() != 1
                || unlink_ids.contains(&update.id)
                || unlink_ids.contains(other_id)
                || update.split_review.is_none()
            {
                return Err(ActivityError::InvalidData(
                    "Paired unlink requires one edited leg and review of both legs".into(),
                )
                .into());
            }
            let pair = load_transfer_unlink_pair(tx.conn(), &update.id, other_id)?;
            // Checked in the writing transaction: the same two legs linked
            // again since the editor read them carry a new group.
            if let Some(expected_group) = &update.unlink_transfer_group_id {
                if pair.0.source_group_id.as_ref() != Some(expected_group) {
                    return Err(ActivityError::InvalidData(
                        "Transfer pair changed; refresh before editing".into(),
                    )
                    .into());
                }
            }
            let counterpart = if pair.0.id == *other_id {
                &pair.0
            } else {
                &pair.1
            };
            validate_split_review(tx.conn(), counterpart, counterpart, update)?;
            unlink_ids.insert(pair.0.id.clone());
            unlink_ids.insert(pair.1.id.clone());
            unlink_pairs.push(pair);
        }
    }
    let mut outcome = ActivityBulkMutationResult {
        deleted: delete_activity_rows_tx(tx, &delete_ids, false)?,
        ..Default::default()
    };

    for update in updates {
        update.validate()?;
        let existing_before_update = activities::table
            .select(ActivityDB::as_select())
            .find(&update.id)
            .first::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        let provider_account_id =
            provider_account_id_for_broker_activity(tx.conn(), &existing_before_update)?;
        let mut activity_db = project_activity_update(tx.conn(), &existing_before_update, &update)?;
        validate_split_review(tx.conn(), &existing_before_update, &activity_db, &update)?;
        activity_db.updated_at = chrono::Utc::now().to_rfc3339();
        assert_final_cash_floor(&activity_db)?;

        let updated_activity = diesel::update(activities::table.find(&activity_db.id))
            .set(&activity_db)
            .get_result::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        if activity_update_invalidates_spending_splits(&existing_before_update, &updated_activity) {
            clear_spending_splits_for_activity_tx(tx, &updated_activity.id)?;
        }
        if !unlink_ids.contains(&updated_activity.id) {
            queue_activity_update_outbox(
                tx,
                &existing_before_update,
                &updated_activity,
                provider_account_id.as_deref(),
            )?;
        }
        outcome.updated.push(Activity::from(updated_activity));
    }

    for (before_in, before_out) in unlink_pairs {
        let current_in = activities::table
            .find(&before_in.id)
            .first::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        let current_out = activities::table
            .find(&before_out.id)
            .first::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        let (after_in, after_out) = unlink_transfer_pair_tx(tx, current_in, current_out)?;
        let sync_pair = should_sync_transfer_pair_raw_outbox(&after_in, &after_out);
        for (before, after) in [(&before_in, &after_in), (&before_out, &after_out)] {
            if unlink_edited_ids.contains(&after.id) {
                let provider_account_id =
                    provider_account_id_for_broker_activity(tx.conn(), before)?;
                queue_activity_update_outbox(tx, before, after, provider_account_id.as_deref())?;
            } else if sync_pair {
                // The leg only unlinked syncs as a plain unlink would: not
                // when the pair has a broker leg.
                tx.update(after)?;
            }
            if let Some(row) = outcome.updated.iter_mut().find(|row| row.id == after.id) {
                *row = Activity::from(after.clone());
            } else {
                outcome.updated.push(Activity::from(after.clone()));
            }
        }
    }

    for mut new_activity in creates {
        new_activity.validate()?;
        let temp_id = new_activity.id.clone();
        let payee = new_activity.payee.take();
        let mut activity_db: ActivityDB = new_activity.into();
        // Always generate a new UUID for created activities
        let generated_id = Uuid::new_v4().to_string();
        activity_db.id = generated_id.clone();
        assert_final_cash_floor(&activity_db)?;
        let inserted_activity = diesel::insert_into(activities::table)
            .values(&activity_db)
            .get_result::<ActivityDB>(tx.conn())
            .map_err(StorageError::from)?;
        tx.insert(&inserted_activity)?;
        save_imported_name_tx(tx, &inserted_activity.id, payee)?;
        outcome
            .created
            .push(Activity::from(inserted_activity.clone()));
        outcome
            .created_mappings
            .push(ActivityBulkIdentifierMapping {
                temp_id: temp_id.filter(|id| !id.is_empty()),
                activity_id: generated_id,
            });
    }

    Ok(outcome)
}

// Implement the trait for the repository
#[async_trait]
impl ActivityRepositoryTrait for ActivityRepository {
    fn get_activity(&self, activity_id: &str) -> Result<Activity> {
        let mut conn = get_connection(&self.pool)?;
        let activity_db = activities::table
            .select(ActivityDB::as_select())
            .find(activity_id)
            .first::<ActivityDB>(&mut conn)
            .map_err(ActivityError::from)?;
        Ok(Activity::from(activity_db))
    }

    fn get_trading_activities(&self) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(accounts::id.eq(activities::account_id)))
            .filter(accounts::is_archived.eq(false))
            .filter(sql::<Text>(&effective_type_sql("activities")).eq_any(TRADING_ACTIVITY_TYPES))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_income_activities(&self) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(accounts::id.eq(activities::account_id)))
            .filter(accounts::is_archived.eq(false))
            .filter(sql::<Text>(&effective_type_sql("activities")).eq_any(INCOME_ACTIVITY_TYPES))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_activities(&self) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(accounts::id.eq(activities::account_id)))
            .filter(accounts::is_archived.eq(false))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_activities_including_archived_accounts(&self) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;
        let activities_db = activities::table
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn search_activities(
        &self,
        page: i64,                                   // Page number, 0-based
        page_size: i64,                              // Number of items per page
        account_id_filter: Option<Vec<String>>,      // Optional account_id filter
        activity_type_filter: Option<Vec<String>>,   // Optional activity_type filter
        asset_id_keyword: Option<String>,            // Optional asset_id keyword for search
        sort: Option<Sort>,                          // Optional sort
        needs_review_filter: Option<bool>,           // Optional needs_review filter
        date_from: Option<NaiveDate>,                // Optional start date filter (inclusive)
        date_to: Option<NaiveDate>,                  // Optional end date filter (inclusive)
        instrument_type_filter: Option<Vec<String>>, // Optional instrument_type filter
        activity_id_filter: Option<Vec<String>>,     // Optional exact activity-id filter
        asset_id_filter: Option<Vec<String>>,        // Optional exact asset-id filter
    ) -> Result<ActivitySearchResponse> {
        let date_from_utc = date_from.map(Self::naive_date_start_utc);
        let date_to_utc_exclusive = date_to
            .and_then(|date| date.succ_opt())
            .map(Self::naive_date_start_utc);

        self.search_activities_with_utc_bounds(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from_utc,
            date_to_utc_exclusive,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn search_activities_in_utc_range(
        &self,
        page: i64,
        page_size: i64,
        account_id_filter: Option<Vec<String>>,
        activity_type_filter: Option<Vec<String>>,
        asset_id_keyword: Option<String>,
        sort: Option<Sort>,
        needs_review_filter: Option<bool>,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
        instrument_type_filter: Option<Vec<String>>,
        activity_id_filter: Option<Vec<String>>,
        asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        self.search_activities_with_utc_bounds(
            page,
            page_size,
            account_id_filter,
            activity_type_filter,
            asset_id_keyword,
            sort,
            needs_review_filter,
            date_from_utc,
            date_to_utc_exclusive,
            instrument_type_filter,
            activity_id_filter,
            asset_id_filter,
            false,
        )
    }

    fn export_activities(
        &self,
        include_archived: bool,
        date_from_utc: Option<DateTime<Utc>>,
        date_to_utc_exclusive: Option<DateTime<Utc>>,
    ) -> Result<ActivitySearchResponse> {
        self.search_activities_with_utc_bounds(
            0,
            i64::MAX,
            None,
            None,
            None,
            Some(Sort {
                id: "date".to_string(),
                desc: true,
            }),
            None,
            date_from_utc,
            date_to_utc_exclusive,
            None,
            None,
            None,
            include_archived,
        )
    }

    async fn create_activity(&self, mut new_activity: NewActivity) -> Result<Activity> {
        new_activity.validate()?;
        let payee = new_activity.payee.take();
        let activity_db_owned: ActivityDB = new_activity.into();

        self.writer
            .exec_tx(move |tx| -> Result<Activity> {
                let mut activity_to_insert = activity_db_owned;
                activity_to_insert.id = Uuid::new_v4().to_string();
                assert_final_cash_floor(&activity_to_insert)?;
                let inserted_activity = diesel::insert_into(activities::table)
                    .values(&activity_to_insert)
                    .get_result::<ActivityDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let activity = Activity::from(inserted_activity);
                tx.insert(&activity_to_insert)?;
                save_imported_name_tx(tx, &activity_to_insert.id, payee)?;
                Ok(activity)
            })
            .await
    }

    fn has_spending_splits(&self, activity_id: &str) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        diesel::select(diesel::dsl::exists(
            spending_activity_splits::table
                .filter(spending_activity_splits::activity_id.eq(activity_id)),
        ))
        .get_result(&mut conn)
        .map_err(StorageError::from)
        .map_err(Error::from)
    }

    fn preview_split_effect(&self, update: &ActivityUpdate) -> Result<ActivitySplitEffect> {
        let mut conn = get_connection(&self.pool)?;
        conn.transaction::<_, StorageError, _>(|conn| {
            let before = activities::table
                .select(ActivityDB::as_select())
                .find(&update.id)
                .first::<ActivityDB>(conn)
                .map_err(StorageError::from)?;
            let after = project_activity_update(conn, &before, update)?;
            split_effect(conn, &before, &after).map_err(StorageError::from)
        })
        .map_err(Error::from)
    }

    fn preview_unchanged_split_effect(&self, activity_id: &str) -> Result<ActivitySplitEffect> {
        let mut conn = get_connection(&self.pool)?;
        conn.transaction::<_, StorageError, _>(|conn| {
            let before = activities::table
                .select(ActivityDB::as_select())
                .find(activity_id)
                .first::<ActivityDB>(conn)
                .map_err(StorageError::from)?;
            split_effect(conn, &before, &before).map_err(StorageError::from)
        })
        .map_err(Error::from)
    }

    async fn update_activity(&self, activity_update: ActivityUpdate) -> Result<Activity> {
        if activity_update.unlink_transfer_pair_id.is_some() {
            return Err(ActivityError::InvalidData(
                "Paired unlink requires an atomic batch".into(),
            )
            .into());
        }
        activity_update.validate()?;
        self.writer
            .exec_tx(move |tx| -> Result<Activity> {
                let existing_before_update = activities::table
                    .select(ActivityDB::as_select())
                    .find(&activity_update.id)
                    .first::<ActivityDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let provider_account_id =
                    provider_account_id_for_broker_activity(tx.conn(), &existing_before_update)?;
                let mut activity_to_update =
                    project_activity_update(tx.conn(), &existing_before_update, &activity_update)?;
                validate_split_review(
                    tx.conn(),
                    &existing_before_update,
                    &activity_to_update,
                    &activity_update,
                )?;
                activity_to_update.updated_at = chrono::Utc::now().to_rfc3339();
                assert_final_cash_floor(&activity_to_update)?;

                let updated_activity =
                    diesel::update(activities::table.find(&activity_to_update.id))
                        .set(&activity_to_update)
                        .get_result::<ActivityDB>(tx.conn())
                        .map_err(StorageError::from)?;
                if activity_update_invalidates_spending_splits(
                    &existing_before_update,
                    &updated_activity,
                ) {
                    clear_spending_splits_for_activity_tx(tx, &updated_activity.id)?;
                }
                queue_activity_update_outbox(
                    tx,
                    &existing_before_update,
                    &updated_activity,
                    provider_account_id.as_deref(),
                )?;
                let activity = Activity::from(updated_activity);
                Ok(activity)
            })
            .await
    }

    async fn delete_activity(&self, activity_id: String) -> Result<Activity> {
        self.writer
            .exec_tx(move |tx| -> Result<Activity> {
                let activity = activities::table
                    .select(ActivityDB::as_select())
                    .find(&activity_id)
                    .first::<ActivityDB>(tx.conn())
                    .map_err(StorageError::from)?;

                // Atomically delete the transfer counterpart if this activity is linked
                if let Some(ref group_id) = activity.source_group_id {
                    let counterparts: Vec<ActivityDB> = activities::table
                        .filter(activities::source_group_id.eq(group_id))
                        .filter(activities::id.ne(&activity_id))
                        .select(ActivityDB::as_select())
                        .load::<ActivityDB>(tx.conn())
                        .map_err(StorageError::from)?;
                    for counterpart in counterparts {
                        record_activity_deletion_tx(tx.conn(), &counterpart)?;
                        diesel::delete(
                            activities::table.filter(activities::id.eq(&counterpart.id)),
                        )
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                        if should_sync_raw_activity_outbox(&counterpart) {
                            tx.delete::<ActivityDB>(counterpart.id);
                        }
                    }
                }

                record_activity_deletion_tx(tx.conn(), &activity)?;
                diesel::delete(activities::table.filter(activities::id.eq(&activity_id)))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                if should_sync_raw_activity_outbox(&activity) {
                    tx.delete::<ActivityDB>(activity_id.clone());
                }
                Ok(activity.into())
            })
            .await
    }

    fn list_suppressed_activities(
        &self,
        account_ids: Option<Vec<String>>,
    ) -> Result<Vec<SuppressedActivity>> {
        let mut conn = get_connection(&self.pool)?;
        let deletions = list_activity_deletions_tx(&mut conn, account_ids.as_deref())?;
        Ok(deletions
            .into_iter()
            .map(|(deletion, snapshot)| SuppressedActivity {
                id: deletion.id,
                deleted_at: deletion.deleted_at,
                activity: Activity::from(snapshot),
            })
            .collect())
    }

    async fn restore_suppressed_activities(
        &self,
        deletion_ids: Vec<String>,
    ) -> Result<Vec<Activity>> {
        if deletion_ids.is_empty() {
            return Ok(Vec::new());
        }

        self.writer
            .exec_tx(move |tx| -> Result<Vec<Activity>> {
                let deletion_ids = expand_to_source_groups_tx(tx.conn(), &deletion_ids)?;
                let mut restored = Vec::new();
                for deletion_id in &deletion_ids {
                    if let Some(row) = restore_activity_deletion_tx(tx.conn(), deletion_id)? {
                        restored.push(row);
                    }
                }
                restored
                    .into_iter()
                    .map(|row| unlink_lone_transfer_leg_tx(tx.conn(), row).map(Activity::from))
                    .collect()
            })
            .await
    }

    async fn delete_activities_checked(&self, activity_ids: Vec<String>) -> Result<Vec<Activity>> {
        self.writer
            .exec_tx(move |tx| delete_activity_rows_tx(tx, &activity_ids, true))
            .await
    }

    async fn link_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        self.writer
            .exec_tx(move |tx| link_transfer_activities_tx(tx, &activity_a_id, &activity_b_id))
            .await
    }

    async fn unlink_transfer_activities(
        &self,
        activity_a_id: String,
        activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        self.writer
            .exec_tx(move |tx| {
                let (transfer_in, transfer_out) =
                    load_transfer_unlink_pair(tx.conn(), &activity_a_id, &activity_b_id)?;
                let (updated_in, updated_out) =
                    unlink_transfer_pair_tx(tx, transfer_in, transfer_out)?;
                if should_sync_transfer_pair_raw_outbox(&updated_in, &updated_out) {
                    tx.update(&updated_in)?;
                    tx.update(&updated_out)?;
                }
                Ok((updated_in.into(), updated_out.into()))
            })
            .await
    }

    async fn bulk_mutate_activities(
        &self,
        creates: Vec<NewActivity>,
        updates: Vec<ActivityUpdate>,
        delete_ids: Vec<String>,
    ) -> Result<ActivityBulkMutationResult> {
        self.writer
            .exec_tx(move |tx| bulk_mutate_activities_tx(tx, creates, updates, delete_ids))
            .await
    }

    async fn mutate_and_link_transfer(
        &self,
        creates: Vec<NewActivity>,
        updates: Vec<ActivityUpdate>,
        activity_id: String,
        counterpart_id: Option<String>,
    ) -> Result<(Activity, Activity)> {
        self.writer
            .exec_tx(move |tx| {
                let persisted = bulk_mutate_activities_tx(tx, creates, updates, Vec::new())?;
                let counterpart_id = match counterpart_id {
                    Some(id) => id,
                    None => persisted
                        .created
                        .first()
                        .map(|activity| activity.id.clone())
                        .ok_or_else(|| {
                            Error::from(ActivityError::InvalidData(
                                "New transfer leg was not returned".to_string(),
                            ))
                        })?,
                };
                clear_cash_flow_categories_tx(tx, &activity_id)?;
                clear_cash_flow_categories_tx(tx, &counterpart_id)?;
                link_transfer_activities_tx(tx, &activity_id, &counterpart_id)
            })
            .await
    }

    /// Retrieves activities by account ID
    fn get_activities_by_account_id(&self, account_id: &str) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(accounts::id.eq(activities::account_id)))
            .filter(accounts::is_archived.eq(false))
            .filter(activities::account_id.eq(account_id))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    /// Retrieves activities by account IDs
    /// Note: Filters by is_archived (not is_active) so hidden accounts still have their
    /// activities included in calculations. Only archived accounts are excluded.
    fn get_activities_by_account_ids(&self, account_ids: &[String]) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(accounts::is_archived.eq(false))
            .filter(activities::account_id.eq_any(account_ids))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_cash_ledger_activities(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<CashLedgerActivity>> {
        let mut conn = get_connection(&self.pool)?;

        let rows = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(accounts::is_archived.eq(false))
            .filter(activities::account_id.eq_any(account_ids))
            .select(CashLedgerActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<CashLedgerActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(rows.into_iter().map(CashLedgerActivity::from).collect())
    }

    fn get_activities_by_ids(&self, activity_ids: &[String]) -> Result<Vec<Activity>> {
        if activity_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let mut results = Vec::new();

        for chunk in chunk_for_sqlite(activity_ids) {
            let activities_db = activities::table
                .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
                .filter(accounts::is_archived.eq(false))
                .filter(activities::id.eq_any(chunk))
                .select(ActivityDB::as_select())
                .order(activities::activity_date.asc())
                .load::<ActivityDB>(&mut conn)
                .map_err(StorageError::from)?;

            results.extend(activities_db.into_iter().map(Activity::from));
        }

        results.sort_by_key(|a| a.activity_date);
        Ok(results)
    }

    fn get_activities_by_source_group_id(&self, source_group_id: &str) -> Result<Vec<Activity>> {
        let group_id = source_group_id;
        if group_id.trim().is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let activities_db = activities::table
            .filter(activities::source_group_id.eq(group_id))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_activities_by_account_ids_including_archived(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(activities::account_id.eq_any(account_ids))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_split_activities_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Activity>> {
        if asset_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = get_connection(&self.pool)?;
        let mut results = Vec::new();
        for chunk in chunk_for_sqlite(asset_ids) {
            let activities_db = activities::table
                .filter(activities::asset_id.eq_any(chunk))
                .filter(diesel::dsl::sql::<Bool>(&format!(
                    "{} = 'SPLIT'",
                    effective_type_sql("activities")
                )))
                .select(ActivityDB::as_select())
                .order(activities::activity_date.asc())
                .load::<ActivityDB>(&mut conn)
                .map_err(StorageError::from)?;
            results.extend(activities_db.into_iter().map(Activity::from));
        }
        results.sort_by_key(|activity| activity.activity_date);
        Ok(results)
    }

    fn get_activities_by_source_group_ids(&self, group_ids: &[String]) -> Result<Vec<Activity>> {
        if group_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let activities_db = activities::table
            .filter(activities::source_group_id.eq_any(group_ids))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_activities_by_account_ids_in_date_range(
        &self,
        account_ids: &[String],
        start_utc: DateTime<Utc>,
        end_utc: DateTime<Utc>,
    ) -> Result<Vec<Activity>> {
        let mut conn = get_connection(&self.pool)?;

        let activities_db = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(accounts::is_archived.eq(false))
            .filter(activities::account_id.eq_any(account_ids))
            .filter(activities::activity_date.ge(start_utc.to_rfc3339()))
            .filter(activities::activity_date.le(end_utc.to_rfc3339()))
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(activities_db.into_iter().map(Activity::from).collect())
    }

    fn get_transfer_activities_touching_account_ids_in_date_range(
        &self,
        account_ids: &[String],
        start_utc: Option<DateTime<Utc>>,
        end_exclusive_utc: Option<DateTime<Utc>>,
    ) -> Result<Vec<Activity>> {
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let mut touching_query = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(accounts::is_archived.eq(false))
            .filter(activities::account_id.eq_any(account_ids))
            .filter(activities::status.eq("POSTED"))
            .filter(diesel::dsl::sql::<Bool>(&format!(
                "{} IN ('TRANSFER_IN', 'TRANSFER_OUT')",
                effective_type_sql("activities")
            )))
            .into_boxed();

        if let Some(start_utc) = start_utc {
            touching_query =
                touching_query.filter(activities::activity_date.ge(start_utc.to_rfc3339()));
        }
        if let Some(end_exclusive_utc) = end_exclusive_utc {
            touching_query =
                touching_query.filter(activities::activity_date.lt(end_exclusive_utc.to_rfc3339()));
        }

        let touching = touching_query
            .select(ActivityDB::as_select())
            .order(activities::activity_date.asc())
            .load::<ActivityDB>(&mut conn)
            .map_err(StorageError::from)?;

        let group_ids: Vec<String> = touching
            .iter()
            .filter_map(|activity| activity.source_group_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut by_id: HashMap<String, ActivityDB> = touching
            .into_iter()
            .map(|activity| (activity.id.clone(), activity))
            .collect();

        for chunk in chunk_for_sqlite(&group_ids) {
            if chunk.is_empty() {
                continue;
            }

            let grouped = activities::table
                .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
                .filter(accounts::is_archived.eq(false))
                .filter(activities::status.eq("POSTED"))
                .filter(diesel::dsl::sql::<Bool>(&format!(
                    "{} IN ('TRANSFER_IN', 'TRANSFER_OUT')",
                    effective_type_sql("activities")
                )))
                .filter(activities::source_group_id.eq_any(chunk))
                .select(ActivityDB::as_select())
                .order(activities::activity_date.asc())
                .load::<ActivityDB>(&mut conn)
                .map_err(StorageError::from)?;

            for activity in grouped {
                by_id.entry(activity.id.clone()).or_insert(activity);
            }
        }

        let mut activities: Vec<Activity> = by_id.into_values().map(Activity::from).collect();
        activities.sort_by_key(|activity| activity.activity_date);
        Ok(activities)
    }

    /// Gets the import mapping for a given account ID and context kind by joining import_account_templates + import_templates
    fn get_import_mapping(
        &self,
        some_account_id: &str,
        some_context_kind: &str,
    ) -> Result<Option<ImportMapping>> {
        let mut conn = get_connection(&self.pool)?;

        let result = import_account_templates::table
            .inner_join(
                import_templates::table
                    .on(import_templates::id.eq(import_account_templates::template_id)),
            )
            .filter(import_account_templates::account_id.eq(some_account_id))
            .filter(import_account_templates::context_kind.eq(some_context_kind))
            .select((
                import_account_templates::account_id,
                import_account_templates::context_kind,
                import_account_templates::source_system,
                import_templates::id,
                import_templates::name,
                import_templates::config,
                import_account_templates::created_at,
                import_account_templates::updated_at,
            ))
            .first::<(
                String,
                String,
                String,
                String,
                String,
                String,
                chrono::NaiveDateTime,
                chrono::NaiveDateTime,
            )>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(result.map(
            |(
                account_id,
                context_kind,
                source_system,
                template_id,
                name,
                config,
                created_at,
                updated_at,
            )| {
                ImportMapping {
                    account_id,
                    context_kind,
                    source_system,
                    template_id: Some(template_id),
                    name,
                    config,
                    created_at,
                    updated_at,
                }
            },
        ))
    }

    async fn save_import_mapping(&self, mapping: &ImportMapping) -> Result<()> {
        let mapping = mapping.clone();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                use chrono::Utc;

                // Check if account already has a linked template for this context kind
                let existing_link = import_account_templates::table
                    .filter(import_account_templates::account_id.eq(&mapping.account_id))
                    .filter(import_account_templates::context_kind.eq(&mapping.context_kind))
                    .first::<ImportAccountTemplateDB>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;

                let now = Utc::now().naive_utc();
                // Preserve the existing row id so the sync subject_id stays stable across
                // updates. Generating a new UUID on every upsert would cause the outbox to
                // emit a different subject_id than the row that already lives on remote devices,
                // making their replay INSERT collide on UNIQUE(account_id, context_kind, source_system).
                let existing_link_id = existing_link.as_ref().map(|l| l.id.clone());
                let account_local_id = if mapping.context_kind == import_type::HOLDINGS {
                    format!("acct_{}_holdings", mapping.account_id)
                } else {
                    format!("acct_{}", mapping.account_id)
                };
                let (template_id, template_existed) = if let Some(link) =
                    existing_link.filter(|l| l.template_id == account_local_id)
                {
                    // Update the existing account-local template in place
                    diesel::update(
                        import_templates::table.filter(import_templates::id.eq(&link.template_id)),
                    )
                    .set((
                        import_templates::name.eq(&mapping.name),
                        import_templates::config.eq(&mapping.config),
                        import_templates::updated_at.eq(now),
                    ))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                    (link.template_id, true)
                } else {
                    // Linked template is shared/system or no link — create a new account-local one
                    let new_id = account_local_id;
                    // The account may have been linked elsewhere after its template was created.
                    let template_existed = import_templates::table
                        .find(&new_id)
                        .select(import_templates::id)
                        .first::<String>(tx.conn())
                        .optional()
                        .map_err(StorageError::from)?
                        .is_some();
                    let template_db = ImportTemplateDB {
                        id: new_id.clone(),
                        name: mapping.name.clone(),
                        scope: "user".to_string(),
                        kind: mapping.context_kind.clone(),
                        source_system: String::new(),
                        config_version: 1,
                        config: mapping.config.clone(),
                        created_at: now,
                        updated_at: now,
                    };
                    diesel::insert_into(import_templates::table)
                        .values(&template_db)
                        .on_conflict(import_templates::id)
                        .do_update()
                        .set(&template_db)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    (new_id, template_existed)
                };

                // Sync the stored template ahead of the link: the link's template_id is a
                // foreign key, so the template has to exist on the receiving device first.
                let template_db = import_templates::table
                    .find(&template_id)
                    .first::<ImportTemplateDB>(tx.conn())
                    .map_err(StorageError::from)?;
                if template_existed {
                    tx.update(&template_db)?;
                } else {
                    tx.insert(&template_db)?;
                }

                // Upsert the account → template link
                let link_db = ImportAccountTemplateDB {
                    id: existing_link_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                    account_id: mapping.account_id.clone(),
                    context_kind: mapping.context_kind.clone(),
                    source_system: String::new(),
                    template_id,
                    created_at: now,
                    updated_at: now,
                };
                diesel::insert_into(import_account_templates::table)
                    .values(&link_db)
                    .on_conflict((
                        import_account_templates::account_id,
                        import_account_templates::context_kind,
                        import_account_templates::source_system,
                    ))
                    .do_update()
                    .set(&link_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&link_db)?;
                Ok(())
            })
            .await
    }

    async fn link_account_template(
        &self,
        account_id: &str,
        template_id: &str,
        context_kind: &str,
    ) -> Result<()> {
        let account_id = account_id.to_string();
        let template_id = template_id.to_string();
        let context_kind = context_kind.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                use chrono::Utc;
                let now = Utc::now().naive_utc();
                // Reuse the existing row id to keep the sync subject_id stable across updates.
                let existing_id: Option<String> = import_account_templates::table
                    .filter(import_account_templates::account_id.eq(&account_id))
                    .filter(import_account_templates::context_kind.eq(&context_kind))
                    .select(import_account_templates::id)
                    .first::<String>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;
                let link_db = ImportAccountTemplateDB {
                    id: existing_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                    account_id: account_id.clone(),
                    context_kind,
                    source_system: String::new(),
                    template_id,
                    created_at: now,
                    updated_at: now,
                };
                diesel::insert_into(import_account_templates::table)
                    .values(&link_db)
                    .on_conflict((
                        import_account_templates::account_id,
                        import_account_templates::context_kind,
                        import_account_templates::source_system,
                    ))
                    .do_update()
                    .set(&link_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&link_db)?;
                Ok(())
            })
            .await
    }

    fn list_import_templates(&self) -> Result<Vec<ImportTemplate>> {
        let mut conn = get_connection(&self.pool)?;

        let rows = import_templates::table
            .filter(import_templates::kind.eq_any(vec!["CSV_ACTIVITY", "CSV_HOLDINGS"]))
            .order((import_templates::scope.asc(), import_templates::name.asc()))
            .load::<ImportTemplateDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(rows.into_iter().map(ImportTemplate::from).collect())
    }

    fn get_import_template(&self, template_id: &str) -> Result<Option<ImportTemplate>> {
        let mut conn = get_connection(&self.pool)?;

        let result = import_templates::table
            .filter(import_templates::id.eq(template_id))
            .first::<ImportTemplateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(result.map(ImportTemplate::from))
    }

    async fn save_import_template(&self, template: &ImportTemplate) -> Result<()> {
        let template_db: ImportTemplateDB = template.clone().into();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                diesel::insert_into(import_templates::table)
                    .values(&template_db)
                    .on_conflict(import_templates::id)
                    .do_update()
                    .set(&template_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&template_db)?;
                Ok(())
            })
            .await
    }

    async fn delete_import_template(&self, template_id: &str) -> Result<()> {
        let template_id = template_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                diesel::delete(
                    import_templates::table.filter(import_templates::id.eq(&template_id)),
                )
                .execute(tx.conn())
                .map_err(StorageError::from)?;
                tx.delete::<ImportTemplateDB>(&template_id);
                Ok(())
            })
            .await
    }

    fn get_broker_sync_profile(
        &self,
        account_id: &str,
        source_system: &str,
    ) -> Result<Option<ImportTemplate>> {
        let mut conn = get_connection(&self.pool)?;

        // Precedence: account-specific user -> broker-wide user -> system for source_system

        // 1. Account-specific user profile: find template_id from link table
        let account_template_id: Option<String> = import_account_templates::table
            .filter(import_account_templates::account_id.eq(account_id))
            .filter(import_account_templates::context_kind.eq("BROKER_ACTIVITY"))
            .filter(import_account_templates::source_system.eq(source_system))
            .select(import_account_templates::template_id)
            .first::<String>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        if let Some(tid) = account_template_id {
            let template = import_templates::table
                .filter(import_templates::id.eq(&tid))
                .filter(import_templates::scope.eq("USER"))
                .first::<ImportTemplateDB>(&mut conn)
                .optional()
                .map_err(StorageError::from)?;
            if let Some(t) = template {
                return Ok(Some(ImportTemplate::from(t)));
            }
        }

        // 2. Broker-wide user profile (not linked to any account)
        let all_linked_ids: Vec<String> = import_account_templates::table
            .filter(import_account_templates::context_kind.eq("BROKER_ACTIVITY"))
            .filter(import_account_templates::source_system.eq(source_system))
            .select(import_account_templates::template_id)
            .load::<String>(&mut conn)
            .map_err(StorageError::from)?;

        let broker_wide = import_templates::table
            .filter(import_templates::kind.eq("BROKER_ACTIVITY"))
            .filter(import_templates::source_system.eq(source_system))
            .filter(import_templates::scope.eq("USER"))
            .filter(import_templates::id.ne_all(&all_linked_ids))
            .first::<ImportTemplateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        if let Some(t) = broker_wide {
            return Ok(Some(ImportTemplate::from(t)));
        }

        // 3. System profile for this source_system
        let system_profile = import_templates::table
            .filter(import_templates::kind.eq("BROKER_ACTIVITY"))
            .filter(import_templates::source_system.eq(source_system))
            .filter(import_templates::scope.eq("SYSTEM"))
            .first::<ImportTemplateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(system_profile.map(ImportTemplate::from))
    }

    async fn save_broker_sync_profile(&self, template: &ImportTemplate) -> Result<()> {
        let template_db: ImportTemplateDB = template.clone().into();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                diesel::insert_into(import_templates::table)
                    .values(&template_db)
                    .on_conflict(import_templates::id)
                    .do_update()
                    .set(&template_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&template_db)?;
                Ok(())
            })
            .await
    }

    async fn link_broker_sync_profile(
        &self,
        account_id: &str,
        template_id: &str,
        source_system: &str,
    ) -> Result<()> {
        let account_id = account_id.to_string();
        let template_id = template_id.to_string();
        let source_system = source_system.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                use chrono::Utc;
                let now = Utc::now().naive_utc();
                let existing_id: Option<String> = import_account_templates::table
                    .filter(import_account_templates::account_id.eq(&account_id))
                    .filter(import_account_templates::context_kind.eq("BROKER_ACTIVITY"))
                    .filter(import_account_templates::source_system.eq(&source_system))
                    .select(import_account_templates::id)
                    .first::<String>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?;
                let link_db = ImportAccountTemplateDB {
                    id: existing_id.unwrap_or_else(|| Uuid::new_v4().to_string()),
                    account_id,
                    context_kind: "BROKER_ACTIVITY".to_string(),
                    source_system,
                    template_id,
                    created_at: now,
                    updated_at: now,
                };
                diesel::insert_into(import_account_templates::table)
                    .values(&link_db)
                    .on_conflict((
                        import_account_templates::account_id,
                        import_account_templates::context_kind,
                        import_account_templates::source_system,
                    ))
                    .do_update()
                    .set(&link_db)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&link_db)?;
                Ok(())
            })
            .await
    }

    async fn create_activities(&self, activities: Vec<NewActivity>) -> Result<usize> {
        self.create_activities_returning(activities)
            .await
            .map(|rows| rows.len())
    }

    async fn create_activities_returning(
        &self,
        activities_vec: Vec<NewActivity>,
    ) -> Result<Vec<Activity>> {
        if activities_vec.is_empty() {
            return Ok(Vec::new());
        }
        // Validate all activities first
        for new_act in &activities_vec {
            new_act.validate()?;
        }
        // Convert to ActivityDB and assign IDs
        let (activities_db_owned, payees): (Vec<ActivityDB>, Vec<Option<String>>) = activities_vec
            .into_iter() // Consumes activities_vec
            .map(|mut new_act| {
                let payee = new_act.payee.take();
                let mut db: ActivityDB = new_act.into();
                db.id = Uuid::new_v4().to_string();
                (db, payee)
            })
            .unzip();
        for activity_db in &activities_db_owned {
            assert_final_cash_floor(activity_db)?;
        }

        self.writer
            .exec_tx(move |tx| -> Result<Vec<Activity>> {
                // One insert per row, as Diesel would run `.values(&vec)` on
                // SQLite, but without the savepoint it wraps them in: under
                // it each insert's statement journal is truncated by walking
                // everything journaled so far, so large imports went
                // quadratic. The writer's transaction already makes the batch
                // all or nothing.
                for (activity_db, payee) in activities_db_owned.iter().zip(payees) {
                    diesel::insert_into(activities::table)
                        .values(activity_db)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.insert(activity_db)?;
                    save_imported_name_tx(tx, &activity_db.id, payee)?;
                }

                Ok(activities_db_owned
                    .into_iter()
                    .map(Activity::from)
                    .collect())
            })
            .await
    }

    async fn update_activities_for_final_cash_migration(
        &self,
        updates: Vec<ActivityFinalCashMigrationUpdate>,
    ) -> Result<ActivityFinalCashMigrationWriteResult> {
        if updates.is_empty() {
            return Ok(ActivityFinalCashMigrationWriteResult::default());
        }

        self.writer
            .exec_tx(move |tx| -> Result<ActivityFinalCashMigrationWriteResult> {
                let update_ids: Vec<String> =
                    updates.iter().map(|update| update.id.clone()).collect();
                let mut current_by_id: HashMap<String, (Option<String>, i32, Option<String>)> =
                    HashMap::new();
                for chunk in chunk_for_sqlite(&update_ids) {
                    let current_rows = activities::table
                        .filter(activities::id.eq_any(chunk))
                        .select((
                            activities::id,
                            activities::amount,
                            activities::needs_review,
                            activities::metadata,
                        ))
                        .load::<(String, Option<String>, i32, Option<String>)>(tx.conn())
                        .map_err(StorageError::from)?;
                    current_by_id.extend(current_rows.into_iter().map(
                        |(id, amount, needs_review, metadata)| {
                            (id, (amount, needs_review, metadata))
                        },
                    ));
                }
                let mut changed = 0;
                let mut unapplied_amount_update_ids = Vec::new();
                let updated_at = Utc::now().to_rfc3339();
                for update in updates {
                    // Classified amounts are already absolute; backfilled
                    // out-of-scope rows must pass through byte-identical.
                    let amount = update.amount.map(|amount| amount.to_string());
                    let needs_review = i32::from(update.needs_review);
                    let current = current_by_id.get(&update.id);
                    if current.is_some_and(|(current_amount, current_review, _)| {
                        (current_amount, *current_review) == (&amount, needs_review)
                    }) {
                        continue;
                    }
                    // A replaced amount is preserved on the row itself; this
                    // breadcrumb is the migration's undo log and the reason no
                    // database backup is required.
                    let breadcrumb = current
                        .and_then(|(current_amount, _, metadata)| {
                            let replaced = current_amount.as_deref().filter(|current| {
                                amount.as_deref().is_none_or(|new| new != *current)
                            })?;
                            Some(final_cash_legacy_metadata(metadata.as_deref(), replaced))
                        })
                        .unwrap_or(LegacyBreadcrumb::NotNeeded);
                    changed += match breadcrumb {
                        LegacyBreadcrumb::Write(metadata) => {
                            diesel::update(activities::table.find(&update.id))
                                .set((
                                    activities::amount.eq(amount),
                                    activities::needs_review.eq(needs_review),
                                    activities::metadata.eq(metadata),
                                    activities::updated_at.eq(&updated_at),
                                ))
                                .execute(tx.conn())
                                .map_err(StorageError::from)?
                        }
                        LegacyBreadcrumb::NotNeeded => {
                            diesel::update(activities::table.find(&update.id))
                                .set((
                                    activities::amount.eq(amount),
                                    activities::needs_review.eq(needs_review),
                                    activities::updated_at.eq(&updated_at),
                                ))
                                .execute(tx.conn())
                                .map_err(StorageError::from)?
                        }
                        LegacyBreadcrumb::Unrecordable => {
                            // Without the undo breadcrumb the replaced value
                            // would be unrecoverable; keep the row's amount
                            // and route it to the review queue instead.
                            log::warn!(
                                "Final-cash migration cannot record the legacy amount of activity {}; keeping it for review",
                                update.id
                            );
                            unapplied_amount_update_ids.push(update.id.clone());
                            diesel::update(activities::table.find(&update.id))
                                .set((
                                    activities::needs_review.eq(1),
                                    activities::updated_at.eq(&updated_at),
                                ))
                                .execute(tx.conn())
                                .map_err(StorageError::from)?
                        }
                    };
                }
                Ok(ActivityFinalCashMigrationWriteResult {
                    changed,
                    unapplied_amount_update_ids,
                })
            })
            .await
    }

    /// Fetches contribution-eligible activities (DEPOSIT, TRANSFER_IN, TRANSFER_OUT, CREDIT)
    /// for the given accounts within the date range.
    fn get_contribution_activities(
        &self,
        account_ids: &[String],
        start_utc: chrono::DateTime<Utc>,
        end_exclusive_utc: chrono::DateTime<Utc>,
    ) -> Result<Vec<ContributionActivity>> {
        let mut conn = get_connection(&self.pool)?;

        const CONTRIBUTION_TYPES: [&str; 4] = ["DEPOSIT", "TRANSFER_IN", "TRANSFER_OUT", "CREDIT"];

        let account_rows = accounts::table
            .filter(accounts::id.eq_any(account_ids))
            .filter(accounts::is_archived.eq(false))
            .select((accounts::id, accounts::account_type))
            .load::<(String, String)>(&mut conn)
            .map_err(StorageError::from)?;
        let eligible_account_ids: Vec<String> = account_rows
            .into_iter()
            .filter(|(_, account_type)| {
                account_supports_purpose(account_type, AccountPurpose::ContributionLimits)
            })
            .map(|(id, _)| id)
            .collect();
        if eligible_account_ids.is_empty() {
            return Ok(Vec::new());
        }

        let results = activities::table
            .filter(activities::account_id.eq_any(eligible_account_ids))
            .filter(activities::status.eq("POSTED"))
            .filter(sql::<Text>(&effective_type_sql("activities")).eq_any(CONTRIBUTION_TYPES))
            .filter(activities::activity_date.ge(start_utc.to_rfc3339()))
            .filter(activities::activity_date.lt(end_exclusive_utc.to_rfc3339()))
            .select((
                activities::id,
                activities::account_id,
                sql::<Text>(&effective_type_sql("activities")),
                activities::activity_date,
                activities::asset_id,
                activities::amount,
                activities::quantity,
                activities::unit_price,
                activities::fee,
                activities::tax,
                activities::currency,
                activities::metadata,
                activities::source_group_id,
            ))
            .load::<(
                String,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
                String,
                Option<String>,
                Option<String>,
            )>(&mut conn)
            .map_err(ActivityError::from)?;

        // Convert to ContributionActivity structs
        let activities = results
            .into_iter()
            .filter_map(
                |(
                    id,
                    account_id,
                    activity_type,
                    activity_date_str,
                    asset_id,
                    amount_str,
                    quantity_str,
                    unit_price_str,
                    fee_str,
                    tax_str,
                    currency,
                    metadata,
                    source_group_id,
                )| {
                    // Parse activity instant as UTC; fallback date-only values to UTC midnight.
                    let activity_instant = chrono::DateTime::parse_from_rfc3339(&activity_date_str)
                        .map(|dt| dt.with_timezone(&Utc))
                        .or_else(|_| {
                            NaiveDate::parse_from_str(&activity_date_str, "%Y-%m-%d").map(|date| {
                                date.and_hms_opt(0, 0, 0)
                                    .expect("midnight is always valid")
                                    .and_utc()
                            })
                        })
                        .ok()?;

                    let final_amount = amount_str
                        .as_deref()
                        .and_then(|amount| Decimal::from_str(amount).ok())
                        .map(|amount| amount.abs());
                    let is_security_transfer = activity_type == ACTIVITY_TYPE_TRANSFER_IN
                        && asset_id
                            .as_deref()
                            .is_some_and(|asset_id| !is_cash_symbol(asset_id));
                    let amount = if is_security_transfer {
                        final_amount.or_else(|| {
                            let quantity =
                                quantity_str.and_then(|value| Decimal::from_str(&value).ok());
                            let unit_price =
                                unit_price_str.and_then(|value| Decimal::from_str(&value).ok());
                            quantity
                                .zip(unit_price)
                                .map(|(quantity, price)| quantity * price)
                        })
                    } else {
                        let fee = fee_str
                            .as_deref()
                            .and_then(|value| Decimal::from_str(value).ok())
                            .unwrap_or(Decimal::ZERO)
                            .abs();
                        let tax = tax_str
                            .as_deref()
                            .and_then(|value| Decimal::from_str(value).ok())
                            .unwrap_or(Decimal::ZERO)
                            .abs();
                        final_amount.map(|amount| amount + fee + tax)
                    };

                    Some(ContributionActivity {
                        id,
                        account_id,
                        activity_type,
                        activity_instant,
                        amount,
                        currency,
                        metadata,
                        source_group_id,
                    })
                },
            )
            .collect();

        Ok(activities)
    }

    fn get_income_activities_data(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Vec<IncomeData>> {
        let mut conn = get_connection(&self.pool)?;

        // Stored amount is final cash. Income reporting reverses charges to
        // gross income and never reconstructs a missing amount from quotes.
        // A dividend of capital (RETURN_OF_CAPITAL) is no income: it reduces
        // the asset's cost basis (engine rules R7.4).
        // IDs are internal UUIDs — safe to interpolate directly; escape single quotes defensively.
        let account_filter = match account_ids {
            Some(ids) if !ids.is_empty() => {
                let escaped = ids
                    .iter()
                    .map(|id| format!("'{}'", id.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("AND a.account_id IN ({escaped})")
            }
            _ => String::new(),
        };

        let effective_type = effective_type_sql("a");
        let query = format!(
            "SELECT a.id as activity_id,
             CAST(strftime('%s', a.activity_date) AS INTEGER) as activity_timestamp,
             {effective_type} as income_type,
             COALESCE(a.asset_id, 'CASH') as asset_id,
             COALESCE(ast.kind, 'CASH') as asset_kind,
             COALESCE(ast.display_code, 'CASH') as symbol,
             COALESCE(ast.name, 'Cash') as symbol_name,
             a.currency,
             a.account_id,
             acc.name as account_name,
             acc.account_type,
             a.amount,
             COALESCE(a.fee, '0') as fee,
             COALESCE(a.tax, '0') as tax
             FROM activities a
             LEFT JOIN assets ast ON a.asset_id = ast.id
             INNER JOIN accounts acc ON a.account_id = acc.id
             WHERE {effective_type}
                   IN ('DIVIDEND', 'INTEREST', 'OTHER_INCOME')
             AND NOT ({effective_type} = 'DIVIDEND'
                      AND UPPER(REPLACE(REPLACE(TRIM(COALESCE(a.subtype, '')), ' ', '_'), '-', '_')) = 'RETURN_OF_CAPITAL')
             AND a.status = 'POSTED'
             AND acc.is_archived = 0
             {account_filter}
             ORDER BY a.activity_date"
        );

        // Define a struct to hold the raw query results
        #[derive(QueryableByName, Debug)]
        struct RawIncomeData {
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub activity_id: String,
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            pub activity_timestamp: i64,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub income_type: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub asset_id: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub asset_kind: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub symbol: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub symbol_name: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub currency: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub account_id: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub account_name: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub account_type: String,
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
            pub amount: Option<String>,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub fee: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            pub tax: String,
        }

        let raw_results = diesel::sql_query(&query)
            .load::<RawIncomeData>(&mut conn)
            .map_err(ActivityError::from)?;

        let mut results = Vec::new();
        for raw in raw_results {
            if !account_supports_purpose(&raw.account_type, AccountPurpose::Income) {
                continue;
            }
            // A legacy row without a usable final amount (migration keeps
            // such rows Posted + flagged) must not take down the whole
            // income report; skip it and leave it to the review queue.
            let Some(amount_value) = raw.amount.as_deref() else {
                log::warn!(
                    "Skipping {} activity {} with missing final amount in income report",
                    raw.income_type,
                    raw.activity_id
                );
                continue;
            };
            let Ok(final_amount) = Decimal::from_str(amount_value) else {
                log::warn!(
                    "Skipping {} activity {} with invalid final amount in income report",
                    raw.income_type,
                    raw.activity_id
                );
                continue;
            };
            let fee = Decimal::from_str(&raw.fee).unwrap_or_else(|_| Decimal::zero());
            let tax = Decimal::from_str(&raw.tax).unwrap_or_else(|_| Decimal::zero());
            let Some(activity_date) = DateTime::from_timestamp(raw.activity_timestamp, 0) else {
                log::warn!(
                    "Skipping {} activity {} with invalid date in income report",
                    raw.income_type,
                    raw.activity_id
                );
                continue;
            };
            results.push(IncomeData {
                activity_date,
                income_type: raw.income_type,
                asset_id: raw.asset_id,
                asset_kind: raw.asset_kind,
                symbol: raw.symbol,
                symbol_name: raw.symbol_name,
                currency: raw.currency,
                amount: final_amount.abs() + fee.abs() + tax.abs(),
                account_id: raw.account_id,
                account_name: raw.account_name,
            });
        }

        Ok(results)
    }

    fn get_first_activity_date_overall(&self) -> Result<DateTime<Utc>> {
        let mut conn = get_connection(&self.pool)?;

        let min_date_str = activities::table
            .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
            .filter(accounts::is_archived.eq(false))
            .select(min(activities::activity_date))
            .first::<Option<String>>(&mut conn)
            .map_err(StorageError::from)?
            .ok_or(ActivityError::NotFound("No activities found.".to_string()))?;

        // Parse the string result
        DateTime::parse_from_rfc3339(&min_date_str)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|e| ActivityError::InvalidData(format!("Failed to parse date: {}", e)).into())
    }

    /// Gets the first activity date for given account IDs
    fn get_first_activity_date(
        &self,
        account_ids: Option<&[String]>,
    ) -> Result<Option<DateTime<Utc>>> {
        let mut conn = get_connection(&self.pool)?;

        let mut query = activities::table
            .inner_join(accounts::table.on(accounts::id.eq(activities::account_id)))
            .filter(accounts::is_archived.eq(false))
            .select(min(activities::activity_date))
            .into_boxed();

        if let Some(ids) = account_ids {
            query = query.filter(activities::account_id.eq_any(ids));
        }

        let min_date_str_opt = query
            .first::<Option<String>>(&mut conn)
            .map_err(StorageError::from)?;

        match min_date_str_opt {
            Some(date_str) => DateTime::parse_from_rfc3339(&date_str)
                .map(|dt| Some(dt.with_timezone(&Utc)))
                .map_err(|e| {
                    ActivityError::InvalidData(format!("Failed to parse date: {}", e)).into()
                }),
            None => Ok(None), // If no activity found, return None
        }
    }

    /// Gets the first and last activity dates for each asset in the provided list.
    ///
    /// Uses chunking to avoid SQLite's parameter limit in IN (...) queries.
    fn get_activity_bounds_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        if asset_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let mut result_map: HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)> =
            HashMap::new();

        // Chunk the asset_ids to avoid SQLite parameter limits
        for chunk in chunk_for_sqlite(asset_ids) {
            // Query to get MIN and MAX activity dates per asset_id
            let results = activities::table
                .inner_join(accounts::table.on(activities::account_id.eq(accounts::id)))
                .filter(accounts::is_archived.eq(false))
                .filter(activities::asset_id.eq_any(chunk))
                .group_by(activities::asset_id)
                .select((
                    activities::asset_id.assume_not_null(),
                    min(activities::activity_date),
                    max(activities::activity_date),
                ))
                .load::<(String, Option<String>, Option<String>)>(&mut conn)
                .map_err(StorageError::from)?;

            for (asset_id, min_date_str, max_date_str) in results {
                // Parse the date strings (they are stored as RFC3339, extract the date portion)
                let first_date = min_date_str.and_then(|s| {
                    // Activity dates are stored as RFC3339, parse to get the date
                    DateTime::parse_from_rfc3339(&s)
                        .ok()
                        .map(|dt| dt.date_naive())
                });

                let last_date = max_date_str.and_then(|s| {
                    DateTime::parse_from_rfc3339(&s)
                        .ok()
                        .map(|dt| dt.date_naive())
                });

                result_map.insert(asset_id, (first_date, last_date));
            }
        }

        Ok(result_map)
    }

    fn get_holdings_snapshot_bounds_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        if asset_ids.is_empty() {
            return Ok(HashMap::new());
        }

        #[derive(QueryableByName)]
        struct HoldingsBoundsRow {
            #[diesel(sql_type = Text)]
            asset_id: String,
            #[diesel(sql_type = Nullable<Text>)]
            min_date: Option<String>,
            #[diesel(sql_type = Nullable<Text>)]
            max_date: Option<String>,
        }

        let mut conn = get_connection(&self.pool)?;
        let mut result_map: HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)> =
            HashMap::new();

        for chunk in chunk_for_sqlite(asset_ids) {
            let placeholders = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let sql = format!(
                "SELECT position.key AS asset_id, \
                        MIN(snapshot.snapshot_date) AS min_date, \
                        MAX(snapshot.snapshot_date) AS max_date \
                 FROM holdings_snapshots snapshot \
                 JOIN accounts account ON account.id = snapshot.account_id \
                 JOIN json_each(snapshot.positions) position \
                 WHERE account.is_archived = 0 \
                   AND position.key IN ({}) \
                   AND CAST(COALESCE(json_extract(position.value, '$.quantity'), '0') AS REAL) <> 0 \
                 GROUP BY position.key",
                placeholders
            );

            let mut query_builder = Box::new(sql_query(sql)).into_boxed::<Sqlite>();
            for asset_id in chunk {
                query_builder = query_builder.bind::<Text, _>(asset_id);
            }

            let rows: Vec<HoldingsBoundsRow> = query_builder
                .load::<HoldingsBoundsRow>(&mut conn)
                .map_err(StorageError::from)?;

            for row in rows {
                let first_date = row
                    .min_date
                    .and_then(|date| NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok());
                let last_date = row
                    .max_date
                    .and_then(|date| NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok());

                result_map.insert(row.asset_id, (first_date, last_date));
            }
        }

        Ok(result_map)
    }

    /// Checks for existing activities with the given idempotency keys.
    ///
    /// Returns a map of {idempotency_key: existing_activity_id} for keys that already exist.
    fn check_existing_duplicates(
        &self,
        idempotency_keys: &[String],
    ) -> Result<HashMap<String, String>> {
        if idempotency_keys.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let mut result_map: HashMap<String, String> = HashMap::new();

        // Chunk the keys to avoid SQLite parameter limits
        for chunk in chunk_for_sqlite(idempotency_keys) {
            let results = activities::table
                .filter(activities::idempotency_key.eq_any(chunk))
                .select((activities::id, activities::idempotency_key))
                .load::<(String, Option<String>)>(&mut conn)
                .map_err(StorageError::from)?;

            for (activity_id, key_opt) in results {
                if let Some(key) = key_opt {
                    result_map.insert(key, activity_id);
                }
            }
        }

        Ok(result_map)
    }

    fn imported_before_description(&self, activity_ids: &[String]) -> Result<HashSet<String>> {
        if activity_ids.is_empty() {
            return Ok(HashSet::new());
        }
        // A CSV row whose import run was written before runs recorded
        // `descriptionKeys`. The run travels with the row through sync and
        // snapshots, so every device answers alike, and no edit changes it.
        // Imports linked no run before 3.5.3, so a row without one counts too,
        // even a newer one whose run was deleted with another account.
        let run_predates_description = diesel::dsl::sql::<diesel::sql_types::Bool>(
            "(activities.import_run_id IS NULL OR \
             EXISTS (SELECT 1 FROM import_runs r WHERE r.id = activities.import_run_id \
             AND COALESCE(json_extract(r.summary, '$.descriptionKeys'), 0) = 0))",
        );
        let mut conn = get_connection(&self.pool)?;
        let mut legacy = HashSet::new();
        for chunk in chunk_for_sqlite(activity_ids) {
            let ids = activities::table
                .filter(activities::id.eq_any(chunk))
                .filter(activities::source_system.eq("CSV"))
                .filter(run_predates_description.clone())
                .select(activities::id)
                .load::<String>(&mut conn)
                .map_err(StorageError::from)?;
            legacy.extend(ids);
        }
        Ok(legacy)
    }

    fn imported_payee_names(&self, activity_ids: &[String]) -> Result<HashMap<String, String>> {
        let mut conn = get_connection(&self.pool)?;
        imported_names(&mut conn, activity_ids)
    }

    /// Upserts multiple activities (insert or update on conflict by ID or idempotency_key).
    /// Respects is_user_modified flag - skips updates to user-modified activities.
    ///
    /// Returns statistics about the operation.
    async fn bulk_upsert(&self, activities_vec: Vec<ActivityUpsert>) -> Result<BulkUpsertResult> {
        use diesel::upsert::excluded;

        if activities_vec.is_empty() {
            return Ok(BulkUpsertResult::default());
        }

        // Convert to ActivityDB
        let activity_rows: Vec<ActivityDB> =
            activities_vec.into_iter().map(ActivityDB::from).collect();

        let sync_state = self.writer.sync_state();
        self.writer
            .exec_tx(move |tx| -> Result<BulkUpsertResult> {
                // A user-deleted broker record must not come back on the next sync,
                // so the identities they were deleted under are loaded first.
                let batch_account_ids: Vec<String> = activity_rows
                    .iter()
                    .map(|a| a.account_id.clone())
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                let suppressed_keys =
                    load_suppressed_activity_keys_tx(tx.conn(), &batch_account_ids)?;

                // Collect all activity IDs, source identities, and idempotency keys for batch lookup.
                let activity_ids: Vec<String> =
                    activity_rows.iter().map(|a| a.id.clone()).collect();
                let source_identities: Vec<(String, String, String)> = activity_rows
                    .iter()
                    .filter_map(|a| {
                        let source_system = a.source_system.as_deref()?.trim();
                        let source_record_id = a.source_record_id.as_deref()?.trim();
                        if source_system.is_empty() || source_record_id.is_empty() {
                            return None;
                        }
                        Some((
                            source_system.to_string(),
                            a.account_id.clone(),
                            source_record_id.to_string(),
                        ))
                    })
                    .collect();
                let idempotency_keys: Vec<String> = activity_rows
                    .iter()
                    .filter_map(|a| a.idempotency_key.clone())
                    .collect();

                let mut existing_activity_rows: HashMap<String, (Option<String>, i32)> =
                    HashMap::new();
                for chunk in chunk_for_sqlite(&activity_ids) {
                    let rows = activities::table
                        .filter(activities::id.eq_any(chunk))
                        .select((
                            activities::id,
                            activities::idempotency_key,
                            activities::is_user_modified,
                        ))
                        .load::<(String, Option<String>, i32)>(tx.conn())
                        .map_err(StorageError::from)?;
                    existing_activity_rows.extend(
                        rows.into_iter()
                            .map(|(id, key, modified)| (id, (key, modified))),
                    );
                }
                for chunk in chunk_for_sqlite(&idempotency_keys) {
                    let rows = activities::table
                        .filter(activities::idempotency_key.eq_any(chunk))
                        .select((
                            activities::id,
                            activities::idempotency_key,
                            activities::is_user_modified,
                        ))
                        .load::<(String, Option<String>, i32)>(tx.conn())
                        .map_err(StorageError::from)?;
                    existing_activity_rows.extend(
                        rows.into_iter()
                            .map(|(id, key, modified)| (id, (key, modified))),
                    );
                }

                let source_identity_chunk_size = SQLITE_MAX_PARAMS_CHUNK / 3;
                let mut existing_source_rows: HashMap<
                    String,
                    (String, Option<String>, Option<String>, i32),
                > = HashMap::new();
                for chunk in source_identities.chunks(source_identity_chunk_size) {
                    let source_systems: Vec<Option<String>> = chunk
                        .iter()
                        .map(|(source_system, _, _)| Some(source_system.clone()))
                        .collect();
                    let account_ids: Vec<String> = chunk
                        .iter()
                        .map(|(_, account_id, _)| account_id.clone())
                        .collect();
                    let source_record_ids: Vec<Option<String>> = chunk
                        .iter()
                        .map(|(_, _, source_record_id)| Some(source_record_id.clone()))
                        .collect();
                    let rows = activities::table
                        .filter(activities::account_id.eq_any(&account_ids))
                        .filter(activities::source_system.eq_any(&source_systems))
                        .filter(activities::source_record_id.eq_any(&source_record_ids))
                        .select((
                            activities::id,
                            activities::account_id,
                            activities::source_system,
                            activities::source_record_id,
                            activities::is_user_modified,
                        ))
                        .load::<(String, String, Option<String>, Option<String>, i32)>(tx.conn())
                        .map_err(StorageError::from)?;
                    existing_source_rows.extend(rows.into_iter().map(
                        |(id, account_id, source_system, source_record_id, modified)| {
                            (
                                id,
                                (account_id, source_system, source_record_id, modified),
                            )
                        },
                    ));
                }

                // Build lookup maps for quick access.
                let mut existing_by_id: HashMap<String, i32> = HashMap::new();
                let mut existing_by_idemp: HashMap<String, (String, i32)> = HashMap::new();
                let mut existing_by_source: HashMap<(String, String, String), (String, i32)> =
                    HashMap::new();

                for (id, (idemp_key, is_modified)) in existing_activity_rows {
                    existing_by_id.insert(id.clone(), is_modified);
                    if let Some(key) = idemp_key {
                        existing_by_idemp.insert(key, (id, is_modified));
                    }
                }

                for (id, (account_id, source_system, source_record_id, is_modified)) in
                    existing_source_rows
                {
                    if let (Some(source_system), Some(source_record_id)) =
                        (source_system, source_record_id)
                    {
                        existing_by_source.insert(
                            (source_system, account_id, source_record_id),
                            (id, is_modified),
                        );
                    }
                }

                // Capture pre-images of candidate rows that are effectively SPLIT, so the
                // service can emit asset-level split events even when the incoming row
                // reclassifies the activity or moves it to another asset.
                let candidate_ids: Vec<String> = existing_by_id
                    .keys()
                    .cloned()
                    .chain(existing_by_idemp.values().map(|(id, _)| id.clone()))
                    .chain(existing_by_source.values().map(|(id, _)| id.clone()))
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                let mut existing_candidate_rows = Vec::new();
                for chunk in chunk_for_sqlite(&candidate_ids) {
                    existing_candidate_rows.extend(
                        activities::table
                        .filter(activities::id.eq_any(chunk))
                        .select((
                            activities::id,
                            activities::asset_id,
                            activities::activity_type,
                            activities::activity_type_override,
                            activities::status,
                            activities::needs_review,
                        ))
                        .load::<(
                            String,
                            Option<String>,
                            String,
                            Option<String>,
                            String,
                            i32,
                        )>(tx.conn())
                        .map_err(StorageError::from)?,
                    );
                }
                let mut existing_split_assets = HashMap::new();
                let mut existing_lifecycle = HashMap::new();
                for (id, asset_id, activity_type, type_override, status, needs_review) in
                    existing_candidate_rows
                {
                    if type_override.as_deref().unwrap_or(&activity_type) == "SPLIT" {
                        if let Some(asset_id) = asset_id {
                            existing_split_assets.insert(id.clone(), asset_id);
                        }
                    }
                    existing_lifecycle.insert(id, (status, needs_review));
                }
                let mut updated_split_asset_ids: HashSet<String> = HashSet::new();

                let mut result = BulkUpsertResult::default();

                for mut activity_db in activity_rows {
                    if !suppressed_keys.is_empty() && suppressed_keys.suppresses(&activity_db) {
                        log::debug!(
                            "Suppressing re-import of activity {} (type={}): the user deleted it",
                            activity_db.id,
                            activity_db.activity_type
                        );
                        result.suppressed += 1;
                        continue;
                    }

                    let now_update = chrono::Utc::now().to_rfc3339();
                    let activity_id = activity_db.id.clone();
                    let idempotency_key = activity_db.idempotency_key.clone();

                    let source_identity = activity_db
                        .source_system
                        .as_deref()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .zip(
                            activity_db
                                .source_record_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|value| !value.is_empty()),
                        )
                        .map(|(source_system, source_record_id)| {
                            (
                                source_system.to_string(),
                                activity_db.account_id.clone(),
                                source_record_id.to_string(),
                            )
                        });
                    let mut will_update = false;

                    // Check if this activity exists and is user-modified.
                    // First check by ID.
                    if let Some(&is_modified) = existing_by_id.get(&activity_id) {
                        will_update = true;
                        if is_modified != 0 {
                            log::debug!(
                                "Skipping user-modified activity {} (type={})",
                                activity_id,
                                activity_db.activity_type
                            );
                            result.skipped += 1;
                            continue;
                        }
                    }

                    // Match by provider identity before falling back to semantic idempotency.
                    if !will_update {
                        if let Some(ref source_key) = source_identity {
                            if let Some((existing_id, is_modified)) = existing_by_source.get(source_key)
                            {
                                if *is_modified != 0 {
                                    log::debug!(
                                        "Skipping update for user-modified activity (matched by source identity: {} -> {})",
                                        activity_id,
                                        existing_id
                                    );
                                    result.skipped += 1;
                                    continue;
                                }
                                log::debug!(
                                    "Activity {} matched existing {} by source identity, updating existing",
                                    activity_id,
                                    existing_id
                                );
                                activity_db.id = existing_id.clone();
                                will_update = true;
                            }
                        }
                    }

                    // If still unmatched, fall back to semantic idempotency.
                    if !will_update {
                        if let Some(ref key) = idempotency_key {
                            if let Some((existing_id, is_modified)) = existing_by_idemp.get(key) {
                                if *is_modified != 0 {
                                    log::debug!(
                                        "Skipping update for user-modified activity (matched by idempotency_key: {} -> {})",
                                        activity_id,
                                        existing_id
                                    );
                                    result.skipped += 1;
                                    continue;
                                }
                                // Found by idempotency_key - update the existing record instead
                                log::debug!(
                                    "Activity {} matched existing {} by idempotency_key, updating existing",
                                    activity_id,
                                    existing_id
                                );
                                activity_db.id = existing_id.clone();
                                will_update = true;
                            }
                        }
                    }

                    // Provider refreshes may update economics, but only an explicit
                    // user update may post a Draft or clear a local review flag.
                    if will_update {
                        if let Some((status, needs_review)) =
                            existing_lifecycle.get(&activity_db.id)
                        {
                            if status != "POSTED" {
                                activity_db.status = status.clone();
                            }
                            if *needs_review != 0 {
                                activity_db.needs_review = *needs_review;
                            }
                        }
                    }

                    assert_final_cash_floor(&activity_db)?;
                    match diesel::insert_into(activities::table)
                        .values(&activity_db)
                        .on_conflict(activities::id)
                        .do_update()
                        .set((
                            activities::account_id.eq(excluded(activities::account_id)),
                            activities::asset_id.eq(excluded(activities::asset_id)),
                            activities::activity_type.eq(excluded(activities::activity_type)),
                            activities::subtype.eq(excluded(activities::subtype)),
                            activities::activity_date.eq(excluded(activities::activity_date)),
                            activities::quantity.eq(excluded(activities::quantity)),
                            activities::unit_price.eq(excluded(activities::unit_price)),
                            activities::currency.eq(excluded(activities::currency)),
                            activities::fee.eq(excluded(activities::fee)),
                            activities::tax.eq(excluded(activities::tax)),
                            activities::amount.eq(excluded(activities::amount)),
                            activities::status.eq(excluded(activities::status)),
                            activities::notes.eq(excluded(activities::notes)),
                            activities::fx_rate.eq(excluded(activities::fx_rate)),
                            activities::metadata.eq(excluded(activities::metadata)),
                            activities::source_system.eq(excluded(activities::source_system)),
                            activities::source_record_id.eq(excluded(activities::source_record_id)),
                            activities::source_group_id.eq(excluded(activities::source_group_id)),
                            activities::needs_review.eq(excluded(activities::needs_review)),
                            activities::idempotency_key.eq(excluded(activities::idempotency_key)),
                            activities::import_run_id.eq(excluded(activities::import_run_id)),
                            activities::updated_at.eq(now_update),
                        ))
                        .execute(tx.conn())
                    {
                        Ok(count) => {
                            // Broker rows never sync as raw rows, so skip the read.
                            if count > 0 && should_sync_raw_activity_outbox(&activity_db) {
                                // Sync the row as saved: an update keeps columns the
                                // upsert does not set, such as the description.
                                let stored = activities::table
                                    .find(&activity_db.id)
                                    .select(ActivityDB::as_select())
                                    .first::<ActivityDB>(tx.conn())
                                    .map_err(StorageError::from)?;
                                if will_update {
                                    tx.update(&stored)?;
                                } else {
                                    tx.insert(&stored)?;
                                }
                            }
                            if count > 0 {

                                existing_by_id.insert(activity_db.id.clone(), 0);
                                if let Some(key) = activity_db.idempotency_key.clone() {
                                    existing_by_idemp.insert(key, (activity_db.id.clone(), 0));
                                }
                                if let Some(source_key) = source_identity.clone() {
                                    existing_by_source.insert(source_key, (activity_db.id.clone(), 0));
                                }

                                result.upserted += count;
                                if will_update {
                                    result.updated += count;
                                    if let Some(asset_id) =
                                        existing_split_assets.get(&activity_db.id)
                                    {
                                        updated_split_asset_ids.insert(asset_id.clone());
                                    }
                                } else {
                                    result.created += count;
                                }
                            }
                        }
                        Err(e) => {
                            log::error!(
                                "Failed to upsert activity {} (type={}): {:?}",
                                activity_db.id,
                                activity_db.activity_type,
                                e
                            );
                            return Err(StorageError::from(e).into());
                        }
                    }
                }

                let pending_patch_count =
                    apply_pending_broker_activity_user_patches_tx(tx.conn(), &sync_state.broker_activity_patches)?;
                if pending_patch_count > 0 {
                    log::debug!(
                        "Applied {} pending broker activity user patches after bulk upsert",
                        pending_patch_count
                    );
                }

                if result.skipped > 0 {
                    log::info!(
                        "Skipped {} user-modified activities during bulk upsert",
                        result.skipped
                    );
                }

                log::debug!(
                    "Bulk upsert complete: {} upserted ({} created, {} updated), {} skipped",
                    result.upserted,
                    result.created,
                    result.updated,
                    result.skipped
                );

                result.updated_split_asset_ids = updated_split_asset_ids.into_iter().collect();
                Ok(result)
            })
            .await
    }

    async fn reassign_asset(&self, old_asset_id: &str, new_asset_id: &str) -> Result<u32> {
        let old_id = old_asset_id.to_string();
        let new_id = new_asset_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<u32> {
                let affected_ids = activities::table
                    .filter(activities::asset_id.eq(&old_id))
                    .select(activities::id)
                    .load::<String>(tx.conn())
                    .map_err(StorageError::from)?;
                if affected_ids.is_empty() {
                    return Ok(0);
                }

                let now = chrono::Utc::now().to_rfc3339();
                let count =
                    diesel::update(activities::table.filter(activities::asset_id.eq(&old_id)))
                        .set((
                            activities::asset_id.eq(&new_id),
                            activities::updated_at.eq(&now),
                        ))
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;

                for chunk in chunk_for_sqlite(&affected_ids) {
                    let updated_rows = activities::table
                        .filter(activities::id.eq_any(chunk))
                        .select(ActivityDB::as_select())
                        .load::<ActivityDB>(tx.conn())
                        .map_err(StorageError::from)?;
                    for updated_row in updated_rows {
                        tx.update(&updated_row)?;
                    }
                }
                Ok(count as u32)
            })
            .await
    }

    async fn get_activity_accounts_and_currencies_by_asset_id(
        &self,
        asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let asset_id_owned = asset_id.to_string();
        self.writer
            .exec(
                move |conn: &mut SqliteConnection| -> Result<(Vec<String>, Vec<String>)> {
                    let rows: Vec<(String, String)> = activities::table
                        .filter(activities::asset_id.eq(&asset_id_owned))
                        .select((activities::account_id, activities::currency))
                        .distinct()
                        .load(conn)
                        .map_err(StorageError::from)?;

                    let mut account_ids: HashSet<String> = HashSet::new();
                    let mut currencies: HashSet<String> = HashSet::new();

                    for (account_id, currency) in rows {
                        if !account_id.is_empty() {
                            account_ids.insert(account_id);
                        }
                        if !currency.is_empty() {
                            currencies.insert(currency);
                        }
                    }

                    Ok((
                        account_ids.into_iter().collect(),
                        currencies.into_iter().collect(),
                    ))
                },
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        create_pool, get_connection, init, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::fx::FxRepository;
    use crate::limits::ContributionLimitRepository;
    use crate::schema::{spending_activity_payees, spending_activity_splits, sync_outbox};
    use crate::sync::app_sync::AppSyncRepository;
    use rust_decimal::Decimal;
    use wealthfolio_core::activities::{import_type, ActivityStatus, ActivityUpsert};
    use wealthfolio_core::fx::FxService;
    use wealthfolio_core::limits::{ContributionLimitService, ContributionLimitServiceTrait};
    use wealthfolio_core::sync::{SyncEntity, SyncOperation};

    fn setup_db() -> (
        Arc<Pool<ConnectionManager<SqliteConnection>>>,
        WriteHandle,
        TestDir,
    ) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let writer = spawn_writer(pool.as_ref().clone()).expect("spawn writer");
        (pool, writer, dir)
    }

    fn insert_account(conn: &mut SqliteConnection, account_id: &str) {
        insert_account_with_archived(conn, account_id, false);
    }

    /// Callers tell a missing activity from a failed read by the error kind, so
    /// only a missing row may be `NotFound`.
    #[tokio::test]
    async fn get_activity_reports_a_missing_row_as_not_found_and_other_errors_as_database() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        let error = repo.get_activity("missing").unwrap_err();
        assert!(
            matches!(&error, Error::Activity(ActivityError::NotFound(_))),
            "expected NotFound, got {error:?}"
        );

        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query("ALTER TABLE activities RENAME TO activities_unreadable")
            .execute(&mut conn)
            .expect("break the table");
        let error = repo.get_activity("missing").unwrap_err();
        assert!(
            matches!(&error, Error::Activity(ActivityError::DatabaseError(_))),
            "expected DatabaseError, got {error:?}"
        );
    }

    fn insert_account_with_archived(conn: &mut SqliteConnection, account_id: &str, archived: bool) {
        diesel::sql_query(format!(
            "INSERT INTO accounts (id, name, account_type, `group`, currency, is_default, is_active, \
             created_at, updated_at, platform_id, account_number, meta, provider, provider_account_id, \
             is_archived, tracking_mode) VALUES ('{}', 'Test', 'CASH', NULL, 'USD', 1, 1, \
             CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, NULL, NULL, {}, 'portfolio')",
            account_id,
            if archived { 1 } else { 0 }
        ))
        .execute(conn)
        .expect("insert account");
    }

    fn sql_value(value: Option<&str>) -> String {
        value
            .map(|value| format!("'{}'", value.replace('\'', "''")))
            .unwrap_or_else(|| "NULL".to_string())
    }

    fn insert_broker_account_and_import_run(conn: &mut SqliteConnection) {
        diesel::sql_query(
            "INSERT INTO accounts \
             (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
              platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('broker-local-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                     'provider-account-1', 0, 'portfolio')",
        )
        .execute(conn)
        .expect("insert broker account");

        diesel::sql_query(
            "INSERT INTO import_runs \
             (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
              review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, \
              created_at, updated_at) \
             VALUES ('local-import-run', 'broker-local-account', 'SNAPTRADE', 'SYNC', \
                     'INCREMENTAL', 'COMPLETED', '2026-01-01T00:00:00Z', \
                     '2026-01-01T00:00:01Z', 'NEVER', '2026-01-01T00:00:01Z', \
                     NULL, NULL, NULL, NULL, NULL, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
        )
        .execute(conn)
        .expect("insert broker import run");
    }

    struct BrokerActivitySeed<'a> {
        id: &'a str,
        activity_type: &'a str,
        activity_type_override: Option<&'a str>,
        source_system: &'a str,
        source_record_id: &'a str,
        amount: &'a str,
        notes: &'a str,
        subtype: Option<&'a str>,
    }

    fn insert_broker_activity(conn: &mut SqliteConnection, seed: BrokerActivitySeed<'_>) {
        diesel::sql_query(format!(
            "INSERT INTO activities \
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
              status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
              fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
              idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('{}', 'broker-local-account', NULL, '{}', {}, NULL, {}, \
                     'POSTED', '2026-01-01T00:00:00Z', NULL, '10', '5', '{}', '1', 'USD', \
                     NULL, '{}', '{{\"broker\":\"keep\"}}', '{}', '{}', \
                     NULL, 'local-idempotency-key-{}', 'local-import-run', 0, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            seed.id,
            seed.activity_type,
            sql_value(seed.activity_type_override),
            sql_value(seed.subtype),
            seed.amount,
            seed.notes.replace('\'', "''"),
            seed.source_system,
            seed.source_record_id,
            seed.id
        ))
        .execute(conn)
        .expect("insert broker activity");
    }

    fn sync_outbox_count(conn: &mut SqliteConnection) -> i64 {
        sync_outbox::table
            .count()
            .get_result::<i64>(conn)
            .expect("count outbox")
    }

    #[tokio::test]
    async fn contribution_limit_exclusions_are_persisted_scoped_and_do_not_change_activities() {
        use wealthfolio_core::limits::{
            ContributionLimitRepositoryTrait, ContributionTreatment, NewContributionLimit,
        };

        let (pool, writer, _dir) = setup_db();
        let activity_repository = Arc::new(ActivityRepository::new(pool.clone(), writer.clone()));
        let limit_repository = Arc::new(ContributionLimitRepository::new(
            pool.clone(),
            writer.clone(),
        ));
        let fx = Arc::new(FxService::new(Arc::new(FxRepository::new(
            pool.clone(),
            writer.clone(),
        ))));
        {
            let mut conn = get_connection(&pool).expect("conn");
            for id in ["retirement", "source-hidden", "outside"] {
                insert_account(&mut conn, id);
            }
            diesel::update(accounts::table.find("source-hidden"))
                .set(accounts::is_active.eq(false))
                .execute(&mut conn)
                .expect("hide source");
            diesel::sql_query("INSERT INTO assets
                (id, kind, name, display_code, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, created_at, updated_at)
                VALUES ('rollover-fund', 'INVESTMENT', 'Fund', 'FUND', 1, 'MARKET', 'USD', 'EQUITY', 'FUND', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)")
                .execute(&mut conn).expect("insert asset");
            diesel::sql_query("INSERT INTO activities
                (id, account_id, activity_type, status, activity_date, asset_id, quantity, unit_price, amount, currency, metadata, source_group_id, source_system, is_user_modified, needs_review, created_at, updated_at) VALUES
                ('rollover', 'retirement', 'TRANSFER_IN', 'POSTED', '2025-06-15T12:00:00Z', 'rollover-fund', '100', '500', NULL, 'USD', '{\"flow\":{\"is_external\":true}}', NULL, 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('deposit', 'retirement', 'DEPOSIT', 'POSTED', '2025-07-15T12:00:00Z', NULL, NULL, NULL, '5000', 'USD', NULL, NULL, 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('internal-out', 'source-hidden', 'TRANSFER_OUT', 'POSTED', '2025-08-15T12:00:00Z', NULL, NULL, NULL, '2000', 'USD', NULL, 'internal-pair', 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('internal-in', 'retirement', 'TRANSFER_IN', 'POSTED', '2025-08-15T12:00:00Z', NULL, NULL, NULL, '2000', 'USD', NULL, 'internal-pair', 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('draft', 'retirement', 'DEPOSIT', 'DRAFT', '2025-08-15T12:00:00Z', NULL, NULL, NULL, '700', 'USD', NULL, NULL, 'MANUAL', 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('old-year', 'retirement', 'DEPOSIT', 'POSTED', '2024-08-15T12:00:00Z', NULL, NULL, NULL, '900', 'USD', NULL, NULL, 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                ('outside', 'outside', 'DEPOSIT', 'POSTED', '2025-08-15T12:00:00Z', NULL, NULL, NULL, '1000', 'USD', NULL, NULL, 'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)")
                .execute(&mut conn).expect("insert contribution activities");
        }
        let input = NewContributionLimit {
            id: None,
            group_name: "Retirement".into(),
            contribution_year: 2025,
            limit_amount: 24000.0,
            account_ids: Some("retirement,source-hidden".into()),
            is_recurring: false,
            start_date: None,
            end_date: None,
        };
        let first = limit_repository
            .create_contribution_limit(input.clone())
            .await
            .expect("first limit");
        let second = limit_repository
            .create_contribution_limit(input.clone())
            .await
            .expect("second limit");
        let service = ContributionLimitService::new(
            fx.clone(),
            limit_repository.clone(),
            activity_repository.clone(),
        );
        let before = {
            let mut conn = get_connection(&pool).expect("conn");
            serde_json::to_value(
                activities::table
                    .order(activities::id)
                    .select(ActivityDB::as_select())
                    .load::<ActivityDB>(&mut conn)
                    .expect("activities"),
            )
            .expect("activity snapshot")
        };
        let details = service
            .get_contribution_limit_details(&first.id, "USD")
            .expect("details");
        assert_eq!(details.calculation.total, Decimal::from(55000));
        assert_eq!(details.activities.len(), 3);
        assert_eq!(
            details
                .activities
                .iter()
                .find(|a| a.id == "internal-in")
                .expect("internal transfer")
                .treatment,
            ContributionTreatment::InternalTransfer
        );
        assert_eq!(
            details
                .activities
                .iter()
                .find(|a| a.id == "rollover")
                .expect("security transfer")
                .amount,
            Some(Decimal::from(50000))
        );
        assert!(limit_repository
            .get_excluded_activity_ids(&first.id)
            .expect("legacy default")
            .is_empty());

        service
            .set_contribution_activity_excluded(&first.id, "rollover", true)
            .await
            .expect("exclude rollover");
        let details = service
            .get_contribution_limit_details(&first.id, "USD")
            .expect("updated details");
        assert_eq!(details.calculation.total, Decimal::from(5000));
        let excluded = details
            .activities
            .iter()
            .find(|a| a.id == "rollover")
            .expect("excluded row remains visible");
        assert_eq!(excluded.treatment, ContributionTreatment::ExcludedByUser);
        assert_eq!(excluded.counted_amount, Decimal::ZERO);
        assert!(excluded.can_exclude);
        assert_eq!(
            service
                .calculate_deposits_for_contribution_limit(&first.id, "USD")
                .expect("progress")
                .total,
            details.calculation.total
        );
        assert_eq!(
            service
                .calculate_deposits_for_contribution_limit(&second.id, "USD")
                .expect("other limit")
                .total,
            Decimal::from(55000)
        );

        // Ordinary limit edits and recreating the repository preserve the choice.
        limit_repository
            .update_contribution_limit(
                &first.id,
                NewContributionLimit {
                    group_name: "Renamed".into(),
                    ..input
                },
            )
            .await
            .expect("edit limit");
        let reloaded = ContributionLimitService::new(
            fx,
            Arc::new(ContributionLimitRepository::new(pool.clone(), writer)),
            activity_repository,
        );
        assert_eq!(
            reloaded
                .calculate_deposits_for_contribution_limit(&first.id, "USD")
                .expect("persisted progress")
                .total,
            Decimal::from(5000)
        );
        let outbox_before = {
            let mut conn = get_connection(&pool).expect("conn");
            sync_outbox_count(&mut conn)
        };
        for id in [
            "internal-in",
            "internal-out",
            "draft",
            "old-year",
            "outside",
            "missing",
        ] {
            assert!(
                reloaded
                    .set_contribution_activity_excluded(&first.id, id, true)
                    .await
                    .is_err(),
                "must reject {id}"
            );
        }
        {
            let mut conn = get_connection(&pool).expect("conn");
            assert_eq!(sync_outbox_count(&mut conn), outbox_before);
        }

        reloaded
            .set_contribution_activity_excluded(&first.id, "deposit", true)
            .await
            .expect("exclude cash deposit");
        assert_eq!(
            reloaded
                .calculate_deposits_for_contribution_limit(&first.id, "USD")
                .expect("both excluded")
                .total,
            Decimal::ZERO
        );
        reloaded
            .set_contribution_activity_excluded(&first.id, "rollover", false)
            .await
            .expect("restore rollover");
        reloaded
            .set_contribution_activity_excluded(&first.id, "deposit", false)
            .await
            .expect("restore deposit");
        assert_eq!(
            reloaded
                .calculate_deposits_for_contribution_limit(&first.id, "USD")
                .expect("restored progress")
                .total,
            Decimal::from(55000)
        );
        let mut conn = get_connection(&pool).expect("conn");
        let after = serde_json::to_value(
            activities::table
                .order(activities::id)
                .select(ActivityDB::as_select())
                .load::<ActivityDB>(&mut conn)
                .expect("activities unchanged"),
        )
        .expect("activity snapshot");
        assert_eq!(
            before, after,
            "exclusions must not rewrite cash, securities, basis, metadata, or broker/user flags"
        );
        let payloads = sync_outbox::table
            .filter(sync_outbox::entity_id.eq(&first.id))
            .select(sync_outbox::payload)
            .load::<String>(&mut conn)
            .expect("limit outbox");
        assert!(
            payloads.iter().any(|payload| {
                let payload: serde_json::Value =
                    serde_json::from_str(payload).expect("outbox JSON");
                payload
                    .get("excluded_activity_ids")
                    .or_else(|| payload.get("excludedActivityIds"))
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|ids| {
                        serde_json::from_str::<Vec<String>>(ids)
                            .expect("exclusions JSON")
                            .contains(&"rollover".to_string())
                    })
            }),
            "manual choices must use the existing limit sync outbox"
        );
    }

    #[tokio::test]
    async fn contribution_limit_uses_final_amount_and_preserves_transfer_classification() {
        let (pool, writer, _dir) = setup_db();
        let activity_repository = ActivityRepository::new(pool.clone(), writer.clone());
        let limit_repository = ContributionLimitRepository::new(pool.clone(), writer.clone());
        let fx_service = FxService::new(Arc::new(FxRepository::new(pool.clone(), writer)));

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "registered-account");
            insert_account(&mut conn, "second-registered-account");
            diesel::update(
                accounts::table.filter(
                    accounts::id.eq_any(["registered-account", "second-registered-account"]),
                ),
            )
            .set(accounts::account_type.eq("SECURITIES"))
            .execute(&mut conn)
            .expect("set securities account type");
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, activity_type, status, activity_date, quantity, unit_price,
                  amount, currency, metadata, source_system, is_user_modified, needs_review,
                  created_at, updated_at)
                 VALUES
                 ('external-transfer-in', 'registered-account', 'TRANSFER_IN', 'POSTED',
                  '2025-06-15T12:00:00Z', '10', '25', '250', 'USD',
                  '{\"flow\":{\"is_external\":true}}', 'MANUAL', 0, 0,
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('internal-transfer-out', 'registered-account', 'TRANSFER_OUT', 'POSTED',
                  '2025-07-15T12:00:00Z', '5', '20', NULL, 'USD',
                  '{\"flow\":{\"is_external\":true}}',
                  'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('internal-transfer-in', 'second-registered-account', 'TRANSFER_IN', 'POSTED',
                  '2025-07-15T12:00:00Z', '5', '20', NULL, 'USD',
                  '{\"flow\":{\"is_external\":true}}',
                  'MANUAL', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('unflagged-transfer-in', 'second-registered-account', 'TRANSFER_IN', 'POSTED',
                  '2025-08-15T12:00:00Z', '4', '25', NULL, 'USD', NULL, 'MANUAL', 0, 0,
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('draft-deposit', 'registered-account', 'DEPOSIT', 'DRAFT',
                  '2025-09-15T12:00:00Z', NULL, NULL, '999', 'USD', NULL, 'MANUAL', 0, 1,
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert units-based transfer");
            diesel::update(
                activities::table.filter(
                    activities::id.eq_any(["internal-transfer-out", "internal-transfer-in"]),
                ),
            )
            .set(activities::source_group_id.eq(Some("within-limit".to_string())))
            .execute(&mut conn)
            .expect("link internal transfer pair");
            insert_activity_with_subtype(
                &mut conn,
                "effective-deposit",
                "registered-account",
                "FEE",
                None,
                None,
            );
            insert_activity_with_subtype(
                &mut conn,
                "overridden-deposit",
                "registered-account",
                "DEPOSIT",
                None,
                None,
            );
            diesel::update(activities::table.find("effective-deposit"))
                .set((
                    activities::activity_type_override.eq(Some("DEPOSIT".to_string())),
                    activities::activity_date.eq("2025-10-15T12:00:00Z"),
                ))
                .execute(&mut conn)
                .expect("set effective deposit");
            diesel::update(activities::table.find("overridden-deposit"))
                .set((
                    activities::activity_type_override.eq(Some("FEE".to_string())),
                    activities::activity_date.eq("2025-10-15T12:00:00Z"),
                ))
                .execute(&mut conn)
                .expect("override deposit out of contribution scope");
            diesel::sql_query(
                "INSERT INTO contribution_limits
                 (id, group_name, contribution_year, limit_amount, account_ids,
                  created_at, updated_at, start_date, end_date)
                 VALUES
                 ('registered-limit', 'Registered', 2025, 1000,
                  'registered-account,second-registered-account',
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP,
                  '2025-01-01T00:00:00Z', '2025-12-31T23:59:59Z')",
            )
            .execute(&mut conn)
            .expect("insert contribution limit");
        }

        let service = ContributionLimitService::new(
            Arc::new(fx_service),
            Arc::new(limit_repository),
            Arc::new(activity_repository),
        );
        let deposits = service
            .calculate_deposits_for_contribution_limit("registered-limit", "USD")
            .expect("calculate deposits");

        assert_eq!(deposits.total, Decimal::from(350));
        assert_eq!(
            deposits.by_account["registered-account"].amount,
            Decimal::from(350)
        );
        assert!(!deposits
            .by_account
            .contains_key("second-registered-account"));
    }

    fn insert_holdings_snapshot(
        conn: &mut SqliteConnection,
        account_id: &str,
        snapshot_date: &str,
        positions: &str,
    ) {
        let snapshot_id = format!("{}_{}", account_id, snapshot_date);
        sql_query(
            "INSERT INTO holdings_snapshots (
                id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis,
                net_contribution, calculated_at, net_contribution_base,
                cash_total_account_currency, cash_total_base_currency, source
             ) VALUES (?, ?, ?, 'USD', ?, '{}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'CALCULATED')",
        )
        .bind::<Text, _>(snapshot_id)
        .bind::<Text, _>(account_id)
        .bind::<Text, _>(snapshot_date)
        .bind::<Text, _>(positions)
        .execute(conn)
        .expect("insert holdings snapshot");
    }

    fn insert_template(conn: &mut SqliteConnection, template_id: &str) {
        diesel::sql_query(format!(
            "INSERT INTO import_templates (id, name, scope, config, created_at, updated_at) \
             VALUES ('{}', 'T', 'USER', '{{}}', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            template_id
        ))
        .execute(conn)
        .expect("insert template");
    }

    fn insert_transfer_activity(
        conn: &mut SqliteConnection,
        id: &str,
        account_id: &str,
        activity_type: &str,
        source_group_id: Option<&str>,
        metadata: Option<&str>,
    ) {
        insert_transfer_activity_with_currency(
            conn,
            id,
            account_id,
            activity_type,
            source_group_id,
            metadata,
            "USD",
        );
    }

    fn insert_transfer_activity_with_currency(
        conn: &mut SqliteConnection,
        id: &str,
        account_id: &str,
        activity_type: &str,
        source_group_id: Option<&str>,
        metadata: Option<&str>,
        currency: &str,
    ) {
        let activity = ActivityDB {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: None,
            activity_type: activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: "POSTED".to_string(),
            activity_date: "2024-01-15T00:00:00+00:00".to_string(),
            settlement_date: None,
            quantity: None,
            unit_price: None,
            amount: Some("100".to_string()),
            fee: Some("0".to_string()),
            tax: None,
            currency: currency.to_string(),
            fx_rate: None,
            notes: None,
            metadata: metadata.map(str::to_string),
            source_system: Some("MANUAL".to_string()),
            source_record_id: None,
            source_group_id: source_group_id.map(str::to_string),
            idempotency_key: Some(format!("{id}-idempotency")),
            import_run_id: None,
            is_user_modified: 0,
            needs_review: 0,
            created_at: "2024-01-15T00:00:00+00:00".to_string(),
            updated_at: "2024-01-15T00:00:00+00:00".to_string(),
        };

        diesel::insert_into(activities::table)
            .values(&activity)
            .execute(conn)
            .expect("insert transfer activity");
    }

    #[tokio::test]
    async fn cash_ledger_activities_read_as_whole_activities_do() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "checking");
            insert_account_with_archived(&mut conn, "closed", true);
            // Every column the ledger reads, in each stored shape it parses:
            // RFC 3339 and SQLite timestamps, a bare date, an override, a
            // subtype, a draft, charges and a quantity.
            diesel::sql_query(
                "INSERT INTO activities (id, account_id, activity_type, activity_type_override, \
                 subtype, status, activity_date, quantity, unit_price, amount, fee, tax, currency, \
                 notes, metadata, is_user_modified, needs_review, created_at, updated_at) VALUES \
                 ('deposit', 'checking', 'DEPOSIT', NULL, NULL, 'POSTED', \
                  '2026-04-01T09:30:00.123456Z', NULL, NULL, '100.25', NULL, NULL, 'USD', 'a note', \
                  '{\"source\":\"csv\"}', 0, 0, '2026-04-01T09:30:00Z', '2026-04-01T09:30:00Z'), \
                 ('fee', 'checking', 'FEE', NULL, NULL, 'POSTED', '2026-04-02', NULL, NULL, '4', \
                  '0.5', '0.1', 'USD', NULL, NULL, 0, 0, '2026-04-02 10:00:00', '2026-04-02 10:00:00'), \
                 ('refund', 'checking', 'WITHDRAWAL', 'CREDIT', 'REFUND', 'POSTED', \
                  '2026-04-03T00:00:00+00:00', NULL, NULL, '12', NULL, NULL, 'USD', NULL, NULL, 0, 0, \
                  '2026-04-03 10:00:00.250', '2026-04-03 10:00:00.250'), \
                 ('draft', 'checking', 'DEPOSIT', NULL, NULL, 'DRAFT', '2026-04-04T00:00:00Z', '3', \
                  '2', NULL, NULL, NULL, 'USD', NULL, NULL, 0, 0, '2026-04-04T00:00:00Z', \
                  '2026-04-04T00:00:00Z'), \
                 ('archived', 'closed', 'DEPOSIT', NULL, NULL, 'POSTED', '2026-04-01T00:00:00Z', \
                  NULL, NULL, '9', NULL, NULL, 'USD', NULL, NULL, 0, 0, '2026-04-01T00:00:00Z', \
                  '2026-04-01T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert activities");
        }
        let accounts = vec!["checking".to_string(), "closed".to_string()];

        let ledger = repo
            .get_cash_ledger_activities(&accounts)
            .expect("ledger read");
        let whole: Vec<CashLedgerActivity> = repo
            .get_activities_by_account_ids(&accounts)
            .expect("full read")
            .iter()
            .map(CashLedgerActivity::from)
            .collect();

        assert_eq!(ledger.len(), 4, "the archived account's row is left out");
        assert_eq!(ledger, whole);
    }

    #[tokio::test]
    async fn retyping_the_broker_leg_of_a_mixed_pair_keeps_the_manual_unlink_local() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO accounts \
                 (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
                  platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('broker-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                         'provider-account-1', 0, 'portfolio'), \
                        ('manual-account', 'Manual Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, NULL, \
                         NULL, 0, 'portfolio')",
            )
            .execute(&mut conn)
            .expect("insert accounts");
            diesel::sql_query(
                "INSERT INTO import_runs \
                 (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
                  review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, \
                  created_at, updated_at) \
                 VALUES ('broker-run', 'broker-account', 'SNAPTRADE', 'SYNC', \
                         'INCREMENTAL', 'COMPLETED', '2026-01-01T00:00:00Z', \
                         '2026-01-01T00:00:01Z', 'NEVER', '2026-01-01T00:00:01Z', \
                         NULL, NULL, NULL, NULL, NULL, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
            )
            .execute(&mut conn)
            .expect("insert broker import run");
            diesel::sql_query(
                "INSERT INTO activities \
                 (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
                  status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
                  fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
                  idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('broker-out', 'broker-account', NULL, 'TRANSFER_OUT', NULL, NULL, NULL, \
                         'POSTED', '2026-01-01T00:00:00Z', NULL, NULL, NULL, '50', NULL, 'USD', \
                         NULL, NULL, NULL, 'SNAPTRADE', 'broker-record-1', 'pair-1', \
                         'broker-key', 'broker-run', 0, 0, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'), \
                        ('manual-in', 'manual-account', NULL, 'TRANSFER_IN', NULL, NULL, NULL, \
                         'POSTED', '2026-01-01T00:00:00Z', NULL, NULL, NULL, '50', NULL, 'USD', \
                         NULL, NULL, NULL, 'MANUAL', NULL, 'pair-1', \
                         NULL, NULL, 0, 0, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert pair");
        }

        let mut update = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: Some("manual-in".to_string()),
            retype: true,
            unlink_transfer_group_id: Some("pair-1".to_string()),
            split_review: None,
            id: "broker-out".to_string(),
            account_id: "broker-account".to_string(),
            asset: None,
            activity_type: "WITHDRAWAL".to_string(),
            subtype: None,
            activity_date: "2026-01-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(50, 0))),
            status: Some(ActivityStatus::Posted),
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        };
        update.split_review = Some(vec![
            repo.preview_split_effect(&update)
                .expect("review edited leg"),
            repo.preview_unchanged_split_effect("manual-in")
                .expect("review unlinked leg"),
        ]);
        repo.bulk_mutate_activities(Vec::new(), vec![update], Vec::new())
            .await
            .expect("retype and unlink");

        let mut conn = get_connection(&pool).expect("conn");
        let manual_group = activities::table
            .find("manual-in")
            .select(activities::source_group_id)
            .first::<Option<String>>(&mut conn)
            .expect("manual leg");
        assert!(manual_group.is_none());
        // As with a plain unlink of a pair with a broker leg, the manual leg's
        // unlink stays on this device.
        let manual_rows = sync_outbox::table
            .filter(sync_outbox::entity_id.eq("manual-in"))
            .count()
            .get_result::<i64>(&mut conn)
            .expect("manual outbox rows");
        assert_eq!(manual_rows, 0);
    }

    #[tokio::test]
    async fn update_broker_activity_queues_user_patch_outbox() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO accounts \
                 (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
                  platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('broker-local-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                         'provider-account-1', 0, 'portfolio')",
            )
            .execute(&mut conn)
            .expect("insert broker account");

            diesel::sql_query(
                "INSERT INTO import_runs \
                 (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
                  review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, \
                  created_at, updated_at) \
                 VALUES ('local-import-run', 'broker-local-account', 'SNAPTRADE', 'SYNC', \
                         'INCREMENTAL', 'COMPLETED', '2026-01-01T00:00:00Z', \
                         '2026-01-01T00:00:01Z', 'NEVER', '2026-01-01T00:00:01Z', \
                         NULL, NULL, NULL, NULL, NULL, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
            )
            .execute(&mut conn)
            .expect("insert broker import run");

            diesel::sql_query(
                "INSERT INTO activities \
                 (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
                  status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
                  fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
                  idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('broker-local-activity', 'broker-local-account', NULL, 'BUY', NULL, NULL, NULL, \
                         'POSTED', '2026-01-01T00:00:00Z', NULL, '10', '5', '50', '1', 'USD', \
                         NULL, 'Broker note', '{\"broker\":\"keep\"}', 'SNAPTRADE', 'broker-record-1', \
                         NULL, 'local-idempotency-key', 'local-import-run', 0, 1, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert broker activity");
        }

        repo.update_activity(ActivityUpdate {
            description: Some("Edited description".to_string()),
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "broker-local-activity".to_string(),
            account_id: "broker-local-account".to_string(),
            asset: None,
            activity_type: "SELL".to_string(),
            subtype: Some("DRIP".to_string()),
            activity_date: "2026-01-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: Some(ActivityStatus::Posted),
            needs_review: Some(false),
            notes: Some(Some("User note".to_string())),
            fx_rate: None,
            metadata: None,
        })
        .await
        .expect("update broker activity");

        let mut conn = get_connection(&pool).expect("conn");
        let activity_type_row = activities::table
            .find("broker-local-activity")
            .select((
                activities::activity_type,
                activities::activity_type_override,
            ))
            .first::<(String, Option<String>)>(&mut conn)
            .expect("broker activity type row");
        assert_eq!(activity_type_row.0, "BUY");
        assert_eq!(activity_type_row.1.as_deref(), Some("SELL"));
        let needs_review = activities::table
            .find("broker-local-activity")
            .select(activities::needs_review)
            .first::<i32>(&mut conn)
            .expect("broker activity needs_review");
        assert_eq!(needs_review, 0);

        let rows = sync_outbox::table
            .select((
                sync_outbox::entity,
                sync_outbox::entity_id,
                sync_outbox::op,
                sync_outbox::payload,
            ))
            .load::<(String, String, String, String)>(&mut conn)
            .expect("sync outbox rows");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "broker_activity_user_patch");
        assert!(rows[0].1.starts_with("broker_activity_patch:"));
        assert_eq!(rows[0].2, "update");

        let payload: serde_json::Value = serde_json::from_str(&rows[0].3).expect("outbox payload");
        assert_eq!(payload["source_system"], "SNAPTRADE");
        assert_eq!(payload["provider_account_id"], "provider-account-1");
        assert_eq!(payload["source_record_id"], "broker-record-1");
        assert_eq!(payload["overlay"]["notes"], "User note");
        assert_eq!(payload["overlay"]["description"], "Edited description");
        assert_eq!(payload["overlay"]["activityTypeOverride"], "SELL");
        assert_eq!(payload["overlay"]["subtype"], "DRIP");
        assert_eq!(payload["overlay"]["needsReview"], false);
        assert!(payload.get("account_id").is_none());
        assert!(payload.get("amount").is_none());
        assert!(payload.get("import_run_id").is_none());
        assert!(payload.get("source_group_id").is_none());
        // The amounts and date were left alone, so the paired device keeps its own.
        assert!(payload["overlay"].get("economics").is_none());
    }

    #[tokio::test]
    async fn search_activities_uses_effective_broker_activity_type() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "broker-buy-override",
                    activity_type: "BUY",
                    activity_type_override: Some("SELL"),
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-sell",
                    amount: "50",
                    notes: "Broker override",
                    subtype: Some("INTERNALSECURITYTRANSFER"),
                },
            );
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "broker-dividend",
                    activity_type: "DIVIDEND",
                    activity_type_override: None,
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-dividend",
                    amount: "5",
                    notes: "Broker dividend",
                    subtype: None,
                },
            );
            diesel::update(activities::table.find("broker-dividend"))
                .set((
                    activities::fee.eq(Some("1".to_string())),
                    activities::tax.eq(Some("2".to_string())),
                    activities::needs_review.eq(1),
                ))
                .execute(&mut conn)
                .expect("set dividend charges");
        }

        let filtered = repo
            .search_activities(
                0,
                10,
                None,
                Some(vec!["SELL".to_string()]),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search by effective type");
        assert_eq!(filtered.data.len(), 1);
        assert_eq!(filtered.data[0].id, "broker-buy-override");
        assert_eq!(filtered.data[0].activity_type, "SELL");

        // Server-side filter by exact activity id returns just that activity,
        // regardless of other rows or paging.
        let by_id = repo
            .search_activities(
                0,
                10,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec!["broker-dividend".to_string()]),
                None,
            )
            .expect("search by activity id");
        assert_eq!(by_id.data.len(), 1);
        assert_eq!(by_id.data[0].id, "broker-dividend");
        assert_eq!(by_id.data[0].amount.as_deref(), Some("5"));

        let needs_review = repo
            .search_activities(
                0,
                10,
                None,
                None,
                None,
                None,
                Some(true),
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search by independent review flag");
        assert_eq!(needs_review.data.len(), 1);
        assert_eq!(needs_review.data[0].id, "broker-dividend");
        assert_eq!(needs_review.data[0].status, ActivityStatus::Posted);

        let sorted = repo
            .search_activities(
                0,
                10,
                None,
                None,
                None,
                Some(Sort {
                    id: "activityType".to_string(),
                    desc: false,
                }),
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("sort by effective type");
        let ids: Vec<&str> = sorted
            .data
            .iter()
            .map(|activity| activity.id.as_str())
            .collect();
        assert_eq!(ids, vec!["broker-dividend", "broker-buy-override"]);

        let subtype_match = repo
            .search_activities(
                0,
                10,
                None,
                None,
                Some("InternalSecurityTransfer".to_string()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search by subtype keyword");
        assert_eq!(subtype_match.data.len(), 1);
        assert_eq!(subtype_match.data[0].id, "broker-buy-override");
    }

    #[tokio::test]
    async fn search_activities_orders_same_instant_rows_in_application_order() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "cash-account");
            // Three date-only rows share an instant: the engine applies them by
            // created_at, then id. A later row anchors the newest-first order.
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, activity_type, status, activity_date, amount, currency,
                  is_user_modified, needs_review, created_at, updated_at)
                 VALUES
                 ('first', 'cash-account', 'DEPOSIT', 'POSTED', '2026-03-02T00:00:00+00:00',
                  '10', 'USD', 0, 0, '2026-03-05T10:00:00.100+00:00', '2026-03-05T10:00:00+00:00'),
                 ('second-b', 'cash-account', 'WITHDRAWAL', 'POSTED', '2026-03-02T00:00:00+00:00',
                  '3', 'USD', 0, 0, '2026-03-05T10:00:00.200+00:00', '2026-03-05T10:00:00+00:00'),
                 ('second-a', 'cash-account', 'WITHDRAWAL', 'POSTED', '2026-03-02T00:00:00+00:00',
                  '2', 'USD', 0, 0, '2026-03-05T10:00:00.200+00:00', '2026-03-05T10:00:00+00:00'),
                 ('later', 'cash-account', 'DEPOSIT', 'POSTED', '2026-03-03T00:00:00+00:00',
                  '1', 'USD', 0, 0, '2026-03-05T09:00:00+00:00', '2026-03-05T09:00:00+00:00')",
            )
            .execute(&mut conn)
            .expect("insert same-instant activities");
        }

        let ids_for = |sort: Option<Sort>| -> Vec<String> {
            repo.search_activities(
                0,
                10,
                Some(vec!["cash-account".to_string()]),
                None,
                None,
                sort,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search activities")
            .data
            .into_iter()
            .map(|activity| activity.id)
            .collect()
        };

        let newest_first = vec!["later", "second-b", "second-a", "first"];
        assert_eq!(
            ids_for(Some(Sort {
                id: "date".to_string(),
                desc: true,
            })),
            newest_first
        );
        assert_eq!(ids_for(None), newest_first);
        assert_eq!(
            ids_for(Some(Sort {
                id: "date".to_string(),
                desc: false,
            })),
            vec!["first", "second-a", "second-b", "later"]
        );
    }

    #[tokio::test]
    async fn search_activities_filters_by_exact_asset_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "symbol-account");
            // The other ids and names all contain "v", as the keyword search would match.
            diesel::sql_query(
                "INSERT INTO assets
                 (id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                  instrument_type, instrument_symbol, created_at, updated_at)
                 VALUES
                 ('v', 'INVESTMENT', 'Visa', 'V', 1, 'MARKET', 'USD', 'EQUITY', 'V',
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('vti', 'INVESTMENT', 'Vanguard Total', 'VTI', 1, 'MARKET', 'USD', 'EQUITY', 'VTI',
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('nvda', 'INVESTMENT', 'Nvidia', 'NVDA', 1, 'MARKET', 'USD', 'EQUITY', 'NVDA',
                  CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert assets");
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, asset_id, activity_type, status, activity_date, quantity,
                  unit_price, amount, currency, is_user_modified, needs_review, created_at, updated_at)
                 VALUES
                 ('v-buy-1', 'symbol-account', 'v', 'BUY', 'POSTED', '2026-01-01T00:00:00Z',
                  '1', '5', '5', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('v-buy-2', 'symbol-account', 'v', 'BUY', 'POSTED', '2026-01-02T00:00:00Z',
                  '1', '5', '5', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('v-sell', 'symbol-account', 'v', 'SELL', 'POSTED', '2026-01-03T00:00:00Z',
                  '2', '5', '10', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('vti-buy', 'symbol-account', 'vti', 'BUY', 'POSTED', '2026-01-04T00:00:00Z',
                  '1', '5', '5', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('nvda-buy', 'symbol-account', 'nvda', 'BUY', 'POSTED', '2026-01-05T00:00:00Z',
                  '1', '5', '5', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('deposit', 'symbol-account', NULL, 'DEPOSIT', 'POSTED', '2026-01-06T00:00:00Z',
                  NULL, NULL, '5', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert activities");
        }

        let search = |page_size: i64, types: Option<&str>, assets: &[&str]| {
            let found = repo
                .search_activities(
                    0,
                    page_size,
                    None,
                    types.map(|t| vec![t.to_string()]),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(assets.iter().map(|id| id.to_string()).collect()),
                )
                .expect("search by asset id");
            let ids: Vec<String> = found.data.into_iter().map(|row| row.id).collect();
            (ids, found.meta.total_row_count)
        };
        let rows = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();

        // One id matches only that asset.
        assert_eq!(
            search(10, None, &["v"]),
            (rows(&["v-sell", "v-buy-2", "v-buy-1"]), 3)
        );
        // Several ids match any of them.
        assert_eq!(
            search(10, None, &["vti", "nvda"]),
            (rows(&["nvda-buy", "vti-buy"]), 2)
        );
        // Other filters narrow it further.
        assert_eq!(
            search(10, Some("BUY"), &["v"]),
            (rows(&["v-buy-2", "v-buy-1"]), 2)
        );
        // The total counts every match, not just the page.
        assert_eq!(search(1, None, &["v"]), (rows(&["v-sell"]), 3));
    }

    #[tokio::test]
    async fn search_activities_returns_the_asset_contract_multiplier() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "option-account");
            diesel::sql_query(
                r#"INSERT INTO assets
                   (id, kind, name, display_code, metadata, is_active, quote_mode, quote_ccy,
                    instrument_type, instrument_symbol, created_at, updated_at)
                   VALUES
                   ('option-mini', 'INVESTMENT', 'Mini option', 'AAPL7',
                    '{"option":{"underlyingAssetId":"AAPL","expiration":"2026-12-18","right":"CALL","strike":"150","multiplier":"10"}}',
                    1, 'MARKET', 'USD', 'OPTION', 'AAPL7 261218C00150000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                   ('option-standard', 'INVESTMENT', 'Standard option', 'AAPL', NULL,
                    1, 'MARKET', 'USD', 'OPTION', 'AAPL 261218C00150000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)"#,
            )
            .execute(&mut conn)
            .expect("insert option assets");
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, asset_id, activity_type, status, activity_date, quantity,
                  unit_price, amount, currency, is_user_modified, needs_review, created_at, updated_at)
                 VALUES
                 ('mini-buy', 'option-account', 'option-mini', 'BUY', 'POSTED',
                  '2026-01-01T00:00:00Z', '1', '5', '50', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('standard-buy', 'option-account', 'option-standard', 'BUY', 'POSTED',
                  '2026-01-02T00:00:00Z', '1', '5', '500', 'USD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert option activities");
        }

        let results = repo
            .search_activities(
                0,
                10,
                Some(vec!["option-account".to_string()]),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search option activities");

        let multipliers: HashMap<&str, Option<&str>> = results
            .data
            .iter()
            .map(|activity| {
                (
                    activity.id.as_str(),
                    activity.asset_contract_multiplier.as_deref(),
                )
            })
            .collect();
        assert_eq!(multipliers.get("mini-buy"), Some(&Some("10")));
        assert_eq!(multipliers.get("standard-buy"), Some(&Some("100")));
    }

    /// The data export reads archived accounts' rows on request, which the
    /// activity search never does.
    #[tokio::test]
    async fn export_activities_includes_archived_accounts_only_on_request() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "open-account");
            insert_account_with_archived(&mut conn, "closed-account", true);
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, asset_id, activity_type, status, activity_date, quantity,
                  unit_price, amount, currency, is_user_modified, needs_review, created_at, updated_at)
                 VALUES
                 ('open-deposit', 'open-account', NULL, 'DEPOSIT', 'POSTED',
                  '2026-01-02T00:00:00Z', NULL, NULL, '100', 'CAD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('closed-deposit', 'closed-account', NULL, 'DEPOSIT', 'POSTED',
                  '2026-01-05T00:00:00Z', NULL, NULL, '50', 'CAD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('closed-old', 'closed-account', NULL, 'DEPOSIT', 'POSTED',
                  '2025-06-01T00:00:00Z', NULL, NULL, '10', 'CAD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert activities");
        }

        let ids = |response: ActivitySearchResponse| {
            response
                .data
                .into_iter()
                .map(|activity| activity.id)
                .collect::<Vec<_>>()
        };

        let without = repo.export_activities(false, None, None).expect("export");
        assert_eq!(ids(without), vec!["open-deposit"]);

        let with = repo.export_activities(true, None, None).expect("export");
        assert_eq!(
            ids(with),
            vec!["closed-deposit", "open-deposit", "closed-old"]
        );

        let ranged = repo
            .export_activities(
                true,
                Some("2026-01-01T00:00:00Z".parse().unwrap()),
                Some("2026-01-03T00:00:00Z".parse().unwrap()),
            )
            .expect("export");
        assert_eq!(ids(ranged), vec!["open-deposit"]);

        let search = repo
            .search_activities(
                0, 10, None, None, None, None, None, None, None, None, None, None,
            )
            .expect("search");
        assert_eq!(
            search.meta.total_row_count, 1,
            "search still skips archived rows"
        );
    }

    #[tokio::test]
    async fn search_activities_returns_the_asset_quote_currency() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "quote-account");
            diesel::sql_query(
                "INSERT INTO assets
                 (id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                  instrument_type, instrument_symbol, created_at, updated_at)
                 VALUES
                 ('option-usd', 'INVESTMENT', 'USD option', 'AAPL', 1, 'MARKET', 'USD',
                  'OPTION', 'AAPL 261218C00150000', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert option asset");
            diesel::sql_query(
                "INSERT INTO activities
                 (id, account_id, asset_id, activity_type, status, activity_date, quantity,
                  unit_price, amount, currency, is_user_modified, needs_review, created_at, updated_at)
                 VALUES
                 ('cad-option-buy', 'quote-account', 'option-usd', 'BUY', 'POSTED',
                  '2026-01-01T00:00:00Z', '1', '7', '700', 'CAD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                 ('assetless-deposit', 'quote-account', NULL, 'DEPOSIT', 'POSTED',
                  '2026-01-02T00:00:00Z', NULL, NULL, '100', 'CAD', 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert activities");
        }

        let results = repo
            .search_activities(
                0,
                10,
                Some(vec!["quote-account".to_string()]),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("search activities");

        let quote_ccys: HashMap<&str, Option<&str>> = results
            .data
            .iter()
            .map(|activity| (activity.id.as_str(), activity.asset_quote_ccy.as_deref()))
            .collect();
        assert_eq!(quote_ccys.get("cad-option-buy"), Some(&Some("USD")));
        assert_eq!(quote_ccys.get("assetless-deposit"), Some(&None));
    }

    #[tokio::test]
    async fn category_queries_use_effective_broker_activity_type() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "effective-buy",
                    activity_type: "FEE",
                    activity_type_override: Some("BUY"),
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-buy",
                    amount: "50",
                    notes: "Effective buy",
                    subtype: None,
                },
            );
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "effective-dividend",
                    activity_type: "BUY",
                    activity_type_override: Some("DIVIDEND"),
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-income",
                    amount: "5",
                    notes: "Effective dividend",
                    subtype: None,
                },
            );
        }

        let trading_ids: Vec<String> = repo
            .get_trading_activities()
            .expect("trading activities")
            .into_iter()
            .map(|activity| activity.id)
            .collect();
        let income_ids: Vec<String> = repo
            .get_income_activities()
            .expect("income activities")
            .into_iter()
            .map(|activity| activity.id)
            .collect();

        assert_eq!(trading_ids, vec!["effective-buy"]);
        assert_eq!(income_ids, vec!["effective-dividend"]);
    }

    #[tokio::test]
    async fn search_activities_in_utc_range_uses_exact_timestamp_bounds() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            diesel::sql_query(
                "INSERT INTO activities \
                 (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
                  status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
                  fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
                  idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES \
                 ('local-evening-transfer', 'broker-local-account', NULL, 'TRANSFER_IN', NULL, NULL, NULL, \
                  'POSTED', '2024-01-04T02:13:00+00:00', NULL, NULL, NULL, '1685.43', NULL, 'USD', \
                  NULL, 'Belongs to Jan 3 in Toronto', NULL, 'CSV', 'range-1', NULL, \
                  'local-evening-transfer-key', 'local-import-run', 0, 0, \
                  '2024-01-04T02:13:00+00:00', '2024-01-04T02:13:00+00:00'), \
                 ('next-local-day-transfer', 'broker-local-account', NULL, 'TRANSFER_IN', NULL, NULL, NULL, \
                  'POSTED', '2024-01-04T05:30:00+00:00', NULL, NULL, NULL, '10', NULL, 'USD', \
                  NULL, 'Belongs to Jan 4 in Toronto', NULL, 'CSV', 'range-2', NULL, \
                  'next-local-day-transfer-key', 'local-import-run', 0, 0, \
                  '2024-01-04T05:30:00+00:00', '2024-01-04T05:30:00+00:00')",
            )
            .execute(&mut conn)
            .expect("insert activities");
        }

        let date_from_utc = DateTime::parse_from_rfc3339("2024-01-03T05:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);
        let date_to_utc_exclusive = DateTime::parse_from_rfc3339("2024-01-04T05:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);

        let response = repo
            .search_activities_in_utc_range(
                0,
                10,
                None,
                Some(vec!["TRANSFER_IN".to_string()]),
                None,
                Some(Sort {
                    id: "date".to_string(),
                    desc: true,
                }),
                None,
                Some(date_from_utc),
                Some(date_to_utc_exclusive),
                None,
                None,
                None,
            )
            .expect("search by utc range");

        assert_eq!(response.meta.total_row_count, 1);
        assert_eq!(response.data[0].id, "local-evening-transfer");
    }

    #[tokio::test]
    async fn notes_only_broker_edit_preserves_type_override_and_base_type_clears_it() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "broker-activity-with-override",
                    activity_type: "BUY",
                    activity_type_override: Some("SELL"),
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-override",
                    amount: "50",
                    notes: "Old note",
                    subtype: None,
                },
            );
        }

        repo.update_activity(ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "broker-activity-with-override".to_string(),
            account_id: "broker-local-account".to_string(),
            asset: None,
            activity_type: "SELL".to_string(),
            subtype: None,
            activity_date: "2026-01-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: Some(ActivityStatus::Posted),
            needs_review: None,
            notes: Some(Some("New note".to_string())),
            fx_rate: None,
            metadata: None,
        })
        .await
        .expect("notes-only update");

        let mut conn = get_connection(&pool).expect("conn");
        let type_row = activities::table
            .find("broker-activity-with-override")
            .select((
                activities::activity_type,
                activities::activity_type_override,
                activities::notes,
            ))
            .first::<(String, Option<String>, Option<String>)>(&mut conn)
            .expect("activity type row");
        assert_eq!(type_row.0, "BUY");
        assert_eq!(type_row.1.as_deref(), Some("SELL"));
        assert_eq!(type_row.2.as_deref(), Some("New note"));

        repo.update_activity(ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "broker-activity-with-override".to_string(),
            account_id: "broker-local-account".to_string(),
            asset: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-01-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: Some(ActivityStatus::Posted),
            needs_review: None,
            notes: Some(Some("New note".to_string())),
            fx_rate: None,
            metadata: None,
        })
        .await
        .expect("clear override update");

        let cleared_override = activities::table
            .find("broker-activity-with-override")
            .select(activities::activity_type_override)
            .first::<Option<String>>(&mut conn)
            .expect("cleared override");
        assert_eq!(cleared_override, None);
    }

    #[tokio::test]
    async fn broker_note_edit_keeps_the_paired_devices_own_amounts() {
        // The paired device edited this amount to 60 before amounts synced, so the
        // two devices disagree; that edit must survive a note added here.
        let (receiver_pool, receiver_writer, _receiver_dir) = setup_db();
        {
            let mut conn = get_connection(&receiver_pool).expect("receiver conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "receiver-activity",
                    activity_type: "BUY",
                    activity_type_override: None,
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-note",
                    amount: "60",
                    notes: "Broker note",
                    subtype: None,
                },
            );
            diesel::update(activities::table.find("receiver-activity"))
                .set(activities::is_user_modified.eq(1))
                .execute(&mut conn)
                .expect("receiver's own edit");
        }

        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "sender-activity",
                    activity_type: "BUY",
                    activity_type_override: None,
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-note",
                    amount: "50",
                    notes: "Broker note",
                    subtype: None,
                },
            );
        }
        // The edit form sends every field back; numbers may come back in another
        // scale and the date in another format, with the same values.
        ActivityRepository::new(pool.clone(), writer)
            .update_activity(ActivityUpdate {
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: None,
                id: "sender-activity".to_string(),
                account_id: "broker-local-account".to_string(),
                asset: None,
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2026-01-01T00:00:00.000Z".to_string(),
                quantity: Some(Some(Decimal::new(10, 0))),
                unit_price: Some(Some(Decimal::new(500, 2))),
                currency: "USD".to_string(),
                fee: Some(Some(Decimal::new(100, 2))),
                tax: None,
                amount: Some(Some(Decimal::new(5000, 2))),
                status: Some(ActivityStatus::Posted),
                needs_review: None,
                notes: Some(Some("Lunch with a client".to_string())),
                description: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("note edit");

        let (entity_id, payload) = {
            let mut conn = get_connection(&pool).expect("conn");
            let rows = sync_outbox::table
                .select((sync_outbox::entity_id, sync_outbox::payload))
                .load::<(String, String)>(&mut conn)
                .expect("sync outbox rows");
            assert_eq!(rows.len(), 1);
            let payload: serde_json::Value =
                serde_json::from_str(&rows[0].1).expect("patch payload");
            assert!(payload["overlay"].get("economics").is_none());
            (rows[0].0.clone(), payload)
        };

        AppSyncRepository::new(receiver_pool.clone(), receiver_writer)
            .apply_remote_event_lww(
                SyncEntity::BrokerActivityUserPatch,
                entity_id,
                SyncOperation::Update,
                "note-edit-event".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                payload,
            )
            .await
            .expect("apply note edit");
        let mut conn = get_connection(&receiver_pool).expect("receiver conn");
        let (amount, notes) = activities::table
            .find("receiver-activity")
            .select((activities::amount, activities::notes))
            .first::<(Option<String>, Option<String>)>(&mut conn)
            .expect("receiver activity");
        assert_eq!(amount.as_deref(), Some("60"));
        assert_eq!(notes.as_deref(), Some("Lunch with a client"));
    }

    #[tokio::test]
    async fn broker_owned_only_edit_is_sent_to_paired_devices() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_and_import_run(&mut conn);
            insert_broker_activity(
                &mut conn,
                BrokerActivitySeed {
                    id: "broker-owned-local-edit",
                    activity_type: "BUY",
                    activity_type_override: None,
                    source_system: "SNAPTRADE",
                    source_record_id: "broker-record-owned",
                    amount: "50",
                    notes: "Broker note",
                    subtype: None,
                },
            );
        }

        repo.update_activity(ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "broker-owned-local-edit".to_string(),
            account_id: "broker-local-account".to_string(),
            asset: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-01-02T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(6000, 2))),
            status: Some(ActivityStatus::Posted),
            needs_review: None,
            notes: Some(Some("Broker note".to_string())),
            fx_rate: None,
            metadata: None,
        })
        .await
        .expect("broker-owned-only update");

        let mut conn = get_connection(&pool).expect("conn");
        let row = activities::table
            .find("broker-owned-local-edit")
            .select((activities::amount, activities::activity_date))
            .first::<(Option<String>, String)>(&mut conn)
            .expect("broker-owned local row");
        assert_eq!(row.0.as_deref(), Some("60.00"));
        assert_eq!(row.1, "2026-01-02T00:00:00+00:00");
        let outbox = sync_outbox::table
            .select((sync_outbox::entity, sync_outbox::payload))
            .load::<(String, String)>(&mut conn)
            .expect("sync outbox rows");
        assert_eq!(outbox.len(), 1);
        assert_eq!(outbox[0].0, "broker_activity_user_patch");
        let payload: serde_json::Value = serde_json::from_str(&outbox[0].1).expect("payload");
        let economics = &payload["overlay"]["economics"];
        assert_eq!(economics["amount"], "60.00");
        assert_eq!(economics["activityDate"], "2026-01-02T00:00:00+00:00");
        assert!(payload.get("account_id").is_none());
    }

    #[tokio::test]
    async fn checked_deletion_rejects_a_link_created_after_planning_without_writes() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-out");
            insert_account(&mut conn, "acc-in");
            insert_transfer_activity(&mut conn, "out", "acc-out", "TRANSFER_OUT", None, None);
            insert_transfer_activity(&mut conn, "in", "acc-in", "TRANSFER_IN", None, None);
        }
        let reviewed_ids = vec!["out".to_string()];
        repo.link_transfer_activities("out".into(), "in".into())
            .await
            .expect("concurrent link");
        let before_outbox = {
            let mut conn = get_connection(&pool).expect("conn");
            sync_outbox_count(&mut conn)
        };

        let error = repo
            .delete_activities_checked(reviewed_ids)
            .await
            .expect_err("stale deletion");
        assert!(error.to_string().contains("prepare deletion again"));
        assert!(repo.get_activity("out").is_ok());
        assert!(repo.get_activity("in").is_ok());
        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(sync_outbox_count(&mut conn), before_outbox);
    }

    #[tokio::test]
    async fn checked_deletion_returns_all_rows_and_preserves_broker_outbox_policy() {
        for broker in [false, true] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            {
                let mut conn = get_connection(&pool).expect("conn");
                insert_account(&mut conn, "acc-out");
                insert_account(&mut conn, "acc-in");
                insert_transfer_activity(
                    &mut conn,
                    "out",
                    "acc-out",
                    "TRANSFER_OUT",
                    Some("pair"),
                    None,
                );
                insert_transfer_activity(
                    &mut conn,
                    "in",
                    "acc-in",
                    "TRANSFER_IN",
                    Some("pair"),
                    None,
                );
                if broker {
                    diesel::update(activities::table)
                        .set((
                            activities::source_system.eq("SNAPTRADE"),
                            activities::source_record_id.eq("broker-record"),
                        ))
                        .execute(&mut conn)
                        .expect("broker provenance");
                }
            }
            let deleted = repo
                .delete_activities_checked(vec!["out".into(), "in".into()])
                .await
                .expect("reviewed pair");
            let ids: HashSet<&str> = deleted
                .iter()
                .map(|activity| activity.id.as_str())
                .collect();
            assert_eq!(ids, HashSet::from(["out", "in"]));
            assert!(repo.get_activity("out").is_err());
            assert!(repo.get_activity("in").is_err());
            let mut conn = get_connection(&pool).expect("conn");
            assert_eq!(sync_outbox_count(&mut conn), if broker { 0 } else { 2 });
        }
    }

    #[tokio::test]
    async fn checked_deletion_rejects_incomplete_or_missing_groups_atomically() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc");
            for id in ["one", "two", "fee"] {
                insert_transfer_activity(
                    &mut conn,
                    id,
                    "acc",
                    "DEPOSIT",
                    Some("broker-group"),
                    None,
                );
            }
        }
        for ids in [vec!["one", "two"], vec!["one", "two", "fee", "missing"]] {
            assert!(repo
                .delete_activities_checked(ids.into_iter().map(str::to_string).collect())
                .await
                .is_err());
            for id in ["one", "two", "fee"] {
                assert!(repo.get_activity(id).is_ok());
            }
            let mut conn = get_connection(&pool).expect("conn");
            assert_eq!(sync_outbox_count(&mut conn), 0);
        }
    }

    fn insert_activity_with_subtype(
        conn: &mut SqliteConnection,
        id: &str,
        account_id: &str,
        activity_type: &str,
        asset_id: Option<&str>,
        subtype: Option<&str>,
    ) {
        let activity = ActivityDB {
            description: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: asset_id.map(str::to_string),
            activity_type: activity_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: subtype.map(str::to_string),
            status: "POSTED".to_string(),
            activity_date: "2024-01-15T00:00:00+00:00".to_string(),
            settlement_date: None,
            quantity: Some("1".to_string()),
            unit_price: Some("100".to_string()),
            amount: Some("100".to_string()),
            fee: Some("0".to_string()),
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            metadata: None,
            source_system: Some("MANUAL".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: Some(format!("{id}-idempotency")),
            import_run_id: None,
            is_user_modified: 0,
            needs_review: 0,
            created_at: "2024-01-15T00:00:00+00:00".to_string(),
            updated_at: "2024-01-15T00:00:00+00:00".to_string(),
        };

        diesel::insert_into(activities::table)
            .values(&activity)
            .execute(conn)
            .expect("insert activity with subtype");
    }

    fn insert_spending_split(conn: &mut SqliteConnection, id: &str, activity_id: &str) {
        diesel::sql_query(format!(
            "INSERT INTO spending_activity_splits \
             (id, activity_id, taxonomy_id, category_id, amount, note, sort_order, created_at, updated_at) \
             VALUES ('{}', '{}', 'spending_categories', 'cat_food', '100', NULL, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            id, activity_id
        ))
        .execute(conn)
        .expect("insert spending split");
    }

    fn activity_metadata(conn: &mut SqliteConnection, id: &str) -> serde_json::Value {
        let metadata: Option<String> = activities::table
            .filter(activities::id.eq(id))
            .select(activities::metadata)
            .first(conn)
            .expect("activity metadata");
        serde_json::from_str(metadata.as_deref().expect("metadata should be set"))
            .expect("valid metadata")
    }

    fn activity_user_modified(conn: &mut SqliteConnection, id: &str) -> i32 {
        activities::table
            .filter(activities::id.eq(id))
            .select(activities::is_user_modified)
            .first(conn)
            .expect("activity is_user_modified")
    }

    #[tokio::test]
    async fn get_activities_by_ids_filters_missing_and_archived_accounts() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-active");
        insert_account_with_archived(&mut conn, "acc-archived", true);
        insert_activity_with_subtype(&mut conn, "act-active", "acc-active", "DEPOSIT", None, None);
        insert_activity_with_subtype(
            &mut conn,
            "act-archived",
            "acc-archived",
            "DEPOSIT",
            None,
            None,
        );
        drop(conn);

        let ids = vec![
            "act-archived".to_string(),
            "missing".to_string(),
            "act-active".to_string(),
        ];
        let activities = repo.get_activities_by_ids(&ids).expect("activities");
        let activity_ids = activities
            .iter()
            .map(|activity| activity.id.as_str())
            .collect::<Vec<_>>();

        assert_eq!(activity_ids, vec!["act-active"]);

        let all_activity_ids: HashSet<String> = repo
            .get_activities_including_archived_accounts()
            .expect("all activities")
            .into_iter()
            .map(|activity| activity.id)
            .collect();
        assert_eq!(
            all_activity_ids,
            HashSet::from(["act-active".to_string(), "act-archived".to_string()])
        );
    }

    #[tokio::test]
    async fn split_activities_by_asset_cover_every_account_and_the_effective_type() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-active");
        insert_account_with_archived(&mut conn, "acc-archived", true);
        for asset in ["asset-aapl", "asset-msft"] {
            diesel::insert_into(assets::table)
                .values((
                    assets::id.eq(asset),
                    assets::kind.eq("INVESTMENT"),
                    assets::is_active.eq(1),
                    assets::quote_mode.eq("MARKET"),
                    assets::quote_ccy.eq("USD"),
                    assets::created_at.eq("2024-01-15T00:00:00+00:00"),
                    assets::updated_at.eq("2024-01-15T00:00:00+00:00"),
                ))
                .execute(&mut conn)
                .expect("insert asset");
        }
        let rows = [
            ("split-archived", "acc-archived", "SPLIT", "asset-aapl"),
            ("split-override", "acc-active", "ADJUSTMENT", "asset-aapl"),
            ("buy", "acc-active", "BUY", "asset-aapl"),
            ("split-other-asset", "acc-active", "SPLIT", "asset-msft"),
        ];
        for (id, account, kind, asset) in rows {
            insert_activity_with_subtype(&mut conn, id, account, kind, Some(asset), None);
        }
        diesel::update(activities::table.filter(activities::id.eq("split-override")))
            .set(activities::activity_type_override.eq(Some("SPLIT")))
            .execute(&mut conn)
            .expect("override");
        drop(conn);

        let mut ids: Vec<String> = repo
            .get_split_activities_by_asset_ids(&["asset-aapl".to_string()])
            .expect("splits")
            .into_iter()
            .map(|activity| activity.id)
            .collect();
        ids.sort();
        assert_eq!(ids, vec!["split-archived", "split-override"]);
        assert!(repo
            .get_split_activities_by_asset_ids(&[])
            .expect("empty")
            .is_empty());
    }

    #[tokio::test]
    async fn get_activities_by_ids_empty_input_returns_empty() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool, writer);

        let activities = repo
            .get_activities_by_ids(&[])
            .expect("empty activity lookup");

        assert!(activities.is_empty());
    }

    #[tokio::test]
    async fn holdings_snapshot_bounds_ignore_zero_quantity_and_archived_accounts() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-open");
        insert_account_with_archived(&mut conn, "acc-archived", true);

        insert_holdings_snapshot(
            &mut conn,
            "acc-open",
            "2026-01-01",
            r#"{"AAPL":{"quantity":"3"},"MSFT":{"quantity":"0"}}"#,
        );
        insert_holdings_snapshot(
            &mut conn,
            "acc-open",
            "2026-02-01",
            r#"{"AAPL":{"quantity":"0"},"MSFT":{"quantity":"4"}}"#,
        );
        insert_holdings_snapshot(
            &mut conn,
            "acc-open",
            "2026-03-01",
            r#"{"AAPL":{"quantity":"2"}}"#,
        );
        insert_holdings_snapshot(
            &mut conn,
            "acc-archived",
            "2026-01-01",
            r#"{"ARCH":{"quantity":"5"}}"#,
        );

        let asset_ids = vec![
            "AAPL".to_string(),
            "MSFT".to_string(),
            "ARCH".to_string(),
            "NONE".to_string(),
        ];
        let bounds = repo
            .get_holdings_snapshot_bounds_for_assets(&asset_ids)
            .expect("holdings bounds");

        assert_eq!(
            bounds.get("AAPL"),
            Some(&(
                Some(NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
                Some(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap())
            ))
        );
        assert_eq!(
            bounds.get("MSFT"),
            Some(&(
                Some(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()),
                Some(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap())
            ))
        );
        assert!(!bounds.contains_key("ARCH"));
        assert!(!bounds.contains_key("NONE"));
    }

    #[tokio::test]
    async fn update_activity_patches_subtype_and_review_independently() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-subtype");
        insert_activity_with_subtype(
            &mut conn,
            "activity-subtype",
            "acc-subtype",
            "DIVIDEND",
            None,
            Some("DRIP"),
        );
        diesel::update(activities::table.find("activity-subtype"))
            .set((
                activities::status.eq("DRAFT"),
                activities::needs_review.eq(1),
            ))
            .execute(&mut conn)
            .expect("flag activity for review");

        let mut patch = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "activity-subtype".to_string(),
            account_id: "acc-subtype".to_string(),
            asset: None,
            activity_type: "DIVIDEND".to_string(),
            subtype: Some(String::new()),
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        };
        let updated = repo
            .update_activity(patch.clone())
            .await
            .expect("update activity");

        assert_eq!(updated.subtype, None);
        assert_eq!(updated.status, ActivityStatus::Draft);
        assert!(updated.needs_review);

        let bulk_updated = repo
            .bulk_mutate_activities(Vec::new(), vec![patch.clone()], Vec::new())
            .await
            .expect("bulk update activity")
            .updated
            .into_iter()
            .next()
            .expect("bulk update result");
        assert_eq!(bulk_updated.status, ActivityStatus::Draft);
        assert!(bulk_updated.needs_review);

        patch.status = Some(ActivityStatus::Posted);
        patch.needs_review = Some(false);
        let approved = repo.update_activity(patch).await.expect("approve activity");
        assert_eq!(approved.status, ActivityStatus::Posted);
        assert!(!approved.needs_review);
    }

    #[tokio::test]
    async fn update_activity_patches_notes_in_single_and_bulk_updates() {
        for bulk in [false, true] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-notes");
            insert_activity_with_subtype(
                &mut conn,
                "activity-notes",
                "acc-notes",
                "DIVIDEND",
                None,
                None,
            );
            drop(conn);

            for (comment, expected) in [
                (Some(serde_json::json!("original")), Some("original")),
                (None, Some("original")),
                (Some(serde_json::json!("replacement")), Some("replacement")),
                (Some(serde_json::Value::Null), None),
                (Some(serde_json::json!("")), Some("")),
                (None, Some("")),
            ] {
                let mut input = serde_json::json!({
                    "id": "activity-notes", "accountId": "acc-notes",
                    "activityType": "DIVIDEND", "activityDate": "2024-01-15",
                    "currency": "USD"
                });
                if let Some(comment) = comment {
                    input["comment"] = comment;
                }
                let patch: ActivityUpdate = serde_json::from_value(input).expect("notes patch");
                let updated = if bulk {
                    repo.bulk_mutate_activities(Vec::new(), vec![patch], Vec::new())
                        .await
                        .expect("bulk notes update")
                        .updated
                        .into_iter()
                        .next()
                        .expect("bulk update result")
                } else {
                    repo.update_activity(patch).await.expect("notes update")
                };
                assert_eq!(updated.notes.as_deref(), expected, "bulk={bulk}");
                assert_eq!(
                    repo.get_activity("activity-notes")
                        .expect("stored activity")
                        .notes
                        .as_deref(),
                    expected
                );
            }
        }
    }

    #[tokio::test]
    async fn update_activity_preserves_omitted_asset_and_clears_explicit_patch() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-adjustment");
        diesel::insert_into(assets::table)
            .values((
                assets::id.eq("asset-aapl"),
                assets::kind.eq("INVESTMENT"),
                assets::is_active.eq(1),
                assets::quote_mode.eq("MARKET"),
                assets::quote_ccy.eq("USD"),
                assets::created_at.eq("2024-01-15T00:00:00+00:00"),
                assets::updated_at.eq("2024-01-15T00:00:00+00:00"),
            ))
            .execute(&mut conn)
            .expect("insert asset");
        insert_activity_with_subtype(
            &mut conn,
            "security-adjustment",
            "acc-adjustment",
            "ADJUSTMENT",
            Some("asset-aapl"),
            Some("CASH_SWEEP"),
        );
        drop(conn);

        let omitted_update = || ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "security-adjustment".to_string(),
            account_id: "acc-adjustment".to_string(),
            asset: None,
            activity_type: "ADJUSTMENT".to_string(),
            subtype: Some("CASH_SWEEP".to_string()),
            activity_date: "2024-01-15".to_string(),
            quantity: Some(None),
            unit_price: Some(None),
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(25, 0))),
            status: None,
            needs_review: Some(false),
            notes: None,
            fx_rate: None,
            metadata: None,
        };

        let preserved = repo
            .update_activity(omitted_update())
            .await
            .expect("preserve omitted adjustment asset");

        assert_eq!(preserved.asset_id.as_deref(), Some("asset-aapl"));

        let bulk_preserved = repo
            .bulk_mutate_activities(Vec::new(), vec![omitted_update()], Vec::new())
            .await
            .expect("bulk preserve omitted adjustment asset")
            .updated
            .into_iter()
            .next()
            .expect("bulk update result");
        assert_eq!(bulk_preserved.asset_id.as_deref(), Some("asset-aapl"));

        let updated = repo
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: None,
                id: "security-adjustment".to_string(),
                account_id: "acc-adjustment".to_string(),
                asset: Some(wealthfolio_core::activities::AssetResolutionInput::default()),
                activity_type: "ADJUSTMENT".to_string(),
                subtype: Some("CASH_SWEEP".to_string()),
                activity_date: "2024-01-15".to_string(),
                quantity: Some(None),
                unit_price: Some(None),
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Some(Decimal::new(25, 0))),
                status: None,
                needs_review: Some(false),
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("clear explicit adjustment asset patch");

        assert_eq!(updated.asset_id, None);
        assert_eq!(updated.quantity, None);
        assert_eq!(updated.unit_price, None);
        assert_eq!(updated.amount, Some(Decimal::new(25, 0)));
    }

    #[tokio::test]
    async fn final_cash_migration_updates_are_local_only() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-migration");
            insert_activity_with_subtype(
                &mut conn,
                "activity-migration",
                "acc-migration",
                "DIVIDEND",
                None,
                None,
            );
        }

        let updates = vec![ActivityFinalCashMigrationUpdate {
            id: "activity-migration".to_string(),
            amount: Some(Decimal::new(125, 0)),
            needs_review: true,
        }];
        let result = repo
            .update_activities_for_final_cash_migration(updates.clone())
            .await
            .expect("migration update");
        assert_eq!(result.changed, 1);
        assert!(result.unapplied_amount_update_ids.is_empty());

        let mut conn = get_connection(&pool).expect("conn");
        let (amount, unit_price, needs_review, metadata): (
            Option<String>,
            Option<String>,
            i32,
            Option<String>,
        ) = activities::table
            .find("activity-migration")
            .select((
                activities::amount,
                activities::unit_price,
                activities::needs_review,
                activities::metadata,
            ))
            .first(&mut conn)
            .expect("migrated activity");
        assert_eq!(amount.as_deref(), Some("125"));
        assert_eq!(unit_price.as_deref(), Some("100"));
        assert_eq!(needs_review, 1);
        let metadata: serde_json::Value =
            serde_json::from_str(metadata.as_deref().expect("breadcrumb metadata"))
                .expect("valid metadata json");
        assert_eq!(
            metadata["final_cash_migration"]["legacy_amount"],
            serde_json::json!("100"),
            "the replaced amount is preserved on the row"
        );
        assert_eq!(sync_outbox_count(&mut conn), 0);
        drop(conn);

        let result = repo
            .update_activities_for_final_cash_migration(updates)
            .await
            .expect("idempotent migration update");
        assert_eq!(result.changed, 0);
        assert!(result.unapplied_amount_update_ids.is_empty());
        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(sync_outbox_count(&mut conn), 0);
        drop(conn);

        // A review-only update (draft backfill) keeps the amount and writes
        // no breadcrumb.
        let mut conn = get_connection(&pool).expect("conn");
        insert_activity_with_subtype(
            &mut conn,
            "activity-review-only",
            "acc-migration",
            "SPLIT",
            None,
            None,
        );
        drop(conn);
        let result = repo
            .update_activities_for_final_cash_migration(vec![ActivityFinalCashMigrationUpdate {
                id: "activity-review-only".to_string(),
                amount: Some(Decimal::new(100, 0)),
                needs_review: true,
            }])
            .await
            .expect("review-only update");
        assert_eq!(result.changed, 1);
        assert!(result.unapplied_amount_update_ids.is_empty());
        let mut conn = get_connection(&pool).expect("conn");
        let (amount, metadata): (Option<String>, Option<String>) = activities::table
            .find("activity-review-only")
            .select((activities::amount, activities::metadata))
            .first(&mut conn)
            .expect("review-only activity");
        assert_eq!(amount.as_deref(), Some("100"));
        assert!(metadata.is_none(), "unchanged amount writes no breadcrumb");
    }

    #[tokio::test]
    async fn final_cash_migration_reports_amounts_it_cannot_safely_replace() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-unrecordable");
            insert_activity_with_subtype(
                &mut conn,
                "activity-unrecordable",
                "acc-unrecordable",
                "BUY",
                None,
                None,
            );
            diesel::update(activities::table.find("activity-unrecordable"))
                .set(activities::metadata.eq(serde_json::json!("opaque").to_string()))
                .execute(&mut conn)
                .expect("set non-object metadata");
        }

        let result = repo
            .update_activities_for_final_cash_migration(vec![ActivityFinalCashMigrationUpdate {
                id: "activity-unrecordable".to_string(),
                amount: Some(Decimal::new(125, 0)),
                needs_review: false,
            }])
            .await
            .expect("migration update");

        assert_eq!(result.changed, 1);
        assert_eq!(
            result.unapplied_amount_update_ids,
            vec!["activity-unrecordable"]
        );

        let mut conn = get_connection(&pool).expect("conn");
        let (amount, needs_review, metadata): (Option<String>, i32, Option<String>) =
            activities::table
                .find("activity-unrecordable")
                .select((
                    activities::amount,
                    activities::needs_review,
                    activities::metadata,
                ))
                .first(&mut conn)
                .expect("preserved activity");
        assert_eq!(amount.as_deref(), Some("100"));
        assert_eq!(needs_review, 1);
        assert_eq!(metadata.as_deref(), Some("\"opaque\""));
        assert_eq!(sync_outbox_count(&mut conn), 0);
    }

    #[tokio::test]
    async fn reviewed_financial_edits_disclose_splits_and_reject_stale_state_atomically() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "review-account");
            insert_activity_with_subtype(
                &mut conn,
                "review-activity",
                "review-account",
                "WITHDRAWAL",
                None,
                None,
            );
            insert_spending_split(&mut conn, "review-split", "review-activity");
            diesel::sql_query("INSERT INTO activity_taxonomy_assignments (id,activity_id,taxonomy_id,category_id,weight,source,created_at,updated_at) VALUES ('legacy','review-activity','spending_categories','cat_food',10000,'manual','2026-01-01','2026-01-01')").execute(&mut conn).expect("legacy hidden assignment");
        }
        let mut update: ActivityUpdate = serde_json::from_value(serde_json::json!({"id":"review-activity","accountId":"review-account","activityType":"WITHDRAWAL","activityDate":"2024-01-15T00:00:00Z","currency":"USD","amount":"125"})).expect("update");
        let effect = repo.preview_split_effect(&update).expect("pure preview");
        assert_eq!(effect.removed_splits, 1);
        assert!(effect.has_retained_category_assignment);
        let public = serde_json::to_string(&effect).expect("effect");
        assert!(!public.contains("cat_food"));
        assert!(!public.contains("125"));
        update.split_review = Some(vec![effect]);
        let before = repo.get_activity("review-activity").expect("before");
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::update(spending_activity_splits::table.find("review-split"))
                .set(spending_activity_splits::note.eq("new note with same ID"))
                .execute(&mut conn)
                .expect("concurrent split edit");
        }
        assert!(repo.update_activity(update.clone()).await.is_err());
        assert_eq!(
            repo.get_activity("review-activity")
                .expect("unchanged")
                .amount,
            before.amount
        );
        update.split_review = Some(vec![repo
            .preview_split_effect(&update)
            .expect("fresh review")]);
        repo.update_activity(update.clone())
            .await
            .expect("reviewed update");
        {
            let mut conn = get_connection(&pool).expect("conn");
            assert_eq!(
                spending_activity_splits::table
                    .count()
                    .get_result::<i64>(&mut conn)
                    .expect("splits"),
                0
            );
            assert_eq!(
                activity_taxonomy_assignments::table
                    .count()
                    .get_result::<i64>(&mut conn)
                    .expect("assignment retained"),
                1
            );
        }
        update.amount = Some(Some(Decimal::new(150, 0)));
        let empty = repo.preview_split_effect(&update).expect("no splits yet");
        assert_eq!(empty.removed_splits, 0);
        update.split_review = Some(vec![empty]);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_spending_split(&mut conn, "added-after-review", "review-activity");
        }
        assert!(repo
            .bulk_mutate_activities(Vec::new(), vec![update.clone()], Vec::new())
            .await
            .is_err());
        assert_eq!(
            repo.get_activity("review-activity")
                .expect("unchanged after bulk")
                .amount,
            Some(Decimal::new(125, 0))
        );
        update.split_review = Some(vec![repo
            .preview_split_effect(&update)
            .expect("fresh bulk review")]);
        repo.bulk_mutate_activities(Vec::new(), vec![update], Vec::new())
            .await
            .expect("reviewed bulk");
    }

    #[tokio::test]
    async fn single_and_bulk_amount_updates_clear_spending_splits() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-splits");
            insert_activity_with_subtype(
                &mut conn,
                "activity-with-splits",
                "acc-splits",
                "WITHDRAWAL",
                None,
                None,
            );
            insert_spending_split(&mut conn, "split-before-edit", "activity-with-splits");
        }

        let mut amount_update = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "activity-with-splits".to_string(),
            account_id: "acc-splits".to_string(),
            asset: None,
            activity_type: "WITHDRAWAL".to_string(),
            subtype: None,
            activity_date: "2024-01-15T00:00:00+00:00".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(125, 0))),
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        };
        repo.update_activity(amount_update.clone())
            .await
            .expect("update activity");

        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(
            spending_activity_splits::table
                .count()
                .get_result::<i64>(&mut conn)
                .expect("count splits"),
            0
        );

        insert_spending_split(&mut conn, "split-before-bulk-edit", "activity-with-splits");
        drop(conn);
        amount_update.amount = Some(Some(Decimal::new(150, 0)));
        repo.bulk_mutate_activities(Vec::new(), vec![amount_update], Vec::new())
            .await
            .expect("bulk update activity");

        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(
            spending_activity_splits::table
                .count()
                .get_result::<i64>(&mut conn)
                .expect("count splits after bulk edit"),
            0
        );
    }

    #[tokio::test]
    async fn income_report_treats_explicit_zero_as_final_for_asset_backed_income() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-income");
        insert_activity_with_subtype(
            &mut conn,
            "valid-staking",
            "acc-income",
            "INTEREST",
            None,
            Some("STAKING_REWARD"),
        );
        insert_activity_with_subtype(
            &mut conn,
            "metadata-only",
            "acc-income",
            "DIVIDEND",
            None,
            Some("STAKING_REWARD"),
        );
        insert_activity_with_subtype(
            &mut conn,
            "draft-income",
            "acc-income",
            "DIVIDEND",
            None,
            None,
        );
        insert_activity_with_subtype(
            &mut conn,
            "effective-income",
            "acc-income",
            "FEE",
            None,
            None,
        );
        insert_activity_with_subtype(
            &mut conn,
            "overridden-income",
            "acc-income",
            "DIVIDEND",
            None,
            None,
        );

        diesel::sql_query(
            "UPDATE activities SET amount = '0', quantity = '2', unit_price = '50' \
             WHERE id IN ('valid-staking', 'metadata-only')",
        )
        .execute(&mut conn)
        .expect("zero income amounts");
        diesel::update(activities::table.find("draft-income"))
            .set((
                activities::status.eq("DRAFT"),
                activities::amount.eq(Some("999".to_string())),
            ))
            .execute(&mut conn)
            .expect("draft income");
        diesel::update(activities::table.find("effective-income"))
            .set((
                activities::activity_type_override.eq(Some("DIVIDEND".to_string())),
                activities::amount.eq(Some("7".to_string())),
            ))
            .execute(&mut conn)
            .expect("set effective income");
        diesel::update(activities::table.find("overridden-income"))
            .set((
                activities::activity_type_override.eq(Some("FEE".to_string())),
                activities::amount.eq(Some("11".to_string())),
            ))
            .execute(&mut conn)
            .expect("override income out of report scope");

        let rows = repo
            .get_income_activities_data(Some(&[String::from("acc-income")]))
            .expect("income data");
        let staking_amount = rows
            .iter()
            .find(|row| row.income_type == "INTEREST")
            .map(|row| row.amount);
        let mut dividend_amounts = rows
            .iter()
            .filter(|row| row.income_type == "DIVIDEND")
            .map(|row| row.amount)
            .collect::<Vec<_>>();
        dividend_amounts.sort();

        assert_eq!(rows.len(), 3);
        assert_eq!(staking_amount, Some(Decimal::ZERO));
        assert_eq!(dividend_amounts, vec![Decimal::ZERO, Decimal::from(7)]);
        assert_eq!(
            rows.iter().map(|row| row.amount).sum::<Decimal>(),
            Decimal::from(7)
        );

        insert_activity_with_subtype(
            &mut conn,
            "missing-income",
            "acc-income",
            "DIVIDEND",
            None,
            None,
        );
        diesel::update(activities::table.find("missing-income"))
            .set(activities::amount.eq::<Option<String>>(None))
            .execute(&mut conn)
            .expect("missing final income amount");

        // A legacy row without a final amount stays in the review queue; it
        // is skipped here so one bad row cannot take down the whole report.
        let rows = repo
            .get_income_activities_data(Some(&[String::from("acc-income")]))
            .expect("a missing final amount must not fail the income report");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows.iter().map(|row| row.amount).sum::<Decimal>(),
            Decimal::from(7)
        );
    }

    /// Engine rules §5: SQL reads every override in core's shared cases as
    /// core and the engine do, in the repository's queries and the triggers.
    #[test]
    fn sql_reads_type_overrides_as_core_does() {
        use diesel::Connection;
        // The SQL list is exactly what Rust's `str::trim` strips.
        let listed: Vec<u32> = SQL_WHITESPACE
            .trim_start_matches("char(")
            .trim_end_matches(')')
            .split(',')
            .map(|code| code.trim().parse().unwrap())
            .collect();
        let rust: Vec<u32> = (0..=0x10FFFF)
            .filter_map(char::from_u32)
            .filter(|c| c.is_whitespace())
            .map(u32::from)
            .collect();
        assert_eq!(listed, rust);
        // The triggers trim that list too.
        let triggers = include_str!("../../migrations/2026-09-28-000001_projection_state/up.sql");
        assert_eq!(
            triggers.matches("trim(").count(),
            triggers.matches(&format!(", {SQL_WHITESPACE})")).count()
        );

        let cases: Vec<(String, String)> = serde_json::from_str(include_str!(
            "../../../core/src/activities/type_override_cases.json"
        ))
        .unwrap();
        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        diesel::sql_query(
            "CREATE TABLE activities (activity_type TEXT, activity_type_override TEXT)",
        )
        .execute(&mut conn)
        .unwrap();
        #[derive(QueryableByName)]
        struct Type {
            #[diesel(sql_type = Text)]
            effective: String,
        }
        for (override_, expected) in cases {
            diesel::sql_query("DELETE FROM activities")
                .execute(&mut conn)
                .unwrap();
            diesel::sql_query("INSERT INTO activities VALUES ('DIVIDEND', ?)")
                .bind::<Text, _>(&override_)
                .execute(&mut conn)
                .unwrap();
            let read = diesel::sql_query(format!(
                "SELECT {} AS effective FROM activities",
                effective_type_sql("activities")
            ))
            .get_result::<Type>(&mut conn)
            .unwrap();
            assert_eq!(read.effective, expected, "{override_:?}");
        }
    }

    #[tokio::test]
    async fn income_report_reads_a_blank_override_as_none() {
        // Engine rules §5: a blank override is none wherever the type is read.
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-income");
        insert_activity_with_subtype(&mut conn, "blank", "acc-income", "DIVIDEND", None, None);
        diesel::update(activities::table.find("blank"))
            .set((
                activities::activity_type_override.eq(Some(" ".to_string())),
                activities::amount.eq(Some("10".to_string())),
            ))
            .execute(&mut conn)
            .expect("blank override");

        let rows = repo
            .get_income_activities_data(Some(&[String::from("acc-income")]))
            .expect("income data");
        assert_eq!(
            rows.iter()
                .map(|row| (row.income_type.as_str(), row.amount))
                .collect::<Vec<_>>(),
            vec![("DIVIDEND", Decimal::from(10))]
        );
    }

    #[tokio::test]
    async fn income_report_leaves_out_a_dividend_of_capital() {
        // Engine rules R7.4: a return of capital is no income.
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-income");
        insert_activity_with_subtype(&mut conn, "plain", "acc-income", "DIVIDEND", None, None);
        insert_activity_with_subtype(
            &mut conn,
            "capital",
            "acc-income",
            "DIVIDEND",
            None,
            Some("return_of_capital"),
        );
        // Legacy labels are normalized by readers without rewriting stored rows.
        for (id, label) in [
            ("spaced", "Return of Capital"),
            ("hyphenated", "return-of-capital"),
        ] {
            insert_activity_with_subtype(
                &mut conn,
                id,
                "acc-income",
                "DIVIDEND",
                None,
                Some(label),
            );
        }
        insert_activity_with_subtype(
            &mut conn,
            "drip",
            "acc-income",
            "DIVIDEND",
            None,
            Some("DRIP"),
        );

        for (id, amount) in [("capital", "7"), ("drip", "3")] {
            diesel::update(activities::table.find(id))
                .set(activities::amount.eq(Some(amount.to_string())))
                .execute(&mut conn)
                .expect("amount");
        }

        let rows = repo
            .get_income_activities_data(Some(&[String::from("acc-income")]))
            .expect("income data");
        let mut amounts: Vec<Decimal> = rows.iter().map(|row| row.amount).collect();
        amounts.sort_unstable();
        assert_eq!(amounts, vec![Decimal::from(3), Decimal::from(100)]);
    }

    #[tokio::test]
    async fn income_report_reads_when_each_income_was_received() {
        // The income page converts each row at the rate on that day.
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-income");
        for (id, stored) in [
            ("synced", "2025-05-03T20:15:00+00:00"),
            ("legacy", "2025-05-02 10:00:00"),
        ] {
            insert_activity_with_subtype(&mut conn, id, "acc-income", "DIVIDEND", None, None);
            diesel::update(activities::table.find(id))
                .set(activities::activity_date.eq(stored))
                .execute(&mut conn)
                .expect("activity date");
        }

        let rows = repo
            .get_income_activities_data(Some(&[String::from("acc-income")]))
            .expect("income data");
        let instant = |value: &str| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        assert_eq!(
            rows.iter().map(|row| row.activity_date).collect::<Vec<_>>(),
            vec![
                instant("2025-05-02T10:00:00Z"),
                instant("2025-05-03T20:15:00Z"),
            ]
        );
    }

    #[tokio::test]
    async fn edits_store_type_overrides_as_they_read() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-override");
        // (row, override stored before the edit, override stored after it)
        let rows = [
            ("single-blank", "\u{a0}", None),
            ("single-padded", "\u{2003}INTEREST ", Some("INTEREST")),
            ("bulk-blank", "\u{a0}", None),
            ("bulk-padded", " INTEREST\t", Some("INTEREST")),
        ];
        for (id, before, _) in rows {
            insert_activity_with_subtype(&mut conn, id, "acc-override", "DIVIDEND", None, None);
            diesel::update(activities::table.find(id))
                .set(activities::activity_type_override.eq(Some(before.to_string())))
                .execute(&mut conn)
                .expect("stored override");
            insert_spending_split(&mut conn, &format!("{id}-split"), id);
        }
        let notes_edit = |id: &str| ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: id.to_string(),
            account_id: "acc-override".to_string(),
            asset: None,
            activity_type: "DIVIDEND".to_string(),
            subtype: None,
            activity_date: "2024-01-15T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: Some(Some("Edited".to_string())),
            fx_rate: None,
            metadata: None,
        };

        for id in ["single-blank", "single-padded"] {
            repo.update_activity(notes_edit(id)).await.expect("update");
        }
        repo.bulk_mutate_activities(
            Vec::new(),
            vec![notes_edit("bulk-blank"), notes_edit("bulk-padded")],
            Vec::new(),
        )
        .await
        .expect("bulk update");

        for (id, _, after) in rows {
            let stored = activities::table
                .find(id)
                .select(activities::activity_type_override)
                .first::<Option<String>>(&mut conn)
                .expect("override");
            assert_eq!(stored.as_deref(), after, "{id}");
            // The type read did not change, so the edit keeps the splits.
            let splits = spending_activity_splits::table
                .filter(spending_activity_splits::activity_id.eq(id))
                .count()
                .get_result::<i64>(&mut conn)
                .expect("count splits");
            assert_eq!(splits, 1, "{id}");
        }
    }

    /// Regression: re-linking the same (account_id, context_kind, source_system) must preserve the row `id`
    /// so that sync outbox events keep a stable subject_id across updates. Generating a new UUID
    /// on every upsert causes remote devices to receive a different subject_id and fail with a
    /// UNIQUE(account_id, context_kind, source_system) constraint error on replay.
    #[tokio::test]
    async fn relink_preserves_row_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-relink");
        insert_template(&mut conn, "tmpl-a");
        insert_template(&mut conn, "tmpl-b");

        // First link
        repo.link_account_template("acc-relink", "tmpl-a", import_type::ACTIVITY)
            .await
            .expect("first link");

        let id_after_first: String = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-relink"))
            .filter(import_account_templates::context_kind.eq(import_type::ACTIVITY))
            .select(import_account_templates::id)
            .first(&mut conn)
            .expect("row after first link");

        // Re-link to a different template for the same (account, context_kind)
        repo.link_account_template("acc-relink", "tmpl-b", import_type::ACTIVITY)
            .await
            .expect("relink");

        let id_after_relink: String = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-relink"))
            .filter(import_account_templates::context_kind.eq(import_type::ACTIVITY))
            .select(import_account_templates::id)
            .first(&mut conn)
            .expect("row after relink");

        // id must be stable — changing the linked template must not rotate the sync identity
        assert_eq!(
            id_after_first, id_after_relink,
            "row id changed on relink; sync subject_id would diverge from remote devices"
        );

        // template_id must have been updated
        let template_id_after: String = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-relink"))
            .select(import_account_templates::template_id)
            .first(&mut conn)
            .expect("template_id after relink");
        assert_eq!(template_id_after, "tmpl-b");
    }

    fn csv_import_mapping(account_id: &str, name: &str, config: &str) -> ImportMapping {
        let now = Utc::now().naive_utc();
        ImportMapping {
            account_id: account_id.to_string(),
            context_kind: import_type::ACTIVITY.to_string(),
            source_system: String::new(),
            template_id: None,
            name: name.to_string(),
            config: config.to_string(),
            created_at: now,
            updated_at: now,
        }
    }

    fn pending_outbox_ops(
        pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>,
        writer: &WriteHandle,
    ) -> Vec<(SyncEntity, String, SyncOperation)> {
        AppSyncRepository::new(pool.clone(), writer.clone())
            .list_pending_outbox(100)
            .expect("list outbox")
            .into_iter()
            .map(|event| (event.entity, event.entity_id, event.op))
            .collect()
    }

    type RemoteEvent = (
        SyncEntity,
        String,
        SyncOperation,
        String,
        String,
        i64,
        serde_json::Value,
    );

    /// A device's pending outbox as another device pulls it, in push order.
    fn outbox_as_remote_events(
        pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>,
        writer: &WriteHandle,
    ) -> Vec<RemoteEvent> {
        AppSyncRepository::new(pool.clone(), writer.clone())
            .list_pending_outbox(100)
            .expect("list outbox")
            .into_iter()
            .zip(1_i64..)
            .map(|(event, seq)| {
                (
                    event.entity,
                    event.entity_id,
                    event.op,
                    event.event_id,
                    event.client_timestamp,
                    seq,
                    serde_json::from_str(&event.payload).expect("outbox payload json"),
                )
            })
            .collect()
    }

    fn link_row_id(conn: &mut SqliteConnection, account_id: &str) -> String {
        import_account_templates::table
            .filter(import_account_templates::account_id.eq(account_id))
            .filter(import_account_templates::context_kind.eq(import_type::ACTIVITY))
            .select(import_account_templates::id)
            .first(conn)
            .expect("link row")
    }

    /// The account-local template must travel with its link: the link's template_id is a
    /// foreign key, so a link that arrives without its template fails on the other device.
    #[tokio::test]
    async fn save_import_mapping_syncs_template_before_link() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer.clone());
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-map");

        repo.save_import_mapping(&csv_import_mapping(
            "acc-map",
            "Broker CSV",
            r#"{"fieldMappings":{"date":"Trade Date"}}"#,
        ))
        .await
        .expect("save mapping");

        let link_id = link_row_id(&mut conn, "acc-map");
        assert_eq!(
            pending_outbox_ops(&pool, &writer),
            vec![
                (
                    SyncEntity::ImportTemplate,
                    "acct_acc-map".to_string(),
                    SyncOperation::Create
                ),
                (
                    SyncEntity::ActivityImportProfile,
                    link_id,
                    SyncOperation::Update
                ),
            ]
        );
    }

    #[tokio::test]
    async fn saved_import_mapping_arrives_on_another_device() {
        let (pool_a, writer_a, _dir_a) = setup_db();
        let repo_a = ActivityRepository::new(pool_a.clone(), writer_a.clone());
        insert_account(&mut get_connection(&pool_a).expect("conn"), "acc-map");
        repo_a
            .save_import_mapping(&csv_import_mapping(
                "acc-map",
                "Broker CSV",
                r#"{"fieldMappings":{"date":"Trade Date"}}"#,
            ))
            .await
            .expect("save mapping");

        let events = outbox_as_remote_events(&pool_a, &writer_a);

        // A pull page applies as one batch.
        let (pool_b, writer_b, _dir_b) = setup_db();
        insert_account(&mut get_connection(&pool_b).expect("conn"), "acc-map");
        let applied = AppSyncRepository::new(pool_b.clone(), writer_b.clone())
            .apply_remote_events_lww_batch(events.clone())
            .await
            .expect("apply batch");
        assert_eq!(applied, 2);

        // When a batch fails, events apply one at a time in pull order, with foreign keys
        // checked per event, so the template has to come before the link.
        let (pool_c, writer_c, _dir_c) = setup_db();
        insert_account(&mut get_connection(&pool_c).expect("conn"), "acc-map");
        let sync_c = AppSyncRepository::new(pool_c.clone(), writer_c.clone());
        for (entity, entity_id, op, event_id, client_timestamp, seq, payload) in events {
            let applied = sync_c
                .apply_remote_event_lww(
                    entity,
                    entity_id,
                    op,
                    event_id,
                    client_timestamp,
                    seq,
                    payload,
                )
                .await
                .expect("apply event");
            assert!(applied);
        }

        for (pool, writer) in [(pool_b, writer_b), (pool_c, writer_c)] {
            let mapping = ActivityRepository::new(pool, writer)
                .get_import_mapping("acc-map", import_type::ACTIVITY)
                .expect("read mapping")
                .expect("mapping arrived");
            assert_eq!(mapping.template_id.as_deref(), Some("acct_acc-map"));
            assert_eq!(mapping.name, "Broker CSV");
            assert_eq!(mapping.config, r#"{"fieldMappings":{"date":"Trade Date"}}"#);
        }
    }

    /// Editing a mapping must update the same template row. A delete plus re-create would be
    /// rejected on other devices, which ignore writes to an entity they saw deleted.
    #[tokio::test]
    async fn updating_import_mapping_keeps_template_id() {
        let (pool_a, writer_a, _dir_a) = setup_db();
        let repo_a = ActivityRepository::new(pool_a.clone(), writer_a.clone());
        let mut conn = get_connection(&pool_a).expect("conn");
        insert_account(&mut conn, "acc-map");
        insert_template(&mut conn, "tmpl-shared");

        repo_a
            .save_import_mapping(&csv_import_mapping("acc-map", "First", r#"{"v":1}"#))
            .await
            .expect("first save");
        repo_a
            .save_import_mapping(&csv_import_mapping("acc-map", "Second", r#"{"v":2}"#))
            .await
            .expect("second save");
        // Pointing the account at a shared template and saving again reuses the
        // account-local template instead of creating another one.
        repo_a
            .link_account_template("acc-map", "tmpl-shared", import_type::ACTIVITY)
            .await
            .expect("link shared template");
        repo_a
            .save_import_mapping(&csv_import_mapping("acc-map", "Third", r#"{"v":3}"#))
            .await
            .expect("third save");

        let link_id = link_row_id(&mut conn, "acc-map");
        let template = |op| (SyncEntity::ImportTemplate, "acct_acc-map".to_string(), op);
        let link = || {
            (
                SyncEntity::ActivityImportProfile,
                link_id.clone(),
                SyncOperation::Update,
            )
        };
        assert_eq!(
            pending_outbox_ops(&pool_a, &writer_a),
            vec![
                template(SyncOperation::Create),
                link(),
                template(SyncOperation::Update),
                link(),
                link(),
                template(SyncOperation::Update),
                link(),
            ]
        );
        let account_templates: i64 = import_templates::table
            .filter(import_templates::id.like("acct_acc-map%"))
            .count()
            .get_result(&mut conn)
            .expect("count account templates");
        assert_eq!(account_templates, 1);

        let (pool_b, writer_b, _dir_b) = setup_db();
        let mut conn_b = get_connection(&pool_b).expect("conn");
        insert_account(&mut conn_b, "acc-map");
        insert_template(&mut conn_b, "tmpl-shared");
        AppSyncRepository::new(pool_b.clone(), writer_b.clone())
            .apply_remote_events_lww_batch(outbox_as_remote_events(&pool_a, &writer_a))
            .await
            .expect("apply batch");

        let mapping = ActivityRepository::new(pool_b.clone(), writer_b)
            .get_import_mapping("acc-map", import_type::ACTIVITY)
            .expect("read mapping")
            .expect("mapping arrived");
        assert_eq!(mapping.template_id.as_deref(), Some("acct_acc-map"));
        assert_eq!(mapping.name, "Third");
        assert_eq!(mapping.config, r#"{"v":3}"#);
    }

    #[tokio::test]
    async fn linking_sourced_transfer_legs_preserves_identity_through_broker_refresh() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "checking");
        insert_account(&mut conn, "card");
        let rows: Vec<_> = [
            (
                "checking-leg",
                "checking",
                "TRANSFER_OUT",
                "2026-01-18",
                "TRN-test-1",
            ),
            (
                "card-leg",
                "card",
                "TRANSFER_IN",
                "2026-01-15",
                "TRN-test-2",
            ),
        ]
        .into_iter()
        .map(|(id, account, kind, date, record)| ActivityUpsert {
            id: id.into(),
            account_id: account.into(),
            asset_id: None,
            activity_type: kind.into(),
            subtype: None,
            activity_date: format!("{date}T00:00:00Z"),
            quantity: None,
            unit_price: None,
            currency: "USD".into(),
            fee: None,
            tax: None,
            amount: Some(Decimal::new(10000, 2)),
            status: None,
            notes: Some(format!("Payment · {record}")),
            fx_rate: None,
            metadata: Some(r#"{"flow":{"is_external":true}}"#.into()),
            needs_review: None,
            source_system: Some("SIMPLEFIN".into()),
            source_record_id: Some(record.into()),
            source_group_id: None,
            idempotency_key: Some(format!("key-{record}")),
            import_run_id: None,
        })
        .collect();
        assert_eq!(repo.bulk_upsert(rows.clone()).await.unwrap().created, 2);
        let before = repo.get_activities().unwrap();
        repo.link_transfer_activities("checking-leg".into(), "card-leg".into())
            .await
            .unwrap();
        // Linking the same pair again repairs metadata without merging records.
        repo.link_transfer_activities("card-leg".into(), "checking-leg".into())
            .await
            .unwrap();
        let linked = repo.get_activities().unwrap();
        assert_eq!(linked.len(), 2);
        assert!(linked[0].source_group_id.is_some());
        assert_eq!(linked[0].source_group_id, linked[1].source_group_id);
        for after in &linked {
            let original = before.iter().find(|row| row.id == after.id).unwrap();
            assert_eq!(after.activity_date, original.activity_date);
            assert_eq!(after.notes, original.notes);
            assert_eq!(after.source_system, original.source_system);
            assert_eq!(after.source_record_id, original.source_record_id);
            assert_eq!(after.idempotency_key, original.idempotency_key);
            assert!(after.is_user_modified);
        }
        // A subsequent provider refresh must respect the user's link even
        // if the provider still calls the outgoing record a withdrawal.
        let mut refreshed = rows;
        for row in &mut refreshed {
            row.id = format!("refreshed-{}", row.id);
            row.idempotency_key = Some(format!("refreshed-{}", row.id));
            row.notes = Some("Provider refresh".into());
        }
        refreshed[0].activity_type = "WITHDRAWAL".into();
        let result = repo.bulk_upsert(refreshed).await.unwrap();
        assert_eq!(result.skipped, 2);
        assert_eq!(result.upserted, 0);
        let after = repo.get_activities().unwrap();
        assert_eq!(
            serde_json::to_value(after).unwrap(),
            serde_json::to_value(linked).unwrap()
        );
    }

    #[tokio::test]
    async fn link_transfer_activities_marks_user_modified_and_allows_same_account_cash_fx() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_transfer_activity(
            &mut conn,
            "transfer-out",
            "acc-a",
            "TRANSFER_OUT",
            None,
            Some(r#"{"source":{"id":"manual"}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "transfer-in",
            "acc-b",
            "TRANSFER_IN",
            None,
            Some(r#"{"flow":{"is_external":true}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "same-account-in",
            "acc-a",
            "TRANSFER_IN",
            None,
            None,
        );
        insert_transfer_activity_with_currency(
            &mut conn,
            "same-account-fx-out",
            "acc-a",
            "TRANSFER_OUT",
            None,
            Some(r#"{"flow":{"is_external":true}}"#),
            "USD",
        );
        insert_transfer_activity_with_currency(
            &mut conn,
            "same-account-fx-in",
            "acc-a",
            "TRANSFER_IN",
            None,
            Some(r#"{"flow":{"is_external":true}}"#),
            "CAD",
        );

        let same_account = repo
            .link_transfer_activities("same-account-in".to_string(), "transfer-out".to_string())
            .await;
        assert!(same_account.is_err());
        let same_account_group: Option<String> = activities::table
            .filter(activities::id.eq("same-account-in"))
            .select(activities::source_group_id)
            .first(&mut conn)
            .expect("same-account-in group");
        assert_eq!(same_account_group, None);

        let (same_account_fx_in, same_account_fx_out) = repo
            .link_transfer_activities(
                "same-account-fx-in".to_string(),
                "same-account-fx-out".to_string(),
            )
            .await
            .expect("same-account cash FX link should succeed");
        assert_eq!(same_account_fx_in.account_id, "acc-a");
        assert_eq!(same_account_fx_out.account_id, "acc-a");
        assert_eq!(
            same_account_fx_in.source_group_id,
            same_account_fx_out.source_group_id
        );
        assert_eq!(
            same_account_fx_in.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(false)
        );
        assert_eq!(activity_user_modified(&mut conn, "same-account-fx-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "same-account-fx-out"), 1);

        let (transfer_in, transfer_out) = repo
            .link_transfer_activities("transfer-in".to_string(), "transfer-out".to_string())
            .await
            .expect("link should succeed");

        assert!(transfer_in.is_user_modified);
        assert!(transfer_out.is_user_modified);
        assert!(transfer_in.source_group_id.is_some());
        assert_eq!(transfer_in.source_group_id, transfer_out.source_group_id);
        assert_eq!(
            transfer_in.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(false)
        );
        assert_eq!(
            transfer_out
                .metadata
                .as_ref()
                .and_then(|m| m.get("source"))
                .and_then(|source| source.get("id"))
                .and_then(|value| value.as_str()),
            Some("manual"),
            "link should preserve unrelated metadata"
        );
        assert_eq!(activity_user_modified(&mut conn, "transfer-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "transfer-out"), 1);
        assert_eq!(sync_outbox_count(&mut conn), 4);
    }

    #[tokio::test]
    async fn link_transfer_activities_repairs_orphan_source_group() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_transfer_activity(
            &mut conn,
            "orphan-in",
            "acc-a",
            "TRANSFER_IN",
            Some("orphan-group"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "transfer-out",
            "acc-b",
            "TRANSFER_OUT",
            None,
            None,
        );

        let (transfer_in, transfer_out) = repo
            .link_transfer_activities("orphan-in".to_string(), "transfer-out".to_string())
            .await
            .expect("orphaned transfer should be repairable");

        assert_eq!(transfer_in.id, "orphan-in");
        assert_eq!(transfer_out.id, "transfer-out");
        assert_ne!(transfer_in.source_group_id.as_deref(), Some("orphan-group"));
        assert!(transfer_in.source_group_id.is_some());
        assert_eq!(transfer_in.source_group_id, transfer_out.source_group_id);
        assert_eq!(
            transfer_in.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(false)
        );
    }

    #[tokio::test]
    async fn mutate_and_link_transfer_rolls_back_the_created_leg_when_linking_fails() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_account(&mut conn, "acc-c");
        insert_transfer_activity(
            &mut conn,
            "out",
            "acc-a",
            "TRANSFER_OUT",
            Some("group-1"),
            None,
        );
        insert_transfer_activity(
            &mut conn,
            "in",
            "acc-b",
            "TRANSFER_IN",
            Some("group-1"),
            None,
        );

        let new_leg = NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-c".to_string(),
            asset: None,
            activity_type: "TRANSFER_IN".to_string(),
            subtype: None,
            activity_date: "2024-01-15T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Decimal::new(100, 0)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        };
        let result = repo
            .mutate_and_link_transfer(vec![new_leg], Vec::new(), "out".to_string(), None)
            .await;

        assert!(result.is_err(), "the source is already linked");
        let in_acc_c: i64 = activities::table
            .filter(activities::account_id.eq("acc-c"))
            .count()
            .get_result(&mut conn)
            .expect("count");
        assert_eq!(
            in_acc_c, 0,
            "the new leg must roll back with the failed link"
        );
    }

    #[tokio::test]
    async fn mutate_and_link_transfer_drops_spending_and_income_categories_only() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_transfer_activity(&mut conn, "out", "acc-a", "TRANSFER_OUT", None, None);
        insert_transfer_activity(&mut conn, "in", "acc-b", "TRANSFER_IN", None, None);
        for (id, activity_id, taxonomy_id, category_id) in [
            ("spending", "out", "spending_categories", "cat_food"),
            ("savings", "out", "savings_categories", "cat_savings"),
            ("income", "in", "income_sources", "cat_income_employment"),
        ] {
            diesel::sql_query(format!(
                "INSERT INTO activity_taxonomy_assignments (id,activity_id,taxonomy_id,category_id,weight,source,created_at,updated_at) VALUES ('{id}','{activity_id}','{taxonomy_id}','{category_id}',10000,'manual','2026-01-01','2026-01-01')"
            ))
            .execute(&mut conn)
            .expect("assignment");
        }

        repo.mutate_and_link_transfer(
            Vec::new(),
            Vec::new(),
            "out".to_string(),
            Some("in".to_string()),
        )
        .await
        .expect("link");

        let remaining: Vec<String> = activity_taxonomy_assignments::table
            .select(activity_taxonomy_assignments::id)
            .load(&mut conn)
            .expect("assignments");
        assert_eq!(remaining, vec!["savings".to_string()]);
    }

    fn insert_payee_link(
        conn: &mut SqliteConnection,
        activity_id: &str,
        imported_name: Option<&str>,
    ) {
        diesel::insert_into(spending_activity_payees::table)
            .values((
                spending_activity_payees::activity_id.eq(activity_id),
                spending_activity_payees::payee_id.eq("payee-cafe"),
                spending_activity_payees::imported_name.eq(imported_name),
                spending_activity_payees::source.eq("manual"),
                spending_activity_payees::subscription_id.eq("sub-cafe"),
                spending_activity_payees::created_at.eq("2026-01-01T00:00:00Z"),
                spending_activity_payees::updated_at.eq("2026-01-01T00:00:00Z"),
            ))
            .execute(conn)
            .expect("insert payee link");
    }

    /// (payee_id, subscription_id, imported_name)
    type PayeeLink = (Option<String>, Option<String>, Option<String>);

    /// The payee and recurring payment of each activity, with the name its
    /// source gave.
    fn payee_links(conn: &mut SqliteConnection) -> HashMap<String, PayeeLink> {
        spending_activity_payees::table
            .select((
                spending_activity_payees::activity_id,
                spending_activity_payees::payee_id,
                spending_activity_payees::subscription_id,
                spending_activity_payees::imported_name,
            ))
            .load::<(String, Option<String>, Option<String>, Option<String>)>(conn)
            .expect("payee links")
            .into_iter()
            .map(|(id, payee, subscription, name)| (id, (payee, subscription, name)))
            .collect()
    }

    fn type_update(id: &str, account_id: &str, activity_type: &str) -> ActivityUpdate {
        ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset: None,
            activity_type: activity_type.to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(100, 0))),
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: None,
        }
    }

    /// Linking two legs as a transfer between the user's accounts, by matching
    /// a transaction with its other leg or by linking two transfers, drops
    /// both legs' payee and recurring payment in the same write. The name the
    /// source gave stays; a link that held nothing else goes. A transaction
    /// edited into an unpaired transfer still counts as spending or income,
    /// so it keeps them.
    #[tokio::test]
    async fn linked_transfer_legs_drop_their_payee_and_recurring_payment() {
        for path in ["single", "bulk", "match", "link"] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-a");
            insert_account(&mut conn, "acc-b");
            let (out_type, in_type) = match path {
                "link" => ("TRANSFER_OUT", "TRANSFER_IN"),
                _ => ("WITHDRAWAL", "DEPOSIT"),
            };
            insert_transfer_activity(&mut conn, "out", "acc-a", out_type, None, None);
            insert_transfer_activity(&mut conn, "in", "acc-b", in_type, None, None);
            insert_payee_link(&mut conn, "out", Some("CAFE 3021"));
            insert_payee_link(&mut conn, "in", None);

            let updates = vec![
                type_update("out", "acc-a", "TRANSFER_OUT"),
                type_update("in", "acc-b", "TRANSFER_IN"),
            ];
            match path {
                "single" => {
                    for update in updates {
                        repo.update_activity(update).await.expect("update");
                    }
                }
                "bulk" => {
                    repo.bulk_mutate_activities(Vec::new(), updates, Vec::new())
                        .await
                        .expect("bulk update");
                }
                "match" => {
                    repo.mutate_and_link_transfer(
                        Vec::new(),
                        updates,
                        "out".to_string(),
                        Some("in".to_string()),
                    )
                    .await
                    .expect("match");
                }
                _ => {
                    repo.link_transfer_activities("out".to_string(), "in".to_string())
                        .await
                        .expect("link");
                }
            }

            let links = payee_links(&mut conn);
            let kept = || {
                Some((
                    Some("payee-cafe".to_string()),
                    Some("sub-cafe".to_string()),
                    None,
                ))
            };
            if matches!(path, "single" | "bulk") {
                let with_name =
                    kept().map(|(payee, sub, _)| (payee, sub, Some("CAFE 3021".into())));
                assert_eq!(links.get("out").cloned(), with_name, "{path}");
                assert_eq!(links.get("in").cloned(), kept(), "{path}");
            } else {
                assert_eq!(
                    links.get("out"),
                    Some(&(None, None, Some("CAFE 3021".to_string()))),
                    "{path}"
                );
                assert_eq!(links.get("in"), None, "{path}");
            }
        }
    }

    /// Linking legs as a transfer pauses an active recurring payment that a
    /// leg paid, so it stops counting and being late. One already cancelled,
    /// and one whose payment is not linked, keep their status, as does one
    /// whose leg is only edited into an unpaired transfer.
    #[tokio::test]
    async fn linking_a_transfer_pauses_the_recurring_payment_its_leg_paid() {
        use crate::schema::spending_subscriptions;
        for path in ["single", "bulk", "match", "link"] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-a");
            insert_account(&mut conn, "acc-b");
            let (out_type, in_type) = match path {
                "link" => ("TRANSFER_OUT", "TRANSFER_IN"),
                _ => ("WITHDRAWAL", "DEPOSIT"),
            };
            insert_transfer_activity(&mut conn, "out", "acc-a", out_type, None, None);
            insert_transfer_activity(&mut conn, "in", "acc-b", in_type, None, None);
            insert_transfer_activity(&mut conn, "gym", "acc-a", "WITHDRAWAL", None, None);
            for (id, status) in [
                ("sub-cafe", "active"),
                ("sub-old", "cancelled"),
                ("sub-gym", "active"),
            ] {
                diesel::sql_query(format!(
                    "INSERT INTO spending_subscriptions (id,payee_id,direction,currency,cadence,anchor_date,expected_amount,status,created_at,updated_at) VALUES ('{id}','payee-cafe','outflow','USD','monthly','2024-01-15','100','{status}','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')"
                ))
                .execute(&mut conn)
                .expect("subscription");
            }
            insert_payee_link(&mut conn, "out", None);
            for (activity_id, subscription_id) in [("in", "sub-old"), ("gym", "sub-gym")] {
                diesel::sql_query(format!(
                    "INSERT INTO spending_activity_payees (activity_id,payee_id,source,subscription_id,created_at,updated_at) VALUES ('{activity_id}','payee-cafe','manual','{subscription_id}','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')"
                ))
                .execute(&mut conn)
                .expect("payee link");
            }

            let updates = vec![
                type_update("out", "acc-a", "TRANSFER_OUT"),
                type_update("in", "acc-b", "TRANSFER_IN"),
            ];
            match path {
                "single" => {
                    for update in updates {
                        repo.update_activity(update).await.expect("update");
                    }
                }
                "bulk" => {
                    repo.bulk_mutate_activities(Vec::new(), updates, Vec::new())
                        .await
                        .expect("bulk update");
                }
                "match" => {
                    repo.mutate_and_link_transfer(
                        Vec::new(),
                        updates,
                        "out".to_string(),
                        Some("in".to_string()),
                    )
                    .await
                    .expect("match");
                }
                _ => {
                    repo.link_transfer_activities("out".to_string(), "in".to_string())
                        .await
                        .expect("link");
                }
            }

            let statuses: HashMap<String, String> = spending_subscriptions::table
                .select((spending_subscriptions::id, spending_subscriptions::status))
                .load::<(String, String)>(&mut conn)
                .expect("subscriptions")
                .into_iter()
                .collect();
            let cafe = if matches!(path, "single" | "bulk") {
                "active"
            } else {
                "paused"
            };
            assert_eq!(statuses["sub-cafe"], cafe, "{path}");
            assert_eq!(statuses["sub-old"], "cancelled", "{path}");
            assert_eq!(statuses["sub-gym"], "active", "{path}");
        }
    }

    #[tokio::test]
    async fn link_transfer_activities_repairs_a_pair_already_linked_to_each_other() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_account(&mut conn, "acc-c");
        insert_transfer_activity(
            &mut conn,
            "pair-out",
            "acc-a",
            "TRANSFER_OUT",
            Some("pair-group"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "pair-in",
            "acc-b",
            "TRANSFER_IN",
            Some("pair-group"),
            Some(r#"{"flow":{"is_external":true}}"#),
        );
        insert_transfer_activity(&mut conn, "other-in", "acc-c", "TRANSFER_IN", None, None);

        let (transfer_in, transfer_out) = repo
            .link_transfer_activities("pair-out".to_string(), "pair-in".to_string())
            .await
            .expect("re-linking a linked pair should repair it");

        assert_eq!(transfer_in.id, "pair-in");
        assert_eq!(transfer_out.id, "pair-out");
        assert_eq!(transfer_in.source_group_id.as_deref(), Some("pair-group"));
        assert_eq!(transfer_out.source_group_id.as_deref(), Some("pair-group"));
        assert_eq!(
            transfer_in.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(false)
        );
        assert_eq!(activity_user_modified(&mut conn, "pair-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "pair-out"), 1);

        let error = repo
            .link_transfer_activities("pair-out".to_string(), "other-in".to_string())
            .await
            .expect_err("a leg linked to another transfer cannot be linked again");
        assert!(
            error
                .to_string()
                .contains("already linked to another transfer"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn link_transfer_activities_does_not_merge_pairs_whose_groups_differ_by_whitespace() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        let internal = Some(r#"{"flow":{"is_external":false}}"#);
        insert_transfer_activity(
            &mut conn,
            "out-1",
            "acc-a",
            "TRANSFER_OUT",
            Some("g"),
            internal,
        );
        insert_transfer_activity(
            &mut conn,
            "in-1",
            "acc-b",
            "TRANSFER_IN",
            Some("g"),
            internal,
        );
        insert_transfer_activity(
            &mut conn,
            "out-2",
            "acc-a",
            "TRANSFER_OUT",
            Some(" g "),
            internal,
        );
        insert_transfer_activity(
            &mut conn,
            "in-2",
            "acc-b",
            "TRANSFER_IN",
            Some(" g "),
            internal,
        );

        let error = repo
            .link_transfer_activities("in-1".to_string(), "out-2".to_string())
            .await
            .expect_err("legs of two different pairs are not linked to each other");
        assert!(
            error
                .to_string()
                .contains("already linked to another transfer"),
            "{error}"
        );
        for (id, group) in [
            ("out-1", "g"),
            ("in-1", "g"),
            ("out-2", " g "),
            ("in-2", " g "),
        ] {
            let stored: Option<String> = activities::table
                .filter(activities::id.eq(id))
                .select(activities::source_group_id)
                .first(&mut conn)
                .expect("stored source group");
            assert_eq!(stored.as_deref(), Some(group), "{id}");
        }
    }

    #[tokio::test]
    async fn update_external_transfer_clears_invalid_source_group() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_transfer_activity(
            &mut conn,
            "orphan-in",
            "acc-a",
            "TRANSFER_IN",
            Some("orphan-group"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );

        let updated = repo
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: None,
                id: "orphan-in".to_string(),
                account_id: "acc-a".to_string(),
                asset: None,
                activity_type: "TRANSFER_IN".to_string(),
                subtype: None,
                activity_date: "2024-01-15T00:00:00Z".to_string(),
                quantity: Some(None),
                unit_price: Some(None),
                currency: "USD".to_string(),
                fee: Some(None),
                tax: None,
                amount: Some(Some(Decimal::new(100, 0))),
                status: Some(ActivityStatus::Posted),
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: Some(r#"{"flow":{"is_external":true}}"#.to_string()),
            })
            .await
            .expect("external transfer update should succeed");

        assert_eq!(updated.source_group_id, None);
        assert_eq!(
            updated.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(true)
        );
        let stored_group: Option<String> = activities::table
            .filter(activities::id.eq("orphan-in"))
            .select(activities::source_group_id)
            .first(&mut conn)
            .expect("stored source group");
        assert_eq!(stored_group, None);
    }

    /// A card payment changed back to a refund/credit leaves its transfer
    /// group behind, as a deposit does (#2740).
    #[tokio::test]
    async fn transfer_in_reclassified_as_credit_clears_source_group() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_transfer_activity(
            &mut conn,
            "orphan-in",
            "acc-a",
            "TRANSFER_IN",
            Some("orphan-group"),
            Some(r#"{"flow":{"is_external":true}}"#),
        );

        let updated = repo
            .update_activity(ActivityUpdate {
                description: None,
                unlink_transfer_pair_id: None,
                retype: false,
                unlink_transfer_group_id: None,
                split_review: None,
                id: "orphan-in".to_string(),
                account_id: "acc-a".to_string(),
                asset: None,
                activity_type: "CREDIT".to_string(),
                subtype: None,
                activity_date: "2024-01-15T00:00:00Z".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: None,
                status: None,
                needs_review: None,
                notes: None,
                fx_rate: None,
                metadata: None,
            })
            .await
            .expect("transfer in becomes a credit");

        assert_eq!(updated.activity_type, "CREDIT");
        assert_eq!(updated.source_group_id, None);
    }

    #[tokio::test]
    async fn card_credit_and_bank_withdrawal_convert_into_a_linked_payment() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "card");
        insert_account(&mut conn, "bank");
        insert_transfer_activity(&mut conn, "card-credit", "card", "CREDIT", None, None);
        insert_transfer_activity(&mut conn, "bank-out", "bank", "WITHDRAWAL", None, None);
        let internal = Some(r#"{"flow":{"is_external":false}}"#.to_string());
        let retype = |id: &str, account_id: &str, activity_type: &str| ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset: None,
            activity_type: activity_type.to_string(),
            subtype: Some(String::new()),
            activity_date: "2024-01-15T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: None,
            fx_rate: None,
            metadata: internal.clone(),
        };

        let (transfer_in, transfer_out) = repo
            .mutate_and_link_transfer(
                Vec::new(),
                vec![
                    retype("card-credit", "card", ACTIVITY_TYPE_TRANSFER_IN),
                    retype("bank-out", "bank", ACTIVITY_TYPE_TRANSFER_OUT),
                ],
                "card-credit".to_string(),
                Some("bank-out".to_string()),
            )
            .await
            .expect("a card credit pairs as the card's payment");

        assert_eq!(transfer_in.id, "card-credit");
        assert_eq!(transfer_in.effective_type(), ACTIVITY_TYPE_TRANSFER_IN);
        assert_eq!(transfer_out.id, "bank-out");
        assert_eq!(transfer_out.effective_type(), ACTIVITY_TYPE_TRANSFER_OUT);
        assert!(transfer_in.source_group_id.is_some());
        assert_eq!(transfer_in.source_group_id, transfer_out.source_group_id);
    }

    /// #2740: a synced card credit the user changed to the card's payment stays
    /// a payment when the provider sends the same record again as a credit.
    #[tokio::test]
    async fn resync_keeps_a_synced_card_credit_the_user_made_a_payment() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "card");
        drop(conn);

        let synced = |id: &str, notes: &str| ActivityUpsert {
            id: id.into(),
            account_id: "card".into(),
            asset_id: None,
            activity_type: "CREDIT".into(),
            subtype: None,
            activity_date: "2026-01-15T00:00:00Z".into(),
            quantity: None,
            unit_price: None,
            currency: "USD".into(),
            fee: None,
            tax: None,
            amount: Some(Decimal::new(45000, 2)),
            status: None,
            notes: Some(notes.into()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SIMPLEFIN".into()),
            source_record_id: Some("card-txn-1".into()),
            source_group_id: None,
            idempotency_key: Some(format!("key-{id}")),
            import_run_id: None,
        };
        assert_eq!(
            repo.bulk_upsert(vec![synced("card-credit", "PAYMENT - THANK YOU")])
                .await
                .expect("first sync")
                .created,
            1
        );

        repo.update_activity(ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: "card-credit".to_string(),
            account_id: "card".to_string(),
            asset: None,
            activity_type: ACTIVITY_TYPE_TRANSFER_IN.to_string(),
            subtype: Some(String::new()),
            activity_date: "2026-01-15T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            needs_review: None,
            notes: Some(Some("PAYMENT - THANK YOU".to_string())),
            fx_rate: None,
            metadata: Some(r#"{"flow":{"is_external":true}}"#.to_string()),
        })
        .await
        .expect("user changes the credit to a payment");

        // The provider re-sends the record under the same id, then under a new
        // id and key (matched by its source identity).
        for refresh in [
            synced("card-credit", "Provider refresh"),
            synced("card-credit-reissued", "Provider refresh"),
        ] {
            let result = repo.bulk_upsert(vec![refresh]).await.expect("re-sync");
            assert_eq!(result.skipped, 1, "{result:?}");
            assert_eq!(result.created, 0, "{result:?}");
        }

        let activities = repo.get_activities().expect("activities");
        assert_eq!(activities.len(), 1);
        let payment = &activities[0];
        assert_eq!(payment.id, "card-credit");
        assert_eq!(payment.effective_type(), ACTIVITY_TYPE_TRANSFER_IN);
        assert_eq!(payment.notes.as_deref(), Some("PAYMENT - THANK YOU"));
        assert!(payment.is_user_modified);
    }

    #[tokio::test]
    async fn link_transfer_activities_rejects_security_asset_or_quantity_mismatch() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");

        let insert_asset = |conn: &mut SqliteConnection, id: &str| {
            diesel::insert_into(assets::table)
                .values((
                    assets::id.eq(id.to_string()),
                    assets::kind.eq("INVESTMENT".to_string()),
                    assets::is_active.eq(1),
                    assets::quote_mode.eq("MANUAL".to_string()),
                    assets::quote_ccy.eq("USD".to_string()),
                    assets::created_at.eq("2024-01-15T00:00:00+00:00".to_string()),
                    assets::updated_at.eq("2024-01-15T00:00:00+00:00".to_string()),
                ))
                .execute(conn)
                .expect("insert asset");
        };
        insert_asset(&mut conn, "SEC:AAPL:XNAS");
        insert_asset(&mut conn, "SEC:MSFT:XNAS");

        let set_security_fields =
            |conn: &mut SqliteConnection, id: &str, asset_id: &str, quantity: &str| {
                diesel::update(activities::table.find(id))
                    .set((
                        activities::asset_id.eq(Some(asset_id.to_string())),
                        activities::quantity.eq(Some(quantity.to_string())),
                        activities::unit_price.eq(Some("100".to_string())),
                        activities::amount.eq(None::<String>),
                    ))
                    .execute(conn)
                    .expect("set security transfer fields");
            };

        insert_transfer_activity(&mut conn, "asset-out", "acc-a", "TRANSFER_OUT", None, None);
        insert_transfer_activity(&mut conn, "asset-in", "acc-b", "TRANSFER_IN", None, None);
        set_security_fields(&mut conn, "asset-out", "SEC:AAPL:XNAS", "10");
        set_security_fields(&mut conn, "asset-in", "SEC:MSFT:XNAS", "10");

        let asset_mismatch = repo
            .link_transfer_activities("asset-in".to_string(), "asset-out".to_string())
            .await;
        assert!(asset_mismatch.is_err());

        insert_transfer_activity(
            &mut conn,
            "quantity-out",
            "acc-a",
            "TRANSFER_OUT",
            None,
            None,
        );
        insert_transfer_activity(&mut conn, "quantity-in", "acc-b", "TRANSFER_IN", None, None);
        set_security_fields(&mut conn, "quantity-out", "SEC:AAPL:XNAS", "10");
        set_security_fields(&mut conn, "quantity-in", "SEC:AAPL:XNAS", "9");

        let quantity_mismatch = repo
            .link_transfer_activities("quantity-in".to_string(), "quantity-out".to_string())
            .await;
        assert!(quantity_mismatch.is_err());

        let groups: Vec<Option<String>> = activities::table
            .filter(activities::id.eq_any(["asset-out", "asset-in", "quantity-out", "quantity-in"]))
            .select(activities::source_group_id)
            .load(&mut conn)
            .expect("load source groups");
        assert!(groups.iter().all(Option::is_none));
    }

    #[tokio::test]
    async fn link_and_unlink_transfer_activities_use_effective_activity_type() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_transfer_activity(&mut conn, "override-out", "acc-a", "FEE", None, None);
        diesel::update(activities::table.find("override-out"))
            .set(activities::activity_type_override.eq(Some("TRANSFER_OUT".to_string())))
            .execute(&mut conn)
            .expect("set transfer override");
        insert_transfer_activity(&mut conn, "override-in", "acc-b", "TRANSFER_IN", None, None);

        let (transfer_in, transfer_out) = repo
            .link_transfer_activities("override-out".to_string(), "override-in".to_string())
            .await
            .expect("link effective transfer pair");

        assert_eq!(transfer_in.id, "override-in");
        assert_eq!(transfer_out.id, "override-out");
        assert_eq!(
            transfer_out.activity_type_override.as_deref(),
            Some("TRANSFER_OUT")
        );
        assert!(transfer_in.source_group_id.is_some());
        assert_eq!(transfer_in.source_group_id, transfer_out.source_group_id);

        let (unlinked_in, unlinked_out) = repo
            .unlink_transfer_activities("override-out".to_string(), "override-in".to_string())
            .await
            .expect("unlink effective transfer pair");

        assert_eq!(unlinked_in.id, "override-in");
        assert_eq!(unlinked_out.id, "override-out");
        assert!(unlinked_in.source_group_id.is_none());
        assert!(unlinked_out.source_group_id.is_none());
    }

    #[tokio::test]
    async fn mixed_broker_manual_transfer_link_is_local_only() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_broker_account_and_import_run(&mut conn);
        insert_account(&mut conn, "manual-transfer-account");
        insert_broker_activity(
            &mut conn,
            BrokerActivitySeed {
                id: "broker-transfer-in",
                activity_type: "TRANSFER_IN",
                activity_type_override: None,
                source_system: "SNAPTRADE",
                source_record_id: "broker-transfer-record-in",
                amount: "100",
                notes: "Broker transfer in",
                subtype: None,
            },
        );
        insert_transfer_activity(
            &mut conn,
            "manual-transfer-out",
            "manual-transfer-account",
            "TRANSFER_OUT",
            None,
            None,
        );

        let (transfer_in, transfer_out) = repo
            .link_transfer_activities(
                "broker-transfer-in".to_string(),
                "manual-transfer-out".to_string(),
            )
            .await
            .expect("link mixed broker/manual transfer");

        assert_eq!(transfer_in.id, "broker-transfer-in");
        assert_eq!(transfer_out.id, "manual-transfer-out");
        assert!(transfer_in.source_group_id.is_some());
        assert_eq!(transfer_in.source_group_id, transfer_out.source_group_id);
        assert_eq!(activity_user_modified(&mut conn, "broker-transfer-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "manual-transfer-out"), 1);
        assert_eq!(sync_outbox_count(&mut conn), 0);
    }

    #[tokio::test]
    async fn transfer_scope_query_fetches_touching_rows_and_counterparts() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-a");
        insert_account(&mut conn, "acc-b");
        insert_account(&mut conn, "acc-c");
        insert_transfer_activity(
            &mut conn,
            "out-a",
            "acc-a",
            "TRANSFER_OUT",
            Some("g1"),
            None,
        );
        insert_transfer_activity(&mut conn, "in-b", "acc-b", "TRANSFER_IN", Some("g1"), None);
        insert_transfer_activity(&mut conn, "ungrouped-a", "acc-a", "TRANSFER_IN", None, None);
        insert_transfer_activity(
            &mut conn,
            "out-c",
            "acc-c",
            "TRANSFER_OUT",
            Some("g2"),
            None,
        );
        insert_transfer_activity(
            &mut conn,
            "in-b-g2",
            "acc-b",
            "TRANSFER_IN",
            Some("g2"),
            None,
        );
        insert_transfer_activity(
            &mut conn,
            "override-out-a",
            "acc-a",
            "FEE",
            Some("g3"),
            None,
        );
        diesel::update(activities::table.filter(activities::id.eq("override-out-a")))
            .set(activities::activity_type_override.eq(Some("TRANSFER_OUT".to_string())))
            .execute(&mut conn)
            .expect("set transfer override");
        insert_transfer_activity(
            &mut conn,
            "override-in-b",
            "acc-b",
            "TRANSFER_IN",
            Some("g3"),
            None,
        );

        let start = DateTime::parse_from_rfc3339("2024-01-14T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339("2024-01-16T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let rows = repo
            .get_transfer_activities_touching_account_ids_in_date_range(
                &["acc-a".to_string()],
                Some(start),
                Some(end),
            )
            .expect("transfer rows");
        let ids: HashSet<_> = rows.into_iter().map(|activity| activity.id).collect();

        assert!(ids.contains("out-a"));
        assert!(ids.contains("in-b"));
        assert!(ids.contains("ungrouped-a"));
        assert!(ids.contains("override-out-a"));
        assert!(ids.contains("override-in-b"));
        assert!(!ids.contains("out-c"));
        assert!(!ids.contains("in-b-g2"));
    }

    #[tokio::test]
    async fn unlink_transfer_activities_clears_pair_and_marks_external() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-in");
        insert_account(&mut conn, "acc-out");
        insert_transfer_activity(
            &mut conn,
            "transfer-in",
            "acc-in",
            "TRANSFER_IN",
            Some("transfer-group"),
            Some(r#"{"flow":{"is_external":false},"source":{"id":"snaptrade"}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "transfer-out",
            "acc-out",
            "TRANSFER_OUT",
            Some("transfer-group"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );

        let (transfer_in, transfer_out) = repo
            .unlink_transfer_activities("transfer-in".to_string(), "transfer-out".to_string())
            .await
            .expect("unlink should succeed");

        assert_eq!(transfer_in.id, "transfer-in");
        assert_eq!(transfer_out.id, "transfer-out");
        assert_eq!(transfer_in.source_group_id, None);
        assert_eq!(transfer_out.source_group_id, None);
        assert!(transfer_in.is_user_modified);
        assert!(transfer_out.is_user_modified);
        assert_eq!(
            transfer_in.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(true)
        );
        assert_eq!(
            transfer_out.metadata.as_ref().and_then(|m| {
                m.get("flow")
                    .and_then(|flow| flow.get("is_external"))
                    .and_then(|value| value.as_bool())
            }),
            Some(true)
        );
        assert_eq!(
            transfer_in
                .metadata
                .as_ref()
                .and_then(|m| m.get("source"))
                .and_then(|source| source.get("id"))
                .and_then(|value| value.as_str()),
            Some("snaptrade"),
            "unlink should preserve unrelated metadata"
        );

        let source_group_ids: Vec<Option<String>> = activities::table
            .filter(activities::id.eq_any(["transfer-in", "transfer-out"]))
            .select(activities::source_group_id)
            .load(&mut conn)
            .expect("source group ids");
        assert_eq!(source_group_ids, vec![None, None]);

        assert_eq!(
            activity_metadata(&mut conn, "transfer-in")["flow"]["is_external"],
            true
        );
        assert_eq!(
            activity_metadata(&mut conn, "transfer-out")["flow"]["is_external"],
            true
        );
        assert_eq!(activity_user_modified(&mut conn, "transfer-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "transfer-out"), 1);
        assert_eq!(sync_outbox_count(&mut conn), 2);
    }

    #[tokio::test]
    async fn mixed_broker_manual_transfer_unlink_is_local_only() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_broker_account_and_import_run(&mut conn);
        insert_account(&mut conn, "manual-transfer-account");
        insert_broker_activity(
            &mut conn,
            BrokerActivitySeed {
                id: "broker-transfer-in",
                activity_type: "TRANSFER_IN",
                activity_type_override: None,
                source_system: "SNAPTRADE",
                source_record_id: "broker-transfer-record-in",
                amount: "100",
                notes: "Broker transfer in",
                subtype: None,
            },
        );
        diesel::update(activities::table.find("broker-transfer-in"))
            .set(activities::source_group_id.eq(Some("mixed-transfer-group".to_string())))
            .execute(&mut conn)
            .expect("set broker transfer group");
        insert_transfer_activity(
            &mut conn,
            "manual-transfer-out",
            "manual-transfer-account",
            "TRANSFER_OUT",
            Some("mixed-transfer-group"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );

        let (transfer_in, transfer_out) = repo
            .unlink_transfer_activities(
                "broker-transfer-in".to_string(),
                "manual-transfer-out".to_string(),
            )
            .await
            .expect("unlink mixed broker/manual transfer");

        assert_eq!(transfer_in.id, "broker-transfer-in");
        assert_eq!(transfer_out.id, "manual-transfer-out");
        assert_eq!(transfer_in.source_group_id, None);
        assert_eq!(transfer_out.source_group_id, None);
        assert_eq!(activity_user_modified(&mut conn, "broker-transfer-in"), 1);
        assert_eq!(activity_user_modified(&mut conn, "manual-transfer-out"), 1);
        assert_eq!(sync_outbox_count(&mut conn), 0);
    }

    #[tokio::test]
    async fn unlink_transfer_activities_rejects_unlinked_or_mismatched_pairs() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-in");
        insert_account(&mut conn, "acc-out");
        insert_transfer_activity(
            &mut conn,
            "linked-in",
            "acc-in",
            "TRANSFER_IN",
            Some("group-a"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "linked-out",
            "acc-out",
            "TRANSFER_OUT",
            Some("group-b"),
            Some(r#"{"flow":{"is_external":false}}"#),
        );
        insert_transfer_activity(
            &mut conn,
            "unlinked-out",
            "acc-out",
            "TRANSFER_OUT",
            None,
            Some(r#"{"flow":{"is_external":true}}"#),
        );
        insert_transfer_activity(&mut conn, "buy-row", "acc-in", "BUY", Some("group-a"), None);

        let mismatched = repo
            .unlink_transfer_activities("linked-in".to_string(), "linked-out".to_string())
            .await;
        assert!(mismatched.is_err());

        let unlinked = repo
            .unlink_transfer_activities("linked-in".to_string(), "unlinked-out".to_string())
            .await;
        assert!(unlinked.is_err());

        let non_transfer = repo
            .unlink_transfer_activities("linked-in".to_string(), "buy-row".to_string())
            .await;
        assert!(non_transfer.is_err());

        let linked_in_group: Option<String> = activities::table
            .filter(activities::id.eq("linked-in"))
            .select(activities::source_group_id)
            .first(&mut conn)
            .expect("linked-in group");
        let linked_out_group: Option<String> = activities::table
            .filter(activities::id.eq("linked-out"))
            .select(activities::source_group_id)
            .first(&mut conn)
            .expect("linked-out group");
        let unlinked_out_group: Option<String> = activities::table
            .filter(activities::id.eq("unlinked-out"))
            .select(activities::source_group_id)
            .first(&mut conn)
            .expect("unlinked-out group");

        assert_eq!(linked_in_group.as_deref(), Some("group-a"));
        assert_eq!(linked_out_group.as_deref(), Some("group-b"));
        assert_eq!(unlinked_out_group, None);
        assert_eq!(
            activity_metadata(&mut conn, "linked-in")["flow"]["is_external"],
            false
        );
    }

    #[tokio::test]
    async fn bulk_upsert_broker_activities_keeps_grouped_records_distinct() {
        use wealthfolio_connect::broker::{mapping::map_broker_activity, AccountUniversalActivity};

        // Exercise provider fallback, incoming ID fallback, and generated composite IDs.
        for identity in ["provider", "id", "composite"] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-sync");

            let rows: Vec<ActivityUpsert> = ["BUY", "FEE", "TAX"]
                .into_iter()
                .map(|kind| {
                    let incoming: AccountUniversalActivity =
                        serde_json::from_value(serde_json::json!({
                            "id": format!("activity-{kind}"),
                            "type": kind,
                            "amount": 10.0,
                            "trade_date": "2024-01-15",
                            "provider_activity_id": if identity == "id" {
                                None
                            } else {
                                Some(format!("provider-{kind}"))
                            },
                            "source_record_id": if identity == "composite" {
                                Some(format!("kraken:composite:{kind}"))
                            } else {
                                None
                            },
                            "source_group_id": "shared-reference",
                            "external_reference_id": "shared-reference",
                        }))
                        .unwrap();
                    let mapped =
                        map_broker_activity(&incoming, "acc-sync", Some("USD"), Some("USD"))
                            .expect("mapped broker activity");
                    ActivityUpsert {
                        id: mapped.id.unwrap(),
                        account_id: mapped.account_id,
                        asset_id: None,
                        activity_type: mapped.activity_type,
                        subtype: mapped.subtype,
                        activity_date: mapped.activity_date,
                        quantity: mapped.quantity,
                        unit_price: mapped.unit_price,
                        currency: mapped.currency,
                        fee: mapped.fee,
                        tax: mapped.tax,
                        amount: mapped.amount,
                        status: mapped.status,
                        notes: mapped.notes,
                        fx_rate: mapped.fx_rate,
                        metadata: mapped.metadata,
                        needs_review: mapped.needs_review,
                        source_system: mapped.source_system,
                        source_record_id: mapped.source_record_id,
                        source_group_id: mapped.source_group_id,
                        idempotency_key: mapped.idempotency_key,
                        import_run_id: mapped.import_run_id,
                    }
                })
                .collect();

            let first = repo.bulk_upsert(rows.clone()).await.unwrap();
            assert_eq!((first.created, first.updated, first.skipped), (3, 0, 0));

            let reimport = repo.bulk_upsert(rows.clone()).await.unwrap();
            assert_eq!(
                (reimport.created, reimport.updated, reimport.skipped),
                (0, 3, 0)
            );

            diesel::update(activities::table.filter(activities::id.eq("activity-BUY")))
                .set((
                    activities::is_user_modified.eq(1),
                    activities::notes.eq("user correction"),
                ))
                .execute(&mut conn)
                .unwrap();

            // Churn local IDs to exercise matching and protection by source identity.
            let mut changed = rows.clone();
            for row in &mut changed {
                row.id = format!("reimport-{}", row.id);
                row.notes = Some("provider update".to_string());
            }
            let protected = repo.bulk_upsert(changed).await.unwrap();
            assert_eq!(
                (protected.created, protected.updated, protected.skipped),
                (0, 2, 1)
            );

            let stored = activities::table
                .filter(activities::account_id.eq("acc-sync"))
                .select(ActivityDB::as_select())
                .load(&mut conn)
                .unwrap();
            assert_eq!(stored.len(), 3);
            for expected in &rows {
                let row = stored.iter().find(|row| row.id == expected.id).unwrap();
                assert_eq!(row.activity_type, expected.activity_type);
                assert_eq!(row.source_record_id, expected.source_record_id);
                assert_eq!(row.source_group_id.as_deref(), Some("shared-reference"));
                let metadata: serde_json::Value =
                    serde_json::from_str(row.metadata.as_deref().unwrap()).unwrap();
                assert_eq!(metadata["external_reference_id"], "shared-reference");
                assert_eq!(metadata["source_group_id"], "shared-reference");
                if row.id == "activity-BUY" {
                    assert_eq!(row.notes.as_deref(), Some("user correction"));
                    assert_eq!(row.is_user_modified, 1);
                } else {
                    assert_eq!(row.notes.as_deref(), Some("provider update"));
                }
            }
        }
    }

    #[tokio::test]
    async fn bulk_upsert_prefers_source_identity_over_idempotency_fallback() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-sync");

        let first = ActivityUpsert {
            id: "provider-id-1".to_string(),
            account_id: "acc-sync".to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Decimal::ONE),
            unit_price: Some(Decimal::from(100)),
            currency: "USD".to_string(),
            fee: Some(Decimal::ZERO),
            tax: None,
            amount: Some(Decimal::from(100)),
            status: None,
            notes: Some("first import".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-1".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-1".to_string()),
            import_run_id: None,
        };

        let second = ActivityUpsert {
            id: "provider-id-2".to_string(),
            account_id: "acc-sync".to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Decimal::ONE),
            unit_price: Some(Decimal::from(101)),
            currency: "USD".to_string(),
            fee: Some(Decimal::ZERO),
            tax: None,
            amount: Some(Decimal::from(101)),
            status: None,
            notes: Some("updated import".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-1".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-2".to_string()),
            import_run_id: None,
        };

        let first_result = repo
            .bulk_upsert(vec![first])
            .await
            .expect("first upsert succeeds");
        assert_eq!(first_result.created, 1);
        assert_eq!(first_result.updated, 0);

        let second_result = repo
            .bulk_upsert(vec![second])
            .await
            .expect("second upsert succeeds");
        assert_eq!(second_result.created, 0);
        assert_eq!(second_result.updated, 1);

        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = activities::table
            .filter(activities::account_id.eq("acc-sync"))
            .select((
                activities::id,
                activities::amount,
                activities::source_system,
                activities::source_record_id,
                activities::idempotency_key,
            ))
            .load(&mut conn)
            .expect("load synced activities");

        assert_eq!(
            rows.len(),
            1,
            "source identity should collapse provider-id churn"
        );
        assert_eq!(
            rows[0].0, "provider-id-1",
            "existing row id should be preserved"
        );
        assert_eq!(
            rows[0].1,
            Some("101".to_string()),
            "latest economics should win"
        );
        assert_eq!(rows[0].2.as_deref(), Some("SNAPTRADE"));
        assert_eq!(rows[0].3.as_deref(), Some("txn-1"));
        assert_eq!(rows[0].4.as_deref(), Some("idemp-2"));
    }

    #[tokio::test]
    async fn bulk_upsert_preserves_existing_draft_review_state() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-sync-draft");
        diesel::sql_query(
            "INSERT INTO activities
             (id, account_id, activity_type, status, activity_date, amount, currency,
              source_system, source_record_id, idempotency_key, is_user_modified, needs_review,
              created_at, updated_at)
             VALUES ('provider-draft', 'acc-sync-draft', 'DIVIDEND', 'DRAFT',
                     '2024-01-15T00:00:00Z', '100', 'USD', 'SNAPTRADE', 'txn-draft',
                     'idemp-draft', 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert draft activity");
        drop(conn);

        let result = repo
            .bulk_upsert(vec![ActivityUpsert {
                id: "changed-provider-id".to_string(),
                account_id: "acc-sync-draft".to_string(),
                asset_id: None,
                activity_type: "DIVIDEND".to_string(),
                subtype: None,
                activity_date: "2024-01-15".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: None,
                tax: None,
                amount: Some(Decimal::from(105)),
                status: Some(ActivityStatus::Posted),
                notes: Some("provider refresh".to_string()),
                fx_rate: None,
                metadata: None,
                needs_review: Some(false),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("txn-draft".to_string()),
                source_group_id: None,
                idempotency_key: Some("idemp-draft-new".to_string()),
                import_run_id: None,
            }])
            .await
            .expect("refresh draft activity");

        assert_eq!(result.updated, 1);
        let mut conn = get_connection(&pool).expect("conn");
        let (status, needs_review, amount): (String, i32, Option<String>) = activities::table
            .find("provider-draft")
            .select((
                activities::status,
                activities::needs_review,
                activities::amount,
            ))
            .first(&mut conn)
            .expect("load refreshed draft activity");
        assert_eq!(status, "DRAFT");
        assert_eq!(needs_review, 1);
        assert_eq!(amount.as_deref(), Some("105"));
    }

    #[tokio::test]
    async fn bulk_upsert_preserves_existing_posted_review_flag() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-sync-review");
        diesel::sql_query(
            "INSERT INTO activities
             (id, account_id, activity_type, status, activity_date, amount, currency,
              source_system, source_record_id, idempotency_key, is_user_modified, needs_review,
              created_at, updated_at)
             VALUES ('provider-review', 'acc-sync-review', 'DIVIDEND', 'POSTED',
                     '2024-01-15T00:00:00Z', '100', 'USD', 'SNAPTRADE', 'txn-review',
                     'idemp-review', 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert review activity");
        drop(conn);

        repo.bulk_upsert(vec![ActivityUpsert {
            id: "changed-provider-id".to_string(),
            account_id: "acc-sync-review".to_string(),
            asset_id: None,
            activity_type: "DIVIDEND".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Decimal::from(105)),
            status: Some(ActivityStatus::Posted),
            notes: Some("provider refresh".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: Some(false),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-review".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-review-new".to_string()),
            import_run_id: None,
        }])
        .await
        .expect("refresh review activity");

        let mut conn = get_connection(&pool).expect("conn");
        let (status, needs_review): (String, i32) = activities::table
            .find("provider-review")
            .select((activities::status, activities::needs_review))
            .first(&mut conn)
            .expect("load refreshed review activity");
        assert_eq!(status, "POSTED");
        assert_eq!(needs_review, 1);
    }

    #[tokio::test]
    async fn bulk_upsert_reports_overwritten_split_asset_ids() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-sync");
            diesel::sql_query(
                "INSERT INTO assets
                 (id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                  instrument_type, instrument_symbol, created_at, updated_at)
                 VALUES ('asset-vgt', 'INVESTMENT', 'VGT', 'VGT', 1, 'MARKET', 'USD',
                         'EQUITY', 'VGT', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert asset");
        }

        let split = ActivityUpsert {
            id: "provider-id-1".to_string(),
            account_id: "acc-sync".to_string(),
            asset_id: Some("asset-vgt".to_string()),
            activity_type: "SPLIT".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Decimal::from(4)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-split".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-1".to_string()),
            import_run_id: None,
        };
        let mut reclassified_to_buy = split.clone();
        reclassified_to_buy.id = "provider-id-2".to_string();
        reclassified_to_buy.activity_type = "BUY".to_string();
        reclassified_to_buy.quantity = Some(Decimal::ONE);
        reclassified_to_buy.unit_price = Some(Decimal::from(100));
        reclassified_to_buy.amount = Some(Decimal::from(100));
        reclassified_to_buy.idempotency_key = Some("idemp-2".to_string());

        let first_result = repo
            .bulk_upsert(vec![split])
            .await
            .expect("split upsert succeeds");
        assert_eq!(first_result.created, 1);
        assert!(first_result.updated_split_asset_ids.is_empty());

        let second_result = repo
            .bulk_upsert(vec![reclassified_to_buy])
            .await
            .expect("reclassifying upsert succeeds");
        assert_eq!(second_result.updated, 1);
        assert_eq!(
            second_result.updated_split_asset_ids,
            vec!["asset-vgt".to_string()],
            "overwriting an existing SPLIT row must surface its asset id"
        );
    }

    #[tokio::test]
    async fn bulk_upsert_collapses_duplicate_source_identity_within_same_batch() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-sync");

        let first = ActivityUpsert {
            id: "provider-id-1".to_string(),
            account_id: "acc-sync".to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Decimal::ONE),
            unit_price: Some(Decimal::from(100)),
            currency: "USD".to_string(),
            fee: Some(Decimal::ZERO),
            tax: None,
            amount: Some(Decimal::from(100)),
            status: None,
            notes: Some("first import".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-1".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-1".to_string()),
            import_run_id: None,
        };

        let second = ActivityUpsert {
            id: "provider-id-2".to_string(),
            account_id: "acc-sync".to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-01-15".to_string(),
            quantity: Some(Decimal::ONE),
            unit_price: Some(Decimal::from(101)),
            currency: "USD".to_string(),
            fee: Some(Decimal::ZERO),
            tax: None,
            amount: Some(Decimal::from(101)),
            status: None,
            notes: Some("updated import".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("txn-1".to_string()),
            source_group_id: None,
            idempotency_key: Some("idemp-2".to_string()),
            import_run_id: None,
        };

        let result = repo
            .bulk_upsert(vec![first, second])
            .await
            .expect("batched upsert succeeds");

        assert_eq!(result.created, 1);
        assert_eq!(result.updated, 1);

        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = activities::table
            .filter(activities::account_id.eq("acc-sync"))
            .select((
                activities::id,
                activities::amount,
                activities::source_system,
                activities::source_record_id,
                activities::idempotency_key,
            ))
            .load(&mut conn)
            .expect("load synced activities");

        assert_eq!(
            rows.len(),
            1,
            "batch should collapse to a single provider row"
        );
        assert_eq!(
            rows[0].0, "provider-id-1",
            "first inserted row id should remain authoritative"
        );
        assert_eq!(rows[0].1, Some("101".to_string()));
        assert_eq!(rows[0].2.as_deref(), Some("SNAPTRADE"));
        assert_eq!(rows[0].3.as_deref(), Some("txn-1"));
        assert_eq!(rows[0].4.as_deref(), Some("idemp-2"));
    }

    fn broker_upsert(
        id: &str,
        account_id: &str,
        source_record_id: Option<&str>,
        idempotency_key: Option<&str>,
        amount: Decimal,
    ) -> ActivityUpsert {
        ActivityUpsert {
            id: id.to_string(),
            account_id: account_id.to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2024-03-04".to_string(),
            quantity: Some(Decimal::ONE),
            unit_price: Some(amount),
            currency: "USD".to_string(),
            fee: Some(Decimal::ZERO),
            tax: None,
            amount: Some(amount),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: source_record_id.map(str::to_string),
            source_group_id: None,
            idempotency_key: idempotency_key.map(str::to_string),
            import_run_id: None,
        }
    }

    #[derive(QueryableByName)]
    struct DeletionSnapshotRow {
        #[diesel(sql_type = Text)]
        id: String,
        #[diesel(sql_type = Text)]
        activity_snapshot: String,
    }

    fn activity_ids(conn: &mut SqliteConnection, account_id: &str) -> Vec<String> {
        activities::table
            .filter(activities::account_id.eq(account_id))
            .select(activities::id)
            .order(activities::id.asc())
            .load::<String>(conn)
            .expect("load activity ids")
    }

    #[tokio::test]
    async fn deleted_broker_activity_stays_deleted_across_resync() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");

        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");
        assert!(activity_ids(&mut conn, "acc-sync").is_empty());

        // The same window, walked again: the provider still reports the record.
        let resync = repo
            .bulk_upsert(vec![broker_upsert(
                "provider-id-1",
                "acc-sync",
                Some("txn-1"),
                Some("idemp-1"),
                Decimal::from(100),
            )])
            .await
            .expect("re-sync");

        assert_eq!(resync.suppressed, 1);
        assert_eq!(resync.created, 0);
        assert_eq!(resync.updated, 0);
        assert!(
            activity_ids(&mut conn, "acc-sync").is_empty(),
            "a deleted broker activity must not come back on the next sync"
        );
    }

    #[tokio::test]
    async fn suppression_survives_a_provider_id_change() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");

        // Reprocessed history: new local id and a new semantic key, same provider record.
        let resync = repo
            .bulk_upsert(vec![broker_upsert(
                "provider-id-2",
                "acc-sync",
                Some("txn-1"),
                Some("idemp-2"),
                Decimal::from(100),
            )])
            .await
            .expect("re-sync");

        assert_eq!(resync.suppressed, 1);
        assert!(activity_ids(&mut conn, "acc-sync").is_empty());
    }

    #[tokio::test]
    async fn suppression_falls_back_to_the_idempotency_key_without_a_record_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            None,
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");

        let resync = repo
            .bulk_upsert(vec![broker_upsert(
                "provider-id-1",
                "acc-sync",
                None,
                Some("idemp-1"),
                Decimal::from(100),
            )])
            .await
            .expect("re-sync");

        assert_eq!(resync.suppressed, 1);
        assert!(activity_ids(&mut conn, "acc-sync").is_empty());
    }

    #[tokio::test]
    async fn suppression_is_scoped_to_the_account_it_was_deleted_in() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-one");
        insert_account(&mut conn, "acc-two");

        repo.bulk_upsert(vec![broker_upsert(
            "one-txn-1",
            "acc-one",
            Some("txn-1"),
            Some("idemp-one-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("one-txn-1".to_string())
            .await
            .expect("user deletes the row");

        // A second account whose provider numbers its records the same way.
        let other = repo
            .bulk_upsert(vec![broker_upsert(
                "two-txn-1",
                "acc-two",
                Some("txn-1"),
                Some("idemp-two-1"),
                Decimal::from(100),
            )])
            .await
            .expect("second account sync");

        assert_eq!(other.suppressed, 0);
        assert_eq!(other.created, 1);
        assert_eq!(activity_ids(&mut conn, "acc-two"), vec!["two-txn-1"]);
    }

    #[tokio::test]
    async fn deleting_a_manual_activity_records_no_tombstone() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-manual");

        let mut manual = broker_upsert(
            "manual-1",
            "acc-manual",
            None,
            Some("manual:11111111-1111-1111-1111-111111111111"),
            Decimal::from(100),
        );
        manual.source_system = Some("MANUAL".to_string());
        repo.bulk_upsert(vec![manual])
            .await
            .expect("manual row saved");

        repo.delete_activity("manual-1".to_string())
            .await
            .expect("user deletes the row");

        assert!(
            repo.list_suppressed_activities(None)
                .expect("list suppressed")
                .is_empty(),
            "a manual row is deleted once and stays deleted; nothing re-imports it"
        );
    }

    #[tokio::test]
    async fn a_record_the_provider_stops_returning_is_not_a_user_deletion() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![
            broker_upsert(
                "provider-id-1",
                "acc-sync",
                Some("txn-1"),
                Some("idemp-1"),
                Decimal::from(100),
            ),
            broker_upsert(
                "provider-id-2",
                "acc-sync",
                Some("txn-2"),
                Some("idemp-2"),
                Decimal::from(200),
            ),
        ])
        .await
        .expect("first sync");

        // A sync that no longer reports txn-2 deletes nothing locally, so it
        // must not tombstone it either.
        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("second sync");

        assert!(repo
            .list_suppressed_activities(None)
            .expect("list suppressed")
            .is_empty());

        // And when the provider reports it again, it is still there.
        let third = repo
            .bulk_upsert(vec![broker_upsert(
                "provider-id-2",
                "acc-sync",
                Some("txn-2"),
                Some("idemp-2"),
                Decimal::from(200),
            )])
            .await
            .expect("third sync");
        assert_eq!(third.suppressed, 0);
        assert_eq!(
            activity_ids(&mut conn, "acc-sync"),
            vec!["provider-id-1", "provider-id-2"]
        );
    }

    #[tokio::test]
    async fn a_restored_activity_is_synced_again_rather_than_duplicated() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");

        let suppressed = repo
            .list_suppressed_activities(Some(vec!["acc-sync".to_string()]))
            .expect("list suppressed");
        assert_eq!(suppressed.len(), 1);
        assert_eq!(suppressed[0].activity.id, "provider-id-1");
        assert_eq!(suppressed[0].activity.amount, Some(Decimal::from(100)));

        let restored = repo
            .restore_suppressed_activities(vec![suppressed[0].id.clone()])
            .await
            .expect("restore");
        assert_eq!(restored.len(), 1);
        assert_eq!(activity_ids(&mut conn, "acc-sync"), vec!["provider-id-1"]);
        assert!(repo
            .list_suppressed_activities(None)
            .expect("list suppressed")
            .is_empty());

        // The next sync updates the restored row in place.
        let resync = repo
            .bulk_upsert(vec![broker_upsert(
                "provider-id-1",
                "acc-sync",
                Some("txn-1"),
                Some("idemp-1"),
                Decimal::from(101),
            )])
            .await
            .expect("re-sync");
        assert_eq!(resync.suppressed, 0);
        assert_eq!(resync.updated, 1);
        assert_eq!(activity_ids(&mut conn, "acc-sync"), vec!["provider-id-1"]);
    }

    #[tokio::test]
    async fn deleting_an_account_forgets_its_suppressions() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");

        diesel::sql_query("PRAGMA foreign_keys = ON")
            .execute(&mut conn)
            .expect("enable fks");
        diesel::sql_query("DELETE FROM accounts WHERE id = 'acc-sync'")
            .execute(&mut conn)
            .expect("delete account");

        assert!(repo
            .list_suppressed_activities(None)
            .expect("list suppressed")
            .is_empty());
    }

    #[tokio::test]
    async fn a_bulk_delete_suppresses_every_row_it_removes() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        let batch = vec![
            broker_upsert(
                "provider-id-1",
                "acc-sync",
                Some("txn-1"),
                Some("idemp-1"),
                Decimal::from(100),
            ),
            broker_upsert(
                "provider-id-2",
                "acc-sync",
                Some("txn-2"),
                Some("idemp-2"),
                Decimal::from(200),
            ),
        ];
        repo.bulk_upsert(batch.clone()).await.expect("first sync");

        repo.bulk_mutate_activities(
            Vec::new(),
            Vec::new(),
            vec!["provider-id-1".to_string(), "provider-id-2".to_string()],
        )
        .await
        .expect("user deletes both rows");

        let resync = repo.bulk_upsert(batch).await.expect("re-sync");
        assert_eq!(resync.suppressed, 2);
        assert!(activity_ids(&mut conn, "acc-sync").is_empty());
    }

    #[tokio::test]
    async fn a_checked_delete_suppresses_the_row_it_removes() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        let row = broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        );
        repo.bulk_upsert(vec![row.clone()])
            .await
            .expect("first sync");

        repo.delete_activities_checked(vec!["provider-id-1".to_string()])
            .await
            .expect("reviewed delete");

        let resync = repo.bulk_upsert(vec![row]).await.expect("re-sync");
        assert_eq!(resync.suppressed, 1);
        assert!(activity_ids(&mut conn, "acc-sync").is_empty());
    }

    #[tokio::test]
    async fn a_snapshot_written_before_a_new_column_is_still_restorable() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");

        repo.bulk_upsert(vec![broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        )])
        .await
        .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");

        // Stand in for a tombstone written before `activities` grew a column.
        let (deletion_id, snapshot): (String, String) =
            diesel::sql_query("SELECT id, activity_snapshot FROM activity_deletions LIMIT 1")
                .load::<DeletionSnapshotRow>(&mut conn)
                .expect("load snapshot")
                .into_iter()
                .map(|row| (row.id, row.activity_snapshot))
                .next()
                .expect("one tombstone");
        let mut parsed: serde_json::Value =
            serde_json::from_str(&snapshot).expect("snapshot is json");
        parsed
            .as_object_mut()
            .expect("snapshot is an object")
            .remove("tax")
            .expect("tax was present");
        diesel::sql_query("UPDATE activity_deletions SET activity_snapshot = ? WHERE id = ?")
            .bind::<Text, _>(parsed.to_string())
            .bind::<Text, _>(&deletion_id)
            .execute(&mut conn)
            .expect("rewrite snapshot");

        let suppressed = repo
            .list_suppressed_activities(None)
            .expect("older snapshots stay readable");
        assert_eq!(suppressed.len(), 1);

        repo.restore_suppressed_activities(vec![deletion_id])
            .await
            .expect("older snapshots stay restorable");
        assert_eq!(activity_ids(&mut conn, "acc-sync"), vec!["provider-id-1"]);
    }

    #[tokio::test]
    async fn restoring_one_leg_of_a_deleted_transfer_restores_both() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-out");
        insert_account(&mut conn, "acc-in");

        let mut out_leg = broker_upsert(
            "out-1",
            "acc-out",
            Some("txn-out"),
            Some("idemp-out"),
            Decimal::from(100),
        );
        out_leg.activity_type = "TRANSFER_OUT".to_string();
        out_leg.source_group_id = Some("group-1".to_string());
        let mut in_leg = broker_upsert(
            "in-1",
            "acc-in",
            Some("txn-in"),
            Some("idemp-in"),
            Decimal::from(100),
        );
        in_leg.activity_type = "TRANSFER_IN".to_string();
        in_leg.source_group_id = Some("group-1".to_string());
        repo.bulk_upsert(vec![out_leg, in_leg])
            .await
            .expect("first sync");

        repo.delete_activity("out-1".to_string())
            .await
            .expect("deleting one leg deletes the pair");
        let suppressed = repo.list_suppressed_activities(None).expect("list");
        assert_eq!(suppressed.len(), 2);
        let out_deletion = suppressed
            .iter()
            .find(|s| s.activity.id == "out-1")
            .expect("out leg tombstoned")
            .id
            .clone();

        let restored = repo
            .restore_suppressed_activities(vec![out_deletion])
            .await
            .expect("restore");
        let mut restored_ids: Vec<String> = restored.into_iter().map(|a| a.id).collect();
        restored_ids.sort();
        assert_eq!(restored_ids, vec!["in-1", "out-1"]);
        assert!(repo
            .list_suppressed_activities(None)
            .expect("list")
            .is_empty());
        assert_eq!(activity_ids(&mut conn, "acc-in"), vec!["in-1"]);
    }

    #[tokio::test]
    async fn restoring_a_row_whose_asset_was_deleted_lets_the_next_sync_import_it() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        diesel::sql_query(
            "INSERT INTO assets
             (id, kind, name, display_code, is_active, quote_mode, quote_ccy,
              instrument_type, instrument_symbol, created_at, updated_at)
             VALUES
             ('asset-gone', 'INVESTMENT', 'Gone Inc', 'GONE', 1, 'MARKET', 'USD',
              'EQUITY', 'GONE', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert asset");

        let mut row = broker_upsert(
            "provider-id-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        );
        row.asset_id = Some("asset-gone".to_string());
        repo.bulk_upsert(vec![row.clone()])
            .await
            .expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");
        // With its last activity gone, nothing stops the user deleting the asset.
        diesel::sql_query("DELETE FROM assets WHERE id = 'asset-gone'")
            .execute(&mut conn)
            .expect("user deletes the asset");

        let deletion_id = repo.list_suppressed_activities(None).expect("list")[0]
            .id
            .clone();
        let restored = repo
            .restore_suppressed_activities(vec![deletion_id])
            .await
            .expect("a missing asset does not fail the restore");
        assert!(restored.is_empty());
        assert!(repo
            .list_suppressed_activities(None)
            .expect("list")
            .is_empty());

        // The next sync imports the record again, resolving its asset afresh.
        row.asset_id = None;
        let resync = repo.bulk_upsert(vec![row]).await.expect("re-sync");
        assert_eq!(resync.suppressed, 0);
        assert_eq!(resync.created, 1);
        assert_eq!(activity_ids(&mut conn, "acc-sync"), vec!["provider-id-1"]);
    }

    #[tokio::test]
    async fn restoring_a_row_whose_import_run_was_deleted_clears_the_reference() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_broker_account_and_import_run(&mut conn);

        let mut row = broker_upsert(
            "provider-id-1",
            "broker-local-account",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        );
        row.import_run_id = Some("local-import-run".to_string());
        repo.bulk_upsert(vec![row]).await.expect("first sync");
        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("user deletes the row");
        diesel::sql_query("DELETE FROM import_runs WHERE id = 'local-import-run'")
            .execute(&mut conn)
            .expect("delete import run");

        let deletion_id = repo.list_suppressed_activities(None).expect("list")[0]
            .id
            .clone();
        let restored = repo
            .restore_suppressed_activities(vec![deletion_id])
            .await
            .expect("a missing import run does not fail the restore");
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].import_run_id, None);
    }

    /// The provider's row, an expense the user has worked on in Spending.
    async fn synced_expense(repo: &ActivityRepository) {
        let mut row = broker_upsert(
            "expense-1",
            "acc-sync",
            Some("txn-1"),
            Some("idemp-1"),
            Decimal::from(100),
        );
        row.activity_type = "WITHDRAWAL".to_string();
        repo.bulk_upsert(vec![row]).await.expect("first sync");
    }

    fn add_spending_data(conn: &mut SqliteConnection) {
        diesel::sql_query("INSERT INTO spending_event_types (id, name) VALUES ('type-1', 'Trip')")
            .execute(conn)
            .expect("event type");
        for statement in [
            "INSERT INTO spending_events (id, name, event_type_id, start_date, end_date)
             VALUES ('event-1', 'Lisbon', 'type-1', '2024-03-01', '2024-03-08')",
            "INSERT INTO activity_taxonomy_assignments (id, activity_id, taxonomy_id, category_id, source)
             VALUES ('assign-1', 'expense-1', 'spending_categories', 'cat_food', 'manual')",
            "INSERT INTO spending_activity_splits (id, activity_id, taxonomy_id, category_id, amount, note, sort_order)
             VALUES ('split-1', 'expense-1', 'spending_categories', 'cat_food', '60', 'dinner', 0),
                    ('split-2', 'expense-1', 'spending_categories', 'cat_transport', '40', NULL, 1)",
            "INSERT INTO spending_activity_events (activity_id, event_id) VALUES ('expense-1', 'event-1')",
            "INSERT OR REPLACE INTO spending_activity_payees
             (activity_id, payee_id, imported_name, source, subscription_id, created_at, updated_at)
             VALUES ('expense-1', 'payee-1', 'TASCA', 'manual', 'sub-1', '2024-03-05', '2024-03-05')",
        ] {
            diesel::sql_query(statement).execute(conn).expect(statement);
        }
    }

    #[derive(QueryableByName, Debug, PartialEq)]
    struct SpendingRow {
        #[diesel(sql_type = Text)]
        value: String,
    }

    /// Everything Spending holds on the row, times included, one string a row.
    fn spending_data(conn: &mut SqliteConnection) -> Vec<SpendingRow> {
        diesel::sql_query(
            "SELECT 'assignment ' || id || category_id || weight || source || created_at || updated_at AS value
               FROM activity_taxonomy_assignments WHERE activity_id = 'expense-1'
             UNION ALL
             SELECT 'split ' || id || category_id || amount || COALESCE(note, '-') || sort_order || created_at
               FROM spending_activity_splits WHERE activity_id = 'expense-1'
             UNION ALL
             SELECT 'event ' || event_id || created_at FROM spending_activity_events
              WHERE activity_id = 'expense-1'
             UNION ALL
             SELECT 'payee ' || payee_id || imported_name || source || subscription_id || created_at
               FROM spending_activity_payees WHERE activity_id = 'expense-1'
             ORDER BY value",
        )
        .load(conn)
        .expect("spending data")
    }

    async fn restore_everything(repo: &ActivityRepository) -> Vec<Activity> {
        let ids = repo
            .list_suppressed_activities(None)
            .expect("list")
            .into_iter()
            .map(|suppressed| suppressed.id)
            .collect();
        repo.restore_suppressed_activities(ids)
            .await
            .expect("restore")
    }

    #[tokio::test]
    async fn restoring_a_row_brings_back_its_spending_data() {
        // Once through each delete path.
        for bulk in [false, true] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-sync");
            synced_expense(&repo).await;
            add_spending_data(&mut conn);
            let before = spending_data(&mut conn);
            assert_eq!(before.len(), 5);

            if bulk {
                repo.delete_activities_checked(vec!["expense-1".to_string()])
                    .await
                    .expect("bulk delete");
            } else {
                repo.delete_activity("expense-1".to_string())
                    .await
                    .expect("delete");
            }
            assert!(spending_data(&mut conn).is_empty());

            restore_everything(&repo).await;
            assert_eq!(spending_data(&mut conn), before);
        }
    }

    #[tokio::test]
    async fn restoring_a_row_leaves_out_a_category_and_an_event_deleted_since() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        synced_expense(&repo).await;
        add_spending_data(&mut conn);
        repo.delete_activity("expense-1".to_string())
            .await
            .expect("delete");
        diesel::sql_query("DELETE FROM taxonomy_categories WHERE id = 'cat_transport'")
            .execute(&mut conn)
            .expect("delete category");
        diesel::sql_query("DELETE FROM spending_events WHERE id = 'event-1'")
            .execute(&mut conn)
            .expect("delete event");

        assert_eq!(restore_everything(&repo).await.len(), 1);
        let kinds: Vec<String> = spending_data(&mut conn)
            .into_iter()
            .map(|row| row.value.split(' ').next().unwrap_or_default().to_string())
            .collect();
        // One split alone would be 60 of the 100, so neither is back.
        assert_eq!(kinds, vec!["assignment", "payee"]);
    }

    #[tokio::test]
    async fn restoring_a_row_follows_a_category_merged_since() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        synced_expense(&repo).await;
        add_spending_data(&mut conn);
        diesel::sql_query("UPDATE activity_taxonomy_assignments SET source = 'rule'")
            .execute(&mut conn)
            .expect("a category a rule gave");
        repo.delete_activity("expense-1".to_string())
            .await
            .expect("delete");
        crate::taxonomies::sync::save_category_merge_redirects(
            &mut conn,
            &[crate::taxonomies::sync::CategoryMergeRedirect {
                taxonomy_id: "spending_categories".to_string(),
                source_id: "cat_food".to_string(),
                destination_id: "cat_transport".to_string(),
                budget_origins: Vec::new(),
            }],
        )
        .expect("record the merge");
        diesel::sql_query("DELETE FROM taxonomy_categories WHERE id = 'cat_food'")
            .execute(&mut conn)
            .expect("a merge removes the category");

        restore_everything(&repo).await;
        let assigned: (String, String) = activity_taxonomy_assignments::table
            .select((
                activity_taxonomy_assignments::category_id,
                activity_taxonomy_assignments::source,
            ))
            .first(&mut conn)
            .expect("assignment");
        assert_eq!(assigned, ("cat_transport".into(), "manual".into()));
        let splits: Vec<(String, String)> = spending_activity_splits::table
            .select((
                spending_activity_splits::category_id,
                spending_activity_splits::amount,
            ))
            .order(spending_activity_splits::sort_order)
            .load(&mut conn)
            .expect("splits");
        let split = |amount: &str| ("cat_transport".to_string(), amount.to_string());
        assert_eq!(splits, [split("60"), split("40")]);
    }

    #[tokio::test]
    async fn restoring_a_row_the_broker_sent_again_leaves_its_spending_data() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        synced_expense(&repo).await;
        add_spending_data(&mut conn);
        repo.delete_activity("expense-1".to_string())
            .await
            .expect("delete");
        // Corrected by the broker, under other keys but with the same ID.
        let mut corrected = broker_upsert(
            "expense-1",
            "acc-sync",
            Some("corrected-record"),
            Some("corrected-key"),
            Decimal::from(80),
        );
        corrected.activity_type = "WITHDRAWAL".to_string();
        repo.bulk_upsert(vec![corrected]).await.expect("next sync");

        let restored = restore_everything(&repo).await;
        assert_eq!(restored[0].amount, Some(Decimal::from(80)));
        assert!(spending_data(&mut conn).is_empty());
    }

    #[tokio::test]
    async fn restoring_a_row_leaves_out_a_payee_deleted_since() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        synced_expense(&repo).await;
        diesel::sql_query(
            "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at)
             VALUES ('kept', 'Kept', 'kept', '2024-03-05', '2024-03-05')",
        )
        .execute(&mut conn)
        .expect("payee");
        // The payee, what else the link holds, and what comes back of it.
        for (payee, name, subscription, expected) in [
            ("'kept'", "NULL", "NULL", Some((Some("kept"), "manual"))),
            ("'gone'", "NULL", "NULL", None),
            ("'gone'", "NULL", "'sub-1'", Some((None, "import"))),
            ("'gone'", "'TASCA'", "NULL", Some((Some("gone"), "manual"))),
            ("NULL", "NULL", "NULL", Some((None, "manual"))),
        ] {
            diesel::sql_query(format!(
                "INSERT OR REPLACE INTO spending_activity_payees
                 (activity_id, payee_id, imported_name, source, subscription_id, created_at, updated_at)
                 VALUES ('expense-1', {payee}, {name}, 'manual', {subscription}, '2024-03-05', '2024-03-05')"
            ))
            .execute(&mut conn)
            .expect("link");
            repo.delete_activity("expense-1".to_string())
                .await
                .expect("delete");

            restore_everything(&repo).await;
            let link: Option<(Option<String>, String)> = spending_activity_payees::table
                .select((
                    spending_activity_payees::payee_id,
                    spending_activity_payees::source,
                ))
                .first(&mut conn)
                .optional()
                .expect("link");
            assert_eq!(
                link.as_ref()
                    .map(|(payee, source)| (payee.as_deref(), source.as_str())),
                expected,
                "{payee} {name} {subscription}"
            );
        }
    }

    #[tokio::test]
    async fn a_row_known_only_by_its_broker_import_run_stays_deleted() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_broker_account_and_import_run(&mut conn);
        let mut row = broker_upsert(
            "provider-id-1",
            "broker-local-account",
            None,
            Some("idemp-1"),
            Decimal::from(100),
        );
        row.source_system = None;
        row.import_run_id = Some("local-import-run".to_string());
        repo.bulk_upsert(vec![row.clone()])
            .await
            .expect("first sync");
        let stored = repo.get_activity("provider-id-1").expect("stored");
        assert_eq!(stored.source_system, None);
        assert!(stored.is_broker_synced());

        repo.delete_activity("provider-id-1".to_string())
            .await
            .expect("delete");
        let resync = repo.bulk_upsert(vec![row]).await.expect("re-sync");
        assert_eq!(resync.suppressed, 1);
        assert!(activity_ids(&mut conn, "broker-local-account").is_empty());
    }

    #[tokio::test]
    async fn a_row_known_only_by_its_csv_import_run_records_no_tombstone() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_broker_account_and_import_run(&mut conn);
        diesel::sql_query("UPDATE import_runs SET source_system = 'CSV', run_type = 'IMPORT'")
            .execute(&mut conn)
            .expect("a CSV run");
        let mut row = broker_upsert(
            "csv-1",
            "broker-local-account",
            None,
            Some("idemp-1"),
            Decimal::from(100),
        );
        row.source_system = None;
        row.import_run_id = Some("local-import-run".to_string());
        repo.bulk_upsert(vec![row]).await.expect("import");

        repo.delete_activity("csv-1".to_string())
            .await
            .expect("delete");
        assert!(repo
            .list_suppressed_activities(None)
            .expect("list")
            .is_empty());
    }

    /// A row as the provider sends it, in a group of the provider's if given one.
    fn grouped_row(
        id: &str,
        account: &str,
        activity_type: &str,
        group: Option<&str>,
    ) -> ActivityUpsert {
        let mut row = broker_upsert(id, account, Some(id), Some(id), Decimal::from(100));
        row.activity_type = activity_type.to_string();
        row.quantity = None;
        row.unit_price = None;
        row.source_group_id = group.map(str::to_string);
        row
    }

    /// Two synced transfers in different accounts. `linked` by the user, or else
    /// grouped by the provider; then deleted together.
    async fn deleted_transfer(repo: &ActivityRepository, linked: bool) {
        let group = (!linked).then_some("provider-group");
        repo.bulk_upsert(vec![
            grouped_row("out-1", "acc-out", "TRANSFER_OUT", group),
            grouped_row("in-1", "acc-in", "TRANSFER_IN", group),
        ])
        .await
        .expect("first sync");
        if linked {
            repo.link_transfer_activities("in-1".to_string(), "out-1".to_string())
                .await
                .expect("link");
        }
        repo.delete_activity("out-1".to_string())
            .await
            .expect("delete the pair");
    }

    #[tokio::test]
    async fn a_transfer_leg_restored_without_its_counterpart_is_unlinked() {
        // Linked by the user, and grouped by the provider.
        for linked in [true, false] {
            let (pool, writer, _dir) = setup_db();
            let repo = ActivityRepository::new(pool.clone(), writer);
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-out");
            insert_account(&mut conn, "acc-in");
            deleted_transfer(&repo, linked).await;
            diesel::sql_query("DELETE FROM accounts WHERE id = 'acc-in'")
                .execute(&mut conn)
                .expect("delete the counterpart's account");

            let restored = restore_everything(&repo).await;
            assert_eq!(restored.len(), 1);
            // The provider still groups it, and a later sync says so again.
            let mut again = grouped_row("out-1", "acc-out", "TRANSFER_OUT", Some("provider-group"));
            again.metadata = Some(r#"{"flow":{"is_external":false}}"#.to_string());
            repo.bulk_upsert(vec![again]).await.expect("next sync");
            for leg in [
                &restored[0],
                &repo.get_activity("out-1").expect("stored leg"),
            ] {
                assert_eq!(leg.source_group_id, None);
                assert_eq!(leg.explicit_external_transfer(), Some(true));
            }
        }
    }

    #[tokio::test]
    async fn a_lone_leg_is_unlinked_beside_other_rows_of_its_group() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-out");
        insert_account(&mut conn, "acc-in");
        let group = Some("provider-group");
        repo.bulk_upsert(vec![
            grouped_row("out-1", "acc-out", "TRANSFER_OUT", group),
            grouped_row("out-2", "acc-out", "TRANSFER_OUT", group),
            grouped_row("in-1", "acc-in", "TRANSFER_IN", group),
            grouped_row("credit-1", "acc-out", "CREDIT", group),
        ])
        .await
        .expect("first sync");
        diesel::sql_query(
            "INSERT INTO spending_activity_splits (id, activity_id, taxonomy_id, category_id, amount)
             VALUES ('split-1', 'out-1', 'spending_categories', 'cat_food', '100')",
        )
        .execute(&mut conn)
        .expect("a split of the transfer");
        repo.delete_activity("out-1".to_string())
            .await
            .expect("delete the group");
        diesel::sql_query("DELETE FROM accounts WHERE id = 'acc-in'")
            .execute(&mut conn)
            .expect("delete the counterpart's account");

        assert_eq!(restore_everything(&repo).await.len(), 3);
        for id in ["out-1", "out-2"] {
            let leg = repo.get_activity(id).expect("the leg");
            assert_eq!(leg.source_group_id, None);
            assert_eq!(leg.explicit_external_transfer(), Some(true));
        }
        let credit = repo.get_activity("credit-1").expect("the other row");
        assert_eq!(credit.source_group_id.as_deref(), group);
        let splits: i64 = spending_activity_splits::table
            .count()
            .get_result(&mut conn)
            .expect("splits");
        assert_eq!(splits, 0);
    }

    #[tokio::test]
    async fn a_linked_pair_restored_whole_stays_linked() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-out");
        insert_account(&mut conn, "acc-in");
        deleted_transfer(&repo, true).await;

        let restored = restore_everything(&repo).await;
        assert_eq!(restored.len(), 2);
        assert!(restored[0].source_group_id.is_some());
        assert_eq!(restored[0].source_group_id, restored[1].source_group_id);
        for leg in &restored {
            assert_eq!(leg.explicit_external_transfer(), Some(false));
        }
    }

    #[tokio::test]
    async fn a_grouped_row_that_is_no_transfer_is_restored_unchanged() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-sync");
        let mut credit = grouped_row("credit-1", "acc-sync", "CREDIT", Some("provider-group"));
        credit.metadata = Some(r#"{"flow":{"is_external":false}}"#.to_string());
        repo.bulk_upsert(vec![credit]).await.expect("first sync");
        repo.delete_activity("credit-1".to_string())
            .await
            .expect("delete");

        let restored = restore_everything(&repo).await;
        assert_eq!(
            restored[0].source_group_id.as_deref(),
            Some("provider-group")
        );
        assert_eq!(restored[0].explicit_external_transfer(), Some(false));
        assert!(!restored[0].is_user_modified);
    }

    fn described_deposit(id: &str, description: Option<&str>) -> NewActivity {
        let mut activity = qa_floor_new_activity("DEPOSIT");
        activity.id = Some(id.to_string());
        activity.quantity = None;
        activity.unit_price = None;
        activity.amount = Some(Decimal::new(1240, 2));
        activity.source_system = Some("CSV".to_string());
        activity.notes = Some("My note".to_string());
        activity.description = description.map(str::to_string);
        activity
    }

    fn stored_description(conn: &mut SqliteConnection, id: &str) -> Option<String> {
        activities::table
            .find(id)
            .select(activities::description)
            .first::<Option<String>>(conn)
            .expect("activity description")
    }

    /// Every create path stores the source's payee name, under the ID the
    /// activity gets and with Spending never turned on, and sends it after the
    /// activity. Edits and a source's upsert keep it.
    #[tokio::test]
    async fn every_create_path_stores_the_imported_payee_name() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");
        let paid = |id: &str, payee: Option<&str>| NewActivity {
            payee: payee.map(str::to_string),
            ..described_deposit(id, None)
        };

        let single = repo
            .create_activity(paid("single", Some(" Café  Nero ")))
            .await
            .expect("single create")
            .id;
        let bulk = repo
            .bulk_mutate_activities(vec![paid("bulk", Some("TESCO"))], Vec::new(), Vec::new())
            .await
            .expect("bulk create")
            .created
            .remove(0)
            .id;
        let imported = repo
            .create_activities_returning(vec![
                paid("import", Some("ACME")),
                paid("blank", Some("  ")),
                paid("none", None),
            ])
            .await
            .expect("import create");
        let import = imported[0].id.clone();

        type Link = (String, Option<String>, Option<String>, String);
        let links = |conn: &mut SqliteConnection| -> HashMap<String, Link> {
            spending_activity_payees::table
                .select((
                    spending_activity_payees::activity_id,
                    spending_activity_payees::payee_id,
                    spending_activity_payees::imported_name,
                    spending_activity_payees::source,
                ))
                .load::<Link>(conn)
                .expect("payee rows")
                .into_iter()
                .map(|row| (row.0.clone(), row))
                .collect()
        };
        let stored = links(&mut conn);
        assert_eq!(stored.len(), 3, "a blank name and no name store nothing");
        for (id, name) in [
            (&single, " Café  Nero "),
            (&bulk, "TESCO"),
            (&import, "ACME"),
        ] {
            assert_eq!(
                stored[id],
                (id.clone(), None, Some(name.to_string()), "import".into())
            );
            let sent = sync_outbox::table
                .filter(sync_outbox::entity_id.eq(id))
                .order(diesel::dsl::sql::<diesel::sql_types::BigInt>("rowid"))
                .select((sync_outbox::entity, sync_outbox::payload))
                .load::<(String, String)>(&mut conn)
                .expect("outbox");
            let entities: Vec<&str> = sent.iter().map(|(entity, _)| entity.as_str()).collect();
            assert_eq!(entities.len(), 2, "{entities:?}");
            assert!(entities[0].contains("activity") && !entities[0].contains("payee"));
            assert!(entities[1].contains("spending_activity_payee"));
            assert!(!sent[0].1.contains("payee"), "not an activity column");
            assert!(sent[1].1.contains(name));
        }

        // An edit and a source's upsert know nothing of the name.
        let mut edit: ActivityUpdate = serde_json::from_value(serde_json::json!({
            "id": single, "accountId": "acc-floor", "activityType": "DEPOSIT",
            "activityDate": "2024-03-01T00:00:00Z", "currency": "USD", "amount": "12.40",
            "comment": "Edited", "description": "Edited text"
        }))
        .expect("update");
        repo.update_activity(edit.clone()).await.expect("edit");
        edit.id = bulk.clone();
        repo.bulk_mutate_activities(Vec::new(), vec![edit], Vec::new())
            .await
            .expect("bulk edit");
        repo.bulk_upsert(vec![ActivityUpsert {
            id: import.clone(),
            account_id: "acc-floor".to_string(),
            asset_id: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-03-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Decimal::new(1240, 2)),
            status: None,
            notes: Some("Provider text".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("CSV".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }])
        .await
        .expect("upsert");
        assert_eq!(links(&mut conn), stored);
        assert_eq!(
            repo.imported_payee_names(&[bulk.clone(), imported[1].id.clone()])
                .expect("names"),
            HashMap::from([(bulk.clone(), "TESCO".to_string())])
        );

        // A name too long to store creates nothing.
        let too_long = "é".repeat(wealthfolio_core::activities::MAX_PAYEE_NAME_CHARS + 1);
        let before: i64 = activities::table
            .count()
            .get_result(&mut conn)
            .expect("count");
        assert!(repo
            .create_activities(vec![paid("ok", None), paid("long", Some(&too_long))])
            .await
            .is_err());
        assert!(repo
            .create_activity(paid("long", Some(&too_long)))
            .await
            .is_err());
        let after: i64 = activities::table
            .count()
            .get_result(&mut conn)
            .expect("count");
        assert_eq!(after, before);
    }

    /// The description is stored by every create path. A write that leaves it
    /// out keeps it: an edit, a bulk edit, or a source's upsert.
    #[tokio::test]
    async fn every_create_path_stores_the_description_and_writes_without_one_keep_it() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");

        // Each path assigns its own ids.
        let single = repo
            .create_activity(described_deposit("single", Some("CARD TESCO 3021")))
            .await
            .expect("single create")
            .id;
        let bulk = repo
            .bulk_mutate_activities(
                vec![described_deposit("bulk", Some("DD BRITISH GAS"))],
                Vec::new(),
                Vec::new(),
            )
            .await
            .expect("bulk create")
            .created
            .remove(0)
            .id;
        let imported = repo
            .create_activities_returning(vec![
                described_deposit("import", Some("FPI SALARY ACME")),
                described_deposit("blank", Some("  ")),
            ])
            .await
            .expect("import create");
        let (import, blank) = (imported[0].id.clone(), imported[1].id.clone());

        assert_eq!(
            stored_description(&mut conn, &single).as_deref(),
            Some("CARD TESCO 3021")
        );
        assert_eq!(
            stored_description(&mut conn, &bulk).as_deref(),
            Some("DD BRITISH GAS")
        );
        assert_eq!(
            stored_description(&mut conn, &import).as_deref(),
            Some("FPI SALARY ACME")
        );
        assert_eq!(
            stored_description(&mut conn, &blank),
            None,
            "blank means none"
        );

        let edit = |id: &str| ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: id.to_string(),
            account_id: "acc-floor".to_string(),
            asset: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-03-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(1240, 2))),
            status: None,
            needs_review: None,
            notes: Some(Some("Edited note".to_string())),
            fx_rate: None,
            metadata: None,
        };
        let updated = repo.update_activity(edit(&single)).await.expect("edit");
        assert_eq!(updated.notes.as_deref(), Some("Edited note"));
        assert_eq!(updated.description.as_deref(), Some("CARD TESCO 3021"));
        repo.bulk_mutate_activities(Vec::new(), vec![edit(&bulk)], Vec::new())
            .await
            .expect("bulk edit");
        assert_eq!(
            stored_description(&mut conn, &bulk).as_deref(),
            Some("DD BRITISH GAS")
        );

        repo.bulk_upsert(vec![ActivityUpsert {
            id: import.clone(),
            account_id: "acc-floor".to_string(),
            asset_id: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-03-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Decimal::new(1240, 2)),
            status: None,
            notes: Some("Provider text".to_string()),
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: Some("CSV".to_string()),
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }])
        .await
        .expect("upsert");
        assert_eq!(
            stored_description(&mut conn, &import).as_deref(),
            Some("FPI SALARY ACME")
        );

        // Reads carry it, and the edit's sync payload carries the stored text.
        let found = repo
            .search_activities(
                0,
                10,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(vec![single.clone()]),
                None,
            )
            .expect("search");
        assert_eq!(
            found.data[0].description.as_deref(),
            Some("CARD TESCO 3021")
        );
        assert_eq!(found.data[0].comment.as_deref(), Some("Edited note"));
        // The keyword filter reads the description as well as the note.
        let by_text = repo
            .search_activities(
                0,
                10,
                None,
                None,
                Some("TESCO".to_string()),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .expect("keyword search");
        assert_eq!(
            by_text
                .data
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            [single.as_str()]
        );
        let payloads = sync_outbox::table
            .filter(sync_outbox::entity_id.eq(&single))
            .select(sync_outbox::payload)
            .load::<String>(&mut conn)
            .expect("activity outbox");
        assert!(payloads.iter().all(|payload| {
            let payload: serde_json::Value = serde_json::from_str(payload).expect("outbox JSON");
            payload
                .get("description")
                .and_then(serde_json::Value::as_str)
                == Some("CARD TESCO 3021")
        }));
        assert!(!payloads.is_empty());
    }

    fn insert_csv_import_run(conn: &mut SqliteConnection, id: &str, summary: Option<&str>) {
        diesel::sql_query(
            "INSERT INTO import_runs (id, account_id, source_system, run_type, mode, status, \
             started_at, review_mode, summary, created_at, updated_at) \
             VALUES (?, 'acc-floor', 'csv', 'IMPORT', 'INCREMENTAL', 'APPLIED', \
             '2026-01-01T00:00:00Z', 'NEVER', ?, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind::<diesel::sql_types::Text, _>(id)
        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>, _>(summary)
        .execute(conn)
        .expect("insert import run");
    }

    /// The app writes runs through the Connect model. The flag must survive it
    /// when the run is created, completed, read back and saved again, or each
    /// new import would pass for one from before descriptions.
    #[tokio::test]
    async fn an_import_run_keeps_description_keys_through_the_app_adapter() {
        use crate::sync::ImportRunRepository;
        use wealthfolio_connect::CoreImportRunRepositoryAdapter;
        use wealthfolio_core::activities::{
            ImportRun, ImportRunMode, ImportRunRepositoryTrait, ImportRunSummary, ImportRunType,
            ReviewMode,
        };

        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer.clone());
        let runs = CoreImportRunRepositoryAdapter::new(Arc::new(ImportRunRepository::new(
            pool.clone(),
            writer,
        )));
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");

        let mut run = ImportRun::new(
            "acc-floor".to_string(),
            "CSV".to_string(),
            ImportRunType::Import,
            ImportRunMode::Incremental,
            ReviewMode::Never,
        );
        run.summary = Some(ImportRunSummary {
            description_keys: true,
            ..ImportRunSummary::default()
        });
        let run_id = run.id.clone();
        runs.create(run.clone()).await.expect("create run");
        let mut row = described_deposit("x", Some("CARD TESCO 3021"));
        row.import_run_id = Some(run_id.clone());
        let ids = vec![repo.create_activity(row).await.expect("create").id];
        let is_legacy = || {
            !repo
                .imported_before_description(&ids)
                .expect("legacy lookup")
                .is_empty()
        };
        assert!(!is_legacy(), "created");

        run.complete();
        runs.update(run).await.expect("complete run");
        assert!(!is_legacy(), "completed");
        let stored = runs.get_by_id(&run_id).expect("read").expect("run");
        runs.update(stored).await.expect("save again");
        assert!(!is_legacy(), "saved again");

        let payloads = sync_outbox::table
            .filter(sync_outbox::entity_id.eq(&run_id))
            .select(sync_outbox::payload)
            .load::<String>(&mut conn)
            .expect("run outbox");
        assert!(!payloads.is_empty());
        assert!(payloads
            .iter()
            .all(|payload| payload.contains("descriptionKeys")));
    }

    /// Only CSV rows whose import run predates `descriptionKeys`, or that have
    /// no run, as imports stored them before runs were linked, are eligible
    /// for the notes hint. The run travels with the row, so a device that
    /// upgraded after the import answers the same way, and edits keep it.
    #[tokio::test]
    async fn only_csv_rows_from_runs_without_description_keys_are_legacy() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");
        // An import by an older app, and one by this app on another device,
        // synced here after this device upgraded.
        insert_csv_import_run(&mut conn, "run-old", Some(r#"{"fetched":2,"inserted":2}"#));
        insert_csv_import_run(
            &mut conn,
            "run-new",
            Some(r#"{"fetched":1,"descriptionKeys":true}"#),
        );

        let mut ids = Vec::new();
        for (source, run) in [
            ("CSV", Some("run-old")),
            ("MANUAL", Some("run-old")),
            ("CSV", Some("run-new")),
            ("CSV", None),
            ("MANUAL", None),
        ] {
            let mut row = described_deposit("x", None);
            row.source_system = Some(source.to_string());
            row.import_run_id = run.map(str::to_string);
            ids.push(repo.create_activity(row).await.expect("create").id);
        }
        let legacy = repo
            .imported_before_description(&ids)
            .expect("legacy lookup");
        assert_eq!(legacy, HashSet::from([ids[0].clone(), ids[3].clone()]));

        // An edit changes neither answer.
        let mut edit = ActivityUpdate {
            description: None,
            unlink_transfer_pair_id: None,
            retype: false,
            unlink_transfer_group_id: None,
            split_review: None,
            id: ids[0].clone(),
            account_id: "acc-floor".to_string(),
            asset: None,
            activity_type: "DEPOSIT".to_string(),
            subtype: None,
            activity_date: "2024-03-01T00:00:00Z".to_string(),
            quantity: None,
            unit_price: None,
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: Some(Some(Decimal::new(1240, 2))),
            status: None,
            needs_review: None,
            notes: Some(Some("Edited".to_string())),
            fx_rate: None,
            metadata: None,
        };
        repo.update_activity(edit.clone()).await.expect("edit old");
        edit.id = ids[2].clone();
        repo.update_activity(edit).await.expect("edit new");
        assert_eq!(
            repo.imported_before_description(&ids)
                .expect("legacy lookup"),
            HashSet::from([ids[0].clone(), ids[3].clone()])
        );
    }

    /// The migration's outbox statement matches the events the app writes: a
    /// pending create an older app wrote, without the description, gains it.
    #[tokio::test]
    async fn the_description_migration_updates_pending_activity_events() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");
        let mut row = described_deposit("x", None);
        row.notes = Some("CARD TESCO 3021".to_string());
        let id = repo.create_activity(row).await.expect("create").id;
        // As the migration's copy leaves an imported row.
        diesel::update(activities::table.find(&id))
            .set(activities::description.eq("CARD TESCO 3021"))
            .execute(&mut conn)
            .expect("copy");
        // Apps before the field wrote no description.
        diesel::sql_query(
            "UPDATE sync_outbox SET payload = json_remove(payload, '$.description') \
             WHERE entity_id = ?",
        )
        .bind::<diesel::sql_types::Text, _>(&id)
        .execute(&mut conn)
        .expect("older app's event");

        const UP: &str =
            include_str!("../../migrations/2026-11-29-000001_activity_description/up.sql");
        diesel::sql_query(&UP[UP.find("UPDATE sync_outbox").expect("outbox update")..])
            .execute(&mut conn)
            .expect("outbox update");

        let payload: String = sync_outbox::table
            .filter(sync_outbox::entity_id.eq(&id))
            .select(sync_outbox::payload)
            .first(&mut conn)
            .expect("pending event");
        let payload: serde_json::Value = serde_json::from_str(&payload).expect("JSON");
        assert_eq!(payload["description"], "CARD TESCO 3021");
        assert_eq!(payload["notes"], "CARD TESCO 3021");
    }

    /// An edit replaces or clears the description, alone or in bulk, and syncs
    /// what it stored: a cleared one as "", which an older event cannot be
    /// mistaken for. The stored key is the import's, and stays.
    #[tokio::test]
    async fn an_edited_or_cleared_description_is_stored_and_synced_with_its_key_unchanged() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");
        let mut row = described_deposit("edited", Some("CARD TESCO 3021"));
        row.idempotency_key = Some("import-key".to_string());
        let id = repo.create_activity(row).await.expect("create").id;
        let edit = |description: &str| -> ActivityUpdate {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "accountId": "acc-floor",
                "activityType": "DEPOSIT",
                "activityDate": "2024-03-01T00:00:00Z",
                "currency": "USD",
                "description": description,
            }))
            .expect("description-only update")
        };
        let last_payload = |conn: &mut SqliteConnection| {
            let payloads = sync_outbox::table
                .filter(sync_outbox::entity_id.eq(&id))
                .select(sync_outbox::payload)
                .load::<String>(conn)
                .expect("outbox");
            payloads
                .iter()
                .map(|payload| {
                    serde_json::from_str::<serde_json::Value>(payload).expect("outbox JSON")
                })
                .max_by_key(|payload| payload["updated_at"].as_str().map(str::to_string))
                .expect("payload")
        };

        repo.update_activity(edit("Tesco")).await.expect("edit");
        let assert_stored = |description: &str| {
            let stored = repo.get_activity(&id).expect("read edited activity");
            assert_eq!(stored.description.as_deref(), Some(description));
            assert_eq!(stored.notes.as_deref(), Some("My note"));
            assert_eq!(stored.idempotency_key.as_deref(), Some("import-key"));
        };
        assert_stored("Tesco");
        assert_eq!(last_payload(&mut conn)["description"], "Tesco");

        let bulk = repo
            .bulk_mutate_activities(Vec::new(), vec![edit("Tesco Express")], Vec::new())
            .await
            .expect("bulk edit");
        assert!(bulk.errors.is_empty());
        assert_stored("Tesco Express");

        let cleared = repo
            .bulk_mutate_activities(Vec::new(), vec![edit("  ")], Vec::new())
            .await
            .expect("bulk clear")
            .updated
            .remove(0);
        assert_eq!(cleared.description, None);
        assert_eq!(cleared.idempotency_key.as_deref(), Some("import-key"));
        assert_eq!(last_payload(&mut conn)["description"], "");
        let stored = repo.get_activity(&id).expect("read bulk update");
        assert_eq!(stored.description, None);
        assert_eq!(stored.notes.as_deref(), Some("My note"));
    }

    /// A manual activity without a description still sends the field, so a
    /// receiver does not take it for an older app's create. Older apps never
    /// get it: the cloud stops their download before this sync version.
    #[tokio::test]
    async fn a_manual_activity_payload_sends_an_empty_description() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account(&mut conn, "acc-floor");
        let mut manual = described_deposit("manual", None);
        manual.source_system = None;
        let manual = repo.create_activity(manual).await.expect("create").id;

        let payloads = sync_outbox::table
            .filter(sync_outbox::entity_id.eq(&manual))
            .select(sync_outbox::payload)
            .load::<String>(&mut conn)
            .expect("activity outbox");
        assert_eq!(payloads.len(), 1);
        let payload: serde_json::Value = serde_json::from_str(&payloads[0]).expect("outbox JSON");
        assert_eq!(payload.get("description"), Some(&serde_json::Value::Null));
        assert!(payload.get("notes").is_some());
    }

    fn qa_floor_new_activity(activity_type: &str) -> NewActivity {
        NewActivity {
            payee: None,
            description: None,
            id: None,
            account_id: "acc-floor".to_string(),
            asset: None,
            activity_type: activity_type.to_string(),
            subtype: None,
            activity_date: "2024-03-01T00:00:00Z".to_string(),
            quantity: Some(Decimal::new(10, 0)),
            unit_price: Some(Decimal::new(50, 0)),
            currency: "USD".to_string(),
            fee: None,
            tax: None,
            amount: None,
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: None,
            source_system: None,
            source_record_id: None,
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
        }
    }

    /// Rows go in one insert at a time, inside the writer's transaction only:
    /// a row the database refuses must still undo the rows before it, and
    /// their sync records.
    #[tokio::test]
    async fn create_activities_keeps_nothing_when_a_later_row_fails() {
        use crate::schema::activities::dsl::activities;
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        insert_account(&mut get_connection(&pool).expect("conn"), "acc-floor");
        let deposit = |key: &str| NewActivity {
            amount: Some(Decimal::new(100, 0)),
            idempotency_key: Some(key.to_string()),
            ..qa_floor_new_activity("DEPOSIT")
        };
        let outbox_before = sync_outbox_count(&mut get_connection(&pool).expect("conn"));

        repo.create_activities(vec![deposit("a"), deposit("b"), deposit("a")])
            .await
            .expect_err("a repeated idempotency key is refused");

        let mut conn = get_connection(&pool).expect("conn");
        let count: i64 = activities
            .count()
            .get_result(&mut conn)
            .expect("count activities");
        assert_eq!(count, 0);
        assert_eq!(sync_outbox_count(&mut conn), outbox_before);
        drop(conn);

        let created = repo
            .create_activities_returning(vec![deposit("a"), deposit("b")])
            .await
            .expect("distinct keys insert");
        let mut conn = get_connection(&pool).expect("conn");
        let stored: Vec<String> = activities
            .select(crate::schema::activities::id)
            .order(crate::schema::activities::idempotency_key)
            .load(&mut conn)
            .expect("load ids");
        assert_eq!(
            stored,
            created.iter().map(|a| a.id.clone()).collect::<Vec<_>>()
        );
        assert_eq!(
            sync_outbox_count(&mut conn) - outbox_before,
            created.len() as i64
        );
    }

    #[tokio::test]
    async fn create_refuses_cost_adjustments_without_an_asset() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        insert_account(&mut get_connection(&pool).expect("conn"), "acc-floor");
        for subtype in [
            "RETURN_OF_CAPITAL",
            "Return of Capital",
            "notional-distribution",
        ] {
            let mut activity = qa_floor_new_activity("ADJUSTMENT");
            activity.subtype = Some(subtype.to_string());
            activity.amount = Some(Decimal::new(20, 0));
            let error = repo
                .create_activities(vec![activity.clone()])
                .await
                .expect_err("batch create requires an asset");
            assert!(error.to_string().contains("asset_id or symbol"));
            let error = repo
                .create_activity(activity)
                .await
                .expect_err("single create requires an asset");
            assert!(error.to_string().contains("asset_id or symbol"));
        }
        use crate::schema::activities::dsl::activities;
        let count: i64 = activities
            .count()
            .get_result(&mut get_connection(&pool).expect("conn"))
            .expect("count activities");
        assert_eq!(count, 0);
    }

    /// The repository floor: a POSTED cash-bearing row with no amount and no
    /// review flag must be refused at every write door - it would book zero
    /// cash silently (the CSV-import bypass class, PR #1571).
    #[tokio::test]
    async fn create_refuses_posted_cash_row_without_amount_or_flag() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-floor");
        }

        let bare_trade = qa_floor_new_activity("BUY");
        let error = repo
            .create_activities(vec![bare_trade.clone()])
            .await
            .expect_err("silent-zero trade must be refused");
        assert!(error.to_string().contains("flagged for review"));

        let error = repo
            .create_activity(bare_trade)
            .await
            .expect_err("single-create door enforces the same floor");
        assert!(error.to_string().contains("flagged for review"));

        let error = repo
            .bulk_mutate_activities(
                vec![qa_floor_new_activity("DEPOSIT")],
                Vec::new(),
                Vec::new(),
            )
            .await
            .expect_err("bulk-mutate create door enforces the same floor");
        assert!(error.to_string().contains("flagged for review"));
    }

    #[tokio::test]
    async fn create_allows_flagged_missing_amount_and_security_transfers() {
        let (pool, writer, _dir) = setup_db();
        let repo = ActivityRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account(&mut conn, "acc-floor");
            diesel::insert_into(assets::table)
                .values((
                    assets::id.eq("asset-floor".to_string()),
                    assets::kind.eq("INVESTMENT".to_string()),
                    assets::is_active.eq(1),
                    assets::quote_mode.eq("MANUAL".to_string()),
                    assets::quote_ccy.eq("USD".to_string()),
                    assets::created_at.eq("2024-01-15T00:00:00+00:00".to_string()),
                    assets::updated_at.eq("2024-01-15T00:00:00+00:00".to_string()),
                ))
                .execute(&mut conn)
                .expect("insert asset");
        }

        // Flagged missing amount: legal (the review queue owns it).
        let mut flagged = qa_floor_new_activity("SELL");
        flagged.needs_review = Some(true);
        assert_eq!(
            repo.create_activities(vec![flagged])
                .await
                .expect("flagged row is legal"),
            1
        );

        // Security transfer: lot-only, exempt from the amount requirement.
        let mut transfer = qa_floor_new_activity("TRANSFER_IN");
        transfer.asset = Some(wealthfolio_core::activities::AssetResolutionInput {
            id: Some("asset-floor".to_string()),
            ..Default::default()
        });
        assert_eq!(
            repo.create_activities(vec![transfer])
                .await
                .expect("security transfer with no amount is legal"),
            1
        );
    }
}
