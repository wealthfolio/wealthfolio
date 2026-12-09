use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::{Bool, Text};
use diesel::sqlite::SqliteConnection;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write;
use std::str::FromStr;
use std::sync::Mutex;
use wealthfolio_connect::broker::CONNECT_BROKER_ACCOUNT_PROVIDER;
use wealthfolio_core::activities::stored_type_override;
use wealthfolio_core::errors::{DatabaseError, Error};
use wealthfolio_core::sync::{should_apply_lww, SyncEntity, SyncOperation};
use wealthfolio_core::Result;

use crate::activities::{
    activity_update_invalidates_spending_splits, parse_db_datetime, same_decimal, ActivityDB,
};
use crate::errors::StorageError;
use crate::schema::{
    activities, spending_activity_splits, sync_applied_events, sync_entity_metadata,
};
use crate::sync::app_sync::{SyncAppliedEventDB, SyncEntityMetadataDB};
use crate::sync::OutboxWriteRequest;

const ENTITY_ID_PREFIX: &str = "broker_activity_patch:";

pub(crate) struct BrokerActivityAccount {
    pub account_id: String,
    pub provider_account_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrokerActivityIdentity {
    pub source_system: String,
    pub provider_account_id: String,
    pub source_record_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrokerActivityUserPatchPayload {
    #[serde(alias = "source_system")]
    pub source_system: String,
    #[serde(alias = "provider_account_id")]
    pub provider_account_id: String,
    #[serde(alias = "source_record_id")]
    pub source_record_id: String,
    #[serde(
        default,
        alias = "account_lifetime_id",
        skip_serializing_if = "Option::is_none"
    )]
    pub account_lifetime_id: Option<String>,
    pub overlay: BrokerActivityUserOverlay,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrokerActivityUserOverlay {
    pub notes: Option<String>,
    #[serde(default)]
    #[serde(alias = "activity_type_override")]
    pub activity_type_override: Option<String>,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    #[serde(alias = "needs_review")]
    pub needs_review: bool,
    /// The activity's date and amounts as the user left them, sent only by an
    /// edit that changed them. Without them the receiver keeps its own, as it
    /// does for versions that synced only the fields above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub economics: Option<BrokerActivityUserEconomics>,
}

/// A broker activity's date and amounts, as stored. Sent in full once any of
/// them changed: a field the user cleared arrives as null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BrokerActivityUserEconomics {
    pub activity_date: String,
    pub quantity: Option<String>,
    pub unit_price: Option<String>,
    pub amount: Option<String>,
    pub fee: Option<String>,
    pub tax: Option<String>,
    pub currency: String,
    pub fx_rate: Option<String>,
}

impl BrokerActivityUserEconomics {
    /// The economics an edit changed, by value: the edit form sends every field
    /// back, so "50" may return as "50.00" and the date in another format.
    fn changed_by(before: &ActivityDB, after: &ActivityDB) -> Option<Self> {
        let same_date = match (
            parse_db_datetime(&before.activity_date),
            parse_db_datetime(&after.activity_date),
        ) {
            (Some(before), Some(after)) => before == after,
            _ => before.activity_date == after.activity_date,
        };
        let unchanged = same_date
            && before.currency == after.currency
            && [
                (&before.quantity, &after.quantity),
                (&before.unit_price, &after.unit_price),
                (&before.amount, &after.amount),
                (&before.fee, &after.fee),
                (&before.tax, &after.tax),
                (&before.fx_rate, &after.fx_rate),
            ]
            .into_iter()
            .all(|(before, after)| same_decimal(before.as_deref(), after.as_deref()));
        (!unchanged).then(|| Self::of(after))
    }

    fn of(activity: &ActivityDB) -> Self {
        Self {
            activity_date: activity.activity_date.clone(),
            quantity: activity.quantity.clone(),
            unit_price: activity.unit_price.clone(),
            amount: activity.amount.clone(),
            fee: activity.fee.clone(),
            tax: activity.tax.clone(),
            currency: activity.currency.clone(),
            fx_rate: activity.fx_rate.clone(),
        }
    }

    /// Rejects a date or amount this device couldn't read back.
    fn validate(&self) -> Result<()> {
        let invalid = |field: &str| {
            Error::Database(DatabaseError::Internal(format!(
                "Invalid broker activity user patch {field}"
            )))
        };
        if parse_db_datetime(&self.activity_date).is_none() {
            return Err(invalid("date"));
        }
        if self.currency.trim().is_empty() {
            return Err(invalid("currency"));
        }
        for (field, value) in [
            ("quantity", &self.quantity),
            ("unit price", &self.unit_price),
            ("amount", &self.amount),
            ("fee", &self.fee),
            ("tax", &self.tax),
            ("fx rate", &self.fx_rate),
        ] {
            if let Some(value) = value {
                if Decimal::from_str(value).is_err() {
                    return Err(invalid(field));
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BrokerActivityUserPatchApplyOutcome {
    Applied,
    MissingTarget,
    RetiredLifetime,
}

#[derive(Debug, Clone)]
struct PendingBrokerActivityUserPatch {
    entity_id: String,
    event_id: String,
    payload: BrokerActivityUserPatchPayload,
    client_timestamp: String,
    seq: i64,
    op: SyncOperation,
}

/// Pending edits for one profile/database, retained across writer recreation.
#[derive(Default)]
pub(crate) struct BrokerActivityPatchQueue(Mutex<HashMap<String, PendingBrokerActivityUserPatch>>);

impl BrokerActivityPatchQueue {
    /// Discard edits when the owning profile is deleted or its database is replaced.
    pub(crate) fn clear(&self) {
        drop(self.take());
    }

    /// Temporarily set edits aside while a replacement database is opened.
    pub(crate) fn take(&self) -> Self {
        let mut pending = self
            .0
            .lock()
            .expect("pending broker activity patch lock poisoned");
        Self(Mutex::new(std::mem::take(&mut *pending)))
    }

    /// Copy of the pending patches, to put back with `restore` when a
    /// transaction that queued more of them rolls back.
    pub(crate) fn snapshot(&self) -> Self {
        let pending = self
            .0
            .lock()
            .expect("pending broker activity patch lock poisoned");
        Self(Mutex::new(pending.clone()))
    }

    /// Restore the original database's edits after rolling back a replacement.
    /// Call only while its writer is stopped, or from the writer job whose
    /// rolled-back transaction queued the edits being dropped.
    pub(crate) fn restore(&self, previous: Self) {
        *self
            .0
            .lock()
            .expect("pending broker activity patch lock poisoned") = previous
            .0
            .into_inner()
            .expect("pending broker activity patch lock poisoned");
    }
}

pub(crate) fn broker_activity_identity(
    source_system: Option<&str>,
    provider_account_id: Option<&str>,
    source_record_id: Option<&str>,
) -> Option<BrokerActivityIdentity> {
    let source_system = normalize_source_system(source_system?)?;
    if matches!(source_system.as_str(), "MANUAL" | "CSV") {
        return None;
    }

    Some(BrokerActivityIdentity {
        source_system,
        provider_account_id: normalize_required(provider_account_id?)?,
        source_record_id: normalize_required(source_record_id?)?,
    })
}

#[cfg(test)]
pub(crate) fn broker_activity_user_patch_entity_id(identity: &BrokerActivityIdentity) -> String {
    scoped_patch_id(identity, None)
}

fn scoped_patch_id(identity: &BrokerActivityIdentity, account_id: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hash_component(&mut hasher, &identity.source_system);
    hash_component(&mut hasher, &identity.provider_account_id);
    hash_component(&mut hasher, &identity.source_record_id);
    if let Some(account_id) = account_id {
        hash_component(&mut hasher, account_id);
    }
    let digest = hasher.finalize();
    format!("{ENTITY_ID_PREFIX}{}", hex_prefix(&digest, 32))
}

pub(crate) fn broker_activity_user_patch_request(
    conn: &mut SqliteConnection,
    before: &ActivityDB,
    activity: &ActivityDB,
    origin_account_id: &str,
    identity: BrokerActivityIdentity,
) -> Result<OutboxWriteRequest> {
    let restored = crate::accounts::lifecycle::is_restored_account(conn, origin_account_id)?;
    let payload = BrokerActivityUserPatchPayload {
        source_system: identity.source_system.clone(),
        provider_account_id: identity.provider_account_id.clone(),
        source_record_id: identity.source_record_id.clone(),
        account_lifetime_id: restored.then(|| origin_account_id.to_owned()),
        overlay: BrokerActivityUserOverlay {
            notes: activity.notes.clone(),
            activity_type_override: normalize_optional(activity.activity_type_override.as_deref()),
            subtype: normalize_optional(activity.subtype.as_deref()),
            needs_review: activity.needs_review != 0,
            economics: BrokerActivityUserEconomics::changed_by(before, activity),
        },
    };

    Ok(OutboxWriteRequest::new(
        SyncEntity::BrokerActivityUserPatch,
        scoped_patch_id(&identity, payload.account_lifetime_id.as_deref()),
        SyncOperation::Update,
        serde_json::to_value(payload)?,
    ))
}

pub(crate) fn broker_activity_user_overlay_changed(
    before: &ActivityDB,
    after: &ActivityDB,
) -> bool {
    before.notes != after.notes
        || normalize_optional(before.activity_type_override.as_deref())
            != normalize_optional(after.activity_type_override.as_deref())
        || normalize_optional(before.subtype.as_deref())
            != normalize_optional(after.subtype.as_deref())
        || before.needs_review != after.needs_review
        || BrokerActivityUserEconomics::changed_by(before, after).is_some()
}

pub(crate) fn parse_broker_activity_user_patch_payload(
    payload: &serde_json::Value,
) -> Result<BrokerActivityUserPatchPayload> {
    // serde's message quotes the offending value, which may be an amount.
    let mut parsed = serde_json::from_value::<BrokerActivityUserPatchPayload>(payload.clone())
        .map_err(|_| {
            Error::Database(DatabaseError::Internal(
                "Invalid broker activity user patch payload".to_string(),
            ))
        })?;
    let Some(identity) = broker_activity_identity(
        Some(&parsed.source_system),
        Some(&parsed.provider_account_id),
        Some(&parsed.source_record_id),
    ) else {
        return Err(Error::Database(DatabaseError::Internal(
            "Invalid broker activity user patch identity".to_string(),
        )));
    };

    parsed.source_system = identity.source_system;
    parsed.provider_account_id = identity.provider_account_id;
    parsed.source_record_id = identity.source_record_id;
    parsed.overlay.activity_type_override =
        stored_type_override(parsed.overlay.activity_type_override.as_deref());
    parsed.overlay.subtype = normalize_optional(parsed.overlay.subtype.as_deref());
    if let Some(economics) = &parsed.overlay.economics {
        economics.validate()?;
    }
    Ok(parsed)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_broker_activity_user_patch_tx(
    conn: &mut SqliteConnection,
    pending: &BrokerActivityPatchQueue,
    entity_id: &str,
    event_id: &str,
    payload_json: &serde_json::Value,
    client_timestamp: &str,
    seq: i64,
    op: SyncOperation,
) -> Result<BrokerActivityUserPatchApplyOutcome> {
    let payload = parse_broker_activity_user_patch_payload(payload_json)?;
    let outcome = apply_broker_activity_user_patch_payload_tx(
        conn,
        entity_id,
        payload.clone(),
        client_timestamp,
    )?;
    if outcome == BrokerActivityUserPatchApplyOutcome::MissingTarget {
        defer_broker_activity_user_patch(
            pending,
            entity_id,
            event_id,
            payload,
            client_timestamp,
            seq,
            op,
        );
    }
    Ok(outcome)
}

pub(crate) fn apply_pending_broker_activity_user_patches_tx(
    conn: &mut SqliteConnection,
    queue: &BrokerActivityPatchQueue,
) -> Result<usize> {
    let pending = {
        let guard = queue
            .0
            .lock()
            .expect("pending broker activity patch lock poisoned");
        guard.values().cloned().collect::<Vec<_>>()
    };

    let mut applied_entity_ids = Vec::new();
    for patch in pending {
        if apply_broker_activity_user_patch_payload_tx(
            conn,
            &patch.entity_id,
            patch.payload.clone(),
            &patch.client_timestamp,
        )? != BrokerActivityUserPatchApplyOutcome::MissingTarget
        {
            record_applied_broker_activity_patch_tx(conn, &patch)?;
            applied_entity_ids.push(patch.entity_id);
        }
    }

    if !applied_entity_ids.is_empty() {
        let mut guard = queue
            .0
            .lock()
            .expect("pending broker activity patch lock poisoned");
        for entity_id in &applied_entity_ids {
            guard.remove(entity_id);
        }
    }

    Ok(applied_entity_ids.len())
}

fn apply_broker_activity_user_patch_payload_tx(
    conn: &mut SqliteConnection,
    entity_id: &str,
    payload: BrokerActivityUserPatchPayload,
    client_timestamp: &str,
) -> Result<BrokerActivityUserPatchApplyOutcome> {
    let identity = broker_activity_identity(
        Some(&payload.source_system),
        Some(&payload.provider_account_id),
        Some(&payload.source_record_id),
    )
    .ok_or_else(|| {
        Error::Database(DatabaseError::Internal(
            "Invalid broker activity user patch identity".to_string(),
        ))
    })?;
    let expected_entity_id = scoped_patch_id(&identity, payload.account_lifetime_id.as_deref());
    if expected_entity_id != entity_id {
        return Err(Error::Database(DatabaseError::Internal(format!(
            "Broker activity user patch entity_id '{}' does not match payload identity '{}'",
            entity_id, expected_entity_id
        ))));
    }

    use crate::accounts::lifecycle::latest_lifetime;
    // Activity source labels can differ from the account provider used by Connect.
    // Resolve even when the account row is gone and only its lifecycle remains.
    let mut latest = latest_lifetime(
        conn,
        CONNECT_BROKER_ACCOUNT_PROVIDER,
        &identity.provider_account_id,
    )?;
    if latest.is_none() && identity.source_system != CONNECT_BROKER_ACCOUNT_PROVIDER {
        latest = latest_lifetime(conn, &identity.source_system, &identity.provider_account_id)?;
    }
    match (latest, payload.account_lifetime_id.as_deref()) {
        (Some(current), Some(scoped)) if current.account_id == scoped && !current.is_deleted => {}
        (Some(current), None) if current.is_deleted || current.epoch > 1 => {
            return Ok(BrokerActivityUserPatchApplyOutcome::RetiredLifetime);
        }
        (None, Some(_)) => return Ok(BrokerActivityUserPatchApplyOutcome::MissingTarget),
        (Some(current), Some(scoped)) => {
            return if crate::accounts::lifecycle::retired_account(conn, scoped)?
                || current.account_id == scoped
            {
                Ok(BrokerActivityUserPatchApplyOutcome::RetiredLifetime)
            } else {
                Ok(BrokerActivityUserPatchApplyOutcome::MissingTarget)
            };
        }
        (_, None) => {}
    }

    let activity_id = activities::table
        .filter(
            sql::<Bool>("UPPER(TRIM(COALESCE(activities.source_system, ''))) = ")
                .bind::<Text, _>(payload.source_system.clone()),
        )
        .filter(activities::source_record_id.eq(Some(payload.source_record_id.clone())))
        .filter(
            sql::<Bool>(
                "EXISTS (
                    SELECT 1 FROM accounts AS current_accounts
                    WHERE current_accounts.id = activities.account_id
                      AND TRIM(COALESCE(current_accounts.provider_account_id, '')) = ",
            )
            .bind::<Text, _>(payload.provider_account_id.clone())
            .sql(
                "
                ) OR EXISTS (
                    SELECT 1
                    FROM import_runs AS broker_import_runs
                    JOIN accounts AS import_accounts
                      ON import_accounts.id = broker_import_runs.account_id
                    WHERE broker_import_runs.id = activities.import_run_id
                      AND TRIM(COALESCE(import_accounts.provider_account_id, '')) = ",
            )
            .bind::<Text, _>(payload.provider_account_id.clone())
            .sql(")"),
        )
        .select(activities::id)
        .first::<String>(conn)
        .optional()
        .map_err(StorageError::from)?;

    let Some(activity_id) = activity_id else {
        return Ok(BrokerActivityUserPatchApplyOutcome::MissingTarget);
    };
    let before = activities::table
        .find(&activity_id)
        .first::<ActivityDB>(conn)
        .map_err(StorageError::from)?;

    diesel::update(activities::table.find(&activity_id))
        .set((
            activities::notes.eq(payload.overlay.notes),
            activities::activity_type_override.eq(payload.overlay.activity_type_override),
            activities::subtype.eq(payload.overlay.subtype),
            activities::needs_review.eq(if payload.overlay.needs_review { 1 } else { 0 }),
            activities::is_user_modified.eq(1),
            activities::updated_at.eq(client_timestamp),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    if let Some(economics) = payload.overlay.economics {
        diesel::update(activities::table.find(&activity_id))
            .set((
                activities::activity_date.eq(economics.activity_date),
                activities::quantity.eq(economics.quantity),
                activities::unit_price.eq(economics.unit_price),
                activities::amount.eq(economics.amount),
                activities::fee.eq(economics.fee),
                activities::tax.eq(economics.tax),
                activities::currency.eq(economics.currency),
                activities::fx_rate.eq(economics.fx_rate),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;
    }

    // As a local edit does, a new amount, type or subtype drops the activity's
    // spending splits. They are this device's own: broker activity splits don't sync.
    let after = activities::table
        .find(&activity_id)
        .first::<ActivityDB>(conn)
        .map_err(StorageError::from)?;
    if activity_update_invalidates_spending_splits(&before, &after) {
        diesel::delete(
            spending_activity_splits::table
                .filter(spending_activity_splits::activity_id.eq(&activity_id)),
        )
        .execute(conn)
        .map_err(StorageError::from)?;
    }

    Ok(BrokerActivityUserPatchApplyOutcome::Applied)
}

fn defer_broker_activity_user_patch(
    queue: &BrokerActivityPatchQueue,
    entity_id: &str,
    event_id: &str,
    payload: BrokerActivityUserPatchPayload,
    client_timestamp: &str,
    seq: i64,
    op: SyncOperation,
) {
    let mut guard = queue
        .0
        .lock()
        .expect("pending broker activity patch lock poisoned");
    let should_replace = guard.get(entity_id).is_none_or(|existing| {
        should_apply_lww(
            &existing.client_timestamp,
            &existing.event_id,
            client_timestamp,
            event_id,
        )
    });
    if !should_replace {
        return;
    }
    // A newer edit that left the amounts alone keeps the ones still waiting.
    let mut payload = payload;
    if payload.overlay.economics.is_none() {
        payload.overlay.economics = guard
            .get(entity_id)
            .and_then(|existing| existing.payload.overlay.economics.clone());
    }

    guard.insert(
        entity_id.to_string(),
        PendingBrokerActivityUserPatch {
            entity_id: entity_id.to_string(),
            event_id: event_id.to_string(),
            payload,
            client_timestamp: client_timestamp.to_string(),
            seq,
            op,
        },
    );
}

fn record_applied_broker_activity_patch_tx(
    conn: &mut SqliteConnection,
    patch: &PendingBrokerActivityUserPatch,
) -> Result<()> {
    let entity_db = sync_enum_to_db(&SyncEntity::BrokerActivityUserPatch)?;
    let op_db = sync_enum_to_db(&patch.op)?;

    diesel::insert_into(sync_entity_metadata::table)
        .values(SyncEntityMetadataDB {
            entity: entity_db.clone(),
            entity_id: patch.entity_id.clone(),
            last_event_id: patch.event_id.clone(),
            last_client_timestamp: patch.client_timestamp.clone(),
            last_op: op_db.clone(),
            last_seq: patch.seq,
        })
        .on_conflict((
            sync_entity_metadata::entity,
            sync_entity_metadata::entity_id,
        ))
        .do_update()
        .set((
            sync_entity_metadata::last_event_id.eq(patch.event_id.clone()),
            sync_entity_metadata::last_client_timestamp.eq(patch.client_timestamp.clone()),
            sync_entity_metadata::last_op.eq(op_db),
            sync_entity_metadata::last_seq.eq(patch.seq),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;

    diesel::insert_into(sync_applied_events::table)
        .values(SyncAppliedEventDB {
            event_id: patch.event_id.clone(),
            seq: patch.seq,
            entity: entity_db,
            entity_id: patch.entity_id.clone(),
            applied_at: chrono::Utc::now().to_rfc3339(),
        })
        .on_conflict(sync_applied_events::event_id)
        .do_nothing()
        .execute(conn)
        .map_err(StorageError::from)?;

    Ok(())
}

fn sync_enum_to_db<T: serde::Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?.trim_matches('"').to_string())
}

fn normalize_source_system(value: &str) -> Option<String> {
    normalize_required(value).map(|source| source.to_ascii_uppercase())
}

fn normalize_required(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value.and_then(normalize_required)
}

fn hash_component(hasher: &mut Sha256, value: &str) {
    hasher.update(value.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(value.as_bytes());
    hasher.update(b";");
}

fn hex_prefix(bytes: &[u8], chars: usize) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut out, "{byte:02x}").expect("hex formatting should not fail");
    }
    out.truncate(chars);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_patch_error_leaves_the_amount_out() {
        let payload = serde_json::json!({
            "sourceSystem": "SNAPTRADE",
            "providerAccountId": "provider-account-1",
            "sourceRecordId": "record-1",
            "overlay": {
                "notes": null,
                "economics": {
                    "activityDate": "2026-01-01T00:00:00Z",
                    "amount": 54.25,
                    "currency": "USD"
                }
            }
        });

        let error = parse_broker_activity_user_patch_payload(&payload)
            .expect_err("a number where a string belongs is refused");

        assert!(!error.to_string().contains("54.25"));
    }
    #[test]
    fn an_unscoped_patch_with_a_different_source_cannot_target_a_restored_lifetime() {
        use crate::db::{create_pool, get_connection, run_migrations, TestDir};
        use crate::schema::broker_account_lifecycles as lifetimes;

        let dir = TestDir::new();
        let db_path = dir.path().join("patch.sqlite");
        let db_path = db_path.to_str().unwrap();
        run_migrations(db_path).unwrap();
        let pool = create_pool(db_path).unwrap();
        let mut conn = get_connection(&pool).unwrap();
        diesel::insert_into(lifetimes::table)
            .values((
                lifetimes::account_id.eq("restored-account"),
                lifetimes::provider.eq("SNAPTRADE"),
                lifetimes::provider_account_id.eq("provider-account-1"),
                lifetimes::epoch.eq(2),
                lifetimes::is_deleted.eq(false),
                lifetimes::name.eq("Brokerage"),
                lifetimes::account_type.eq("SECURITIES"),
                lifetimes::currency.eq("USD"),
                lifetimes::tracking_mode.eq("TRANSACTIONS"),
            ))
            .execute(&mut conn)
            .unwrap();

        let mut payload = serde_json::json!({
            "sourceSystem": "PLAID",
            "providerAccountId": "provider-account-1",
            "sourceRecordId": "record-1",
            "overlay": { "notes": "Delayed broker edit" }
        });
        let identity =
            broker_activity_identity(Some("PLAID"), Some("provider-account-1"), Some("record-1"))
                .unwrap();
        let queue = BrokerActivityPatchQueue::default();
        let apply = |conn: &mut SqliteConnection, id: &str, payload: &serde_json::Value| {
            apply_broker_activity_user_patch_tx(
                conn,
                &queue,
                id,
                "event",
                payload,
                "2099-01-01T00:00:00Z",
                1,
                SyncOperation::Update,
            )
            .unwrap()
        };
        assert_eq!(
            apply(
                &mut conn,
                &broker_activity_user_patch_entity_id(&identity),
                &payload
            ),
            BrokerActivityUserPatchApplyOutcome::RetiredLifetime,
        );
        assert!(queue.0.lock().unwrap().is_empty());

        payload["accountLifetimeId"] = serde_json::json!("restored-account");
        assert_eq!(
            apply(
                &mut conn,
                &scoped_patch_id(&identity, Some("restored-account")),
                &payload
            ),
            BrokerActivityUserPatchApplyOutcome::MissingTarget,
        );
        assert_eq!(queue.0.lock().unwrap().len(), 1);
    }
}
