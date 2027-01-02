//! Storage adapter for spending::recurring: the user's decisions about
//! recurring payments. The payee has no foreign key, so a write that selects
//! one checks, in its own transaction, that it exists.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Days, NaiveDate, Utc};
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::activities::ActivityDB;
use crate::db::{get_connection, write_actor::DbWriteTx, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::schema::{activities, app_settings, spending_activity_payees, spending_subscriptions};
use crate::spending::payees::{
    find_link, load_directory, require_payee, save_link, ActivityPayeeDB,
};
use rust_decimal::Decimal;
use wealthfolio_core::activities::{Activity, ACTIVITY_TYPE_TRANSFER_IN};
use wealthfolio_core::errors::ValidationError;
use wealthfolio_core::fx::currency::currency_minor_unit;
use wealthfolio_core::portfolio::economic_events::ActivityEconomicsResolver;
use wealthfolio_core::settings::SETTING_TIMEZONE;
use wealthfolio_core::sync::SyncEntity;
use wealthfolio_core::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};
use wealthfolio_spending::payees::PayeeDirectory;
use wealthfolio_spending::recurring::{
    member_of, resolve_subscriptions, Cadence, NewSubscription, Payment, PaymentDirection,
    ResolvedSubscription, SavedSchedule, Subscription, SubscriptionRepositoryTrait,
    SubscriptionStatus, UpdateSubscription,
};

#[derive(Queryable, Selectable, Insertable, AsChangeset, Serialize, Deserialize, Debug, Clone)]
#[diesel(table_name = crate::schema::spending_subscriptions)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionDB {
    pub id: String,
    pub payee_id: String,
    pub direction: String,
    pub currency: String,
    pub cadence: String,
    pub anchor_date: String,
    pub expected_amount: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub varies: bool,
}

impl crate::sync::SyncOutboxModel for SubscriptionDB {
    const ENTITY: SyncEntity = SyncEntity::SpendingSubscription;
    fn sync_entity_id(&self) -> &str {
        &self.id
    }
}

impl SubscriptionDB {
    /// None for a value this app does not know.
    fn read(self) -> Option<Subscription> {
        let instant = |text: &str| {
            DateTime::parse_from_rfc3339(text)
                .map(|instant| instant.with_timezone(&Utc))
                .unwrap_or_default()
        };
        Some(Subscription {
            direction: PaymentDirection::try_parse(&self.direction)?,
            cadence: Cadence::try_parse(&self.cadence)?,
            anchor_date: self.anchor_date.parse().ok()?,
            expected_amount: self.expected_amount.parse().ok()?,
            status: SubscriptionStatus::try_parse(&self.status)?,
            created_at: instant(&self.created_at),
            updated_at: instant(&self.updated_at),
            id: self.id,
            payee_id: self.payee_id,
            currency: self.currency,
            varies: self.varies,
        })
    }
}

impl From<&Subscription> for SubscriptionDB {
    fn from(subscription: &Subscription) -> Self {
        Self {
            id: subscription.id.clone(),
            payee_id: subscription.payee_id.clone(),
            direction: subscription.direction.as_str().to_string(),
            currency: subscription.currency.clone(),
            cadence: subscription.cadence.as_str().to_string(),
            anchor_date: subscription.anchor_date.to_string(),
            expected_amount: subscription.expected_amount.normalize().to_string(),
            status: subscription.status.as_str().to_string(),
            created_at: subscription.created_at.to_rfc3339(),
            updated_at: subscription.updated_at.to_rfc3339(),
            varies: subscription.varies,
        }
    }
}

fn load(conn: &mut SqliteConnection) -> wealthfolio_core::Result<Vec<Subscription>> {
    let rows = spending_subscriptions::table
        .select(SubscriptionDB::as_select())
        .load::<SubscriptionDB>(conn)
        .map_err(StorageError::from)?;
    Ok(rows.into_iter().filter_map(SubscriptionDB::read).collect())
}

fn require(subscriptions: Vec<Subscription>, id: &str) -> wealthfolio_core::Result<Subscription> {
    subscriptions
        .into_iter()
        .find(|subscription| subscription.id == id)
        .ok_or_else(|| {
            ValidationError::InvalidInput("Subscription no longer exists".to_string()).into()
        })
}

fn save_changed(
    tx: &mut DbWriteTx<'_>,
    subscription: &Subscription,
) -> wealthfolio_core::Result<()> {
    let row = SubscriptionDB::from(subscription);
    diesel::update(spending_subscriptions::table.find(&row.id))
        .set(&row)
        .execute(tx.conn())
        .map_err(StorageError::from)?;
    tx.update(&row)?;
    Ok(())
}

/// Pauses the active subscription a transaction paid before it was linked as
/// a transfer, as the recurring view counted it: the one it was kept with, or
/// the one that counted it by its expected amount and date. A payment kept
/// with a duplicate counts for the one the view shows. Without it they would
/// count, and be late, for a payment that was a transfer. Another recurring
/// payment of the same payee, such as a fee or a salary, is left alone. The
/// user can resume them; paused, cancelled and dismissed ones are left as
/// they are.
pub(crate) fn pause_paid_by_transfer_tx(
    tx: &mut DbWriteTx<'_>,
    link: &ActivityPayeeDB,
) -> wealthfolio_core::Result<()> {
    let active = SubscriptionStatus::Active.as_str();
    // Whatever their status, as the recurring view gives a payment to one.
    let saved = spending_subscriptions::table
        .select(SubscriptionDB::as_select())
        .load::<SubscriptionDB>(tx.conn())
        .map_err(StorageError::from)?;
    if !saved.iter().any(|row| row.status == active) {
        return Ok(());
    }
    let payees = load_directory(tx.conn())?;
    let shown = resolve_subscriptions(
        saved
            .iter()
            .cloned()
            .filter_map(SubscriptionDB::read)
            .collect(),
        &payees,
    );
    // One the view does not show, as its payee is unknown here, is still the
    // one the payment was kept with.
    let pinned = link.subscription_id.as_deref().and_then(|id| {
        kept_as(&shown, id).or_else(|| saved.iter().any(|row| row.id == id).then_some(id))
    });
    let paid = match pinned {
        Some(id) => Some(id.to_string()),
        None => match link.payee_id.as_deref() {
            Some(payee_id) => paid_by_amount(tx, link, payee_id, &payees, &shown)?,
            None => None,
        },
    };
    let Some(paid) = paid else {
        return Ok(());
    };
    let Some(mut row) = saved
        .into_iter()
        .find(|row| row.id == paid && row.status == active)
    else {
        return Ok(());
    };
    row.status = SubscriptionStatus::Paused.as_str().to_string();
    row.updated_at = Utc::now().to_rfc3339();
    diesel::update(spending_subscriptions::table.find(&row.id))
        .set(&row)
        .execute(tx.conn())
        .map_err(StorageError::from)?;
    tx.update(&row)?;
    Ok(())
}

/// The subscription the recurring view shows for this one: itself, or the
/// one it is a duplicate of.
fn kept_as<'a>(shown: &'a [ResolvedSubscription], id: &str) -> Option<&'a str> {
    shown
        .iter()
        .find(|resolved| {
            resolved.subscription.id == id
                || resolved
                    .duplicates
                    .iter()
                    .any(|duplicate| duplicate.id == id)
        })
        .map(|resolved| resolved.subscription.id.as_str())
}

/// The subscription of the payment's payee, direction and currency that the
/// recurring view counts it for by its expected amount and date. Where more
/// than one could, the view's own allocation among the payee's payments
/// around it decides. A payment at a new price, which the view can also
/// count, is counted for none.
fn paid_by_amount(
    tx: &mut DbWriteTx<'_>,
    link: &ActivityPayeeDB,
    payee_id: &str,
    payees: &PayeeDirectory,
    shown: &[ResolvedSubscription],
) -> wealthfolio_core::Result<Option<String>> {
    let Some(paid_payee) = payees.canonical_id(payee_id) else {
        return Ok(None);
    };
    let activity: Activity = activities::table
        .find(&link.activity_id)
        .select(ActivityDB::as_select())
        .first::<ActivityDB>(tx.conn())
        .map_err(StorageError::from)?
        .into();
    let direction = match activity.activity_type.as_str() {
        ACTIVITY_TYPE_TRANSFER_IN => PaymentDirection::Inflow,
        _ => PaymentDirection::Outflow,
    };
    // The day and amount the recurring view counts the payment by.
    let timezone = app_settings::table
        .find(SETTING_TIMEZONE)
        .select(app_settings::setting_value)
        .first::<String>(tx.conn())
        .optional()
        .map_err(StorageError::from)?
        .unwrap_or_default();
    let timezone = parse_user_timezone_or_default(&timezone);
    let date = activity_date_in_tz(activity.activity_date, timezone);
    let amount = cash_effect(&activity);
    let series: Vec<&Subscription> = shown
        .iter()
        .map(|resolved| &resolved.subscription)
        .filter(|subscription| {
            subscription.payee_id == paid_payee
                && subscription.direction == direction
                && subscription.currency == activity.currency
        })
        .collect();
    let fitting: Vec<&Subscription> = series
        .iter()
        .copied()
        .filter(|subscription| subscription.fits(date, amount))
        .collect();
    match fitting.as_slice() {
        [] => return Ok(None),
        [only] => return Ok(Some(only.id.clone())),
        _ => {}
    }
    // A payment within a cadence's tolerance of a slot the leg is near can
    // take it first.
    let reach = fitting
        .iter()
        .map(|subscription| 2 * subscription.cadence.tolerance())
        .max()
        .unwrap_or_default();
    let (from, until) = (
        date.checked_sub_days(Days::new(reach)).unwrap_or(date),
        date.checked_add_days(Days::new(reach)).unwrap_or(date),
    );
    // A day more each side, as the stored instant is in UTC.
    let stored = |day: NaiveDate, days: i64| (day + chrono::Duration::days(days)).to_string();
    let group: Vec<String> = payees
        .group(paid_payee)
        .into_iter()
        .map(str::to_string)
        .collect();
    let nearby = activities::table
        .inner_join(
            spending_activity_payees::table
                .on(spending_activity_payees::activity_id.eq(activities::id)),
        )
        .filter(spending_activity_payees::payee_id.eq_any(&group))
        .filter(activities::currency.eq(&activity.currency))
        .filter(activities::activity_date.ge(stored(from, -1)))
        .filter(activities::activity_date.lt(stored(until, 2)))
        .select((
            ActivityDB::as_select(),
            spending_activity_payees::subscription_id,
        ))
        .load::<(ActivityDB, Option<String>)>(tx.conn())
        .map_err(StorageError::from)?;
    let payments: Vec<Payment> = nearby
        .into_iter()
        .filter_map(|(row, subscription_id)| {
            let other: Activity = row.into();
            let day = activity_date_in_tz(other.activity_date, timezone);
            let cash = cash_effect(&other);
            let same_way = cash.is_sign_negative() == amount.is_sign_negative();
            (other.is_posted() && same_way && !cash.is_zero() && (from..=until).contains(&day))
                .then(|| Payment {
                    activity_id: other.id,
                    account_id: other.account_id,
                    date: day,
                    amount: cash.abs(),
                    reported_amount: cash.abs(),
                    excluded: false,
                    category_id: None,
                    subscription_id: subscription_id
                        .and_then(|id| kept_as(shown, &id).map(str::to_string)),
                })
        })
        .collect();
    let Some(leg) = payments
        .iter()
        .position(|payment| payment.activity_id == link.activity_id)
    else {
        return Ok(None);
    };
    let schedules: Vec<SavedSchedule> = series
        .iter()
        .map(|subscription| SavedSchedule {
            id: subscription.id.clone(),
            schedule: subscription.schedule(),
            expected_amount: subscription.expected_amount,
            changed_on: activity_date_in_tz(subscription.updated_at, timezone),
            varies: subscription.varies,
        })
        .collect();
    let unit = currency_minor_unit(&activity.currency);
    Ok(member_of(&payments, &schedules, unit, leg).map(|position| series[position].id.clone()))
}

/// What the activity moved in cash, signed, as the recurring view reads it.
fn cash_effect(activity: &Activity) -> Decimal {
    ActivityEconomicsResolver::resolve_cash_with_account_context(activity, Decimal::ONE, false)
        .signed_cash_effect
        .unwrap_or_default()
}

/// Deletes the duplicates of a subscription, and keeps their payments with it.
fn fold_into(
    tx: &mut DbWriteTx<'_>,
    kept: &str,
    duplicates: impl IntoIterator<Item = Subscription>,
) -> wealthfolio_core::Result<()> {
    for duplicate in duplicates {
        let links = spending_activity_payees::table
            .filter(spending_activity_payees::subscription_id.eq(&duplicate.id))
            .select(ActivityPayeeDB::as_select())
            .load::<ActivityPayeeDB>(tx.conn())
            .map_err(StorageError::from)?;
        for link in links {
            let row = ActivityPayeeDB {
                subscription_id: Some(kept.to_string()),
                ..link
            };
            save_link(tx, &row)?;
        }
        diesel::delete(spending_subscriptions::table.find(&duplicate.id))
            .execute(tx.conn())
            .map_err(StorageError::from)?;
        tx.delete::<SubscriptionDB>(duplicate.id);
    }
    Ok(())
}

/// Keeps payments with a subscription, on their payee rows. One without a
/// row has no payee, and is no payment of it.
fn keep_payments(
    tx: &mut DbWriteTx<'_>,
    id: &str,
    activity_ids: Vec<String>,
) -> wealthfolio_core::Result<()> {
    for activity_id in activity_ids {
        let Some(link) = find_link(tx.conn(), &activity_id)? else {
            continue;
        };
        if link.subscription_id.as_deref() == Some(id) {
            continue;
        }
        let row = ActivityPayeeDB {
            subscription_id: Some(id.to_string()),
            ..link
        };
        save_link(tx, &row)?;
    }
    Ok(())
}

pub struct SubscriptionRepository {
    pool: Arc<DbPool>,
    writer: WriteHandle,
}

impl SubscriptionRepository {
    pub fn new(pool: Arc<DbPool>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }
}

#[async_trait]
impl SubscriptionRepositoryTrait for SubscriptionRepository {
    async fn list(&self) -> Result<Vec<Subscription>> {
        Ok(load(&mut *get_connection(&self.pool)?)?)
    }

    async fn decide(&self, mut decision: NewSubscription) -> Result<Subscription> {
        let saved = self
            .writer
            .exec_tx(move |tx| {
                let payments = std::mem::take(&mut decision.activity_ids);
                let payees = load_directory(tx.conn())?;
                let now = Utc::now();
                let new = Subscription {
                    id: Uuid::now_v7().to_string(),
                    payee_id: require_payee(&payees, &decision.payee_id)?,
                    direction: decision.direction,
                    currency: decision.currency,
                    cadence: decision.cadence,
                    anchor_date: decision.anchor_date,
                    expected_amount: decision.expected_amount,
                    status: decision.status,
                    created_at: now,
                    updated_at: now,
                    varies: decision.varies,
                };
                let stored = load(tx.conn())?;
                let existing = resolve_subscriptions(stored.clone(), &payees)
                    .into_iter()
                    .map(|saved| saved.subscription)
                    .find(|saved| saved.is_duplicate_of(&new, &payees));
                if let Some(existing) = existing {
                    // As stored, so a payee that was merged is not rewritten.
                    let mut existing = require(stored, &existing.id)?;
                    existing.status = new.status;
                    // Asked for with this decision, it is not dropped.
                    existing.varies |= new.varies;
                    existing.updated_at = now;
                    save_changed(tx, &existing)?;
                    keep_payments(tx, &existing.id, payments)?;
                    return Ok(existing);
                }
                let row = SubscriptionDB::from(&new);
                diesel::insert_into(spending_subscriptions::table)
                    .values(&row)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                tx.insert(&row)?;
                keep_payments(tx, &new.id, payments)?;
                Ok(new)
            })
            .await?;
        Ok(saved)
    }

    async fn update(
        &self,
        id: &str,
        patch: UpdateSubscription,
        payments: Vec<String>,
    ) -> Result<Subscription> {
        let id = id.to_string();
        let saved = self
            .writer
            .exec_tx(move |tx| {
                let stored = load(tx.conn())?;
                let payees = load_directory(tx.conn())?;
                let mut subscription = require(stored.clone(), &id)?;
                let duplicates = resolve_subscriptions(stored, &payees)
                    .into_iter()
                    .find(|saved| saved.subscription.id == id)
                    .map(|saved| saved.duplicates)
                    .unwrap_or_default();
                if let Some(status) = patch.status {
                    // Without its payee it would be active and not shown.
                    if status == SubscriptionStatus::Active {
                        require_payee(&payees, &subscription.payee_id)?;
                    }
                    // A duplicate that is not dismissed would count in its place.
                    if status == SubscriptionStatus::Dismissed {
                        fold_into(tx, &subscription.id, duplicates.clone())?;
                    }
                    subscription.status = status;
                }
                // Its dismissed duplicates would not be duplicates of the new
                // amount or schedule, and would be listed beside it.
                if patch.changes_terms() && patch.status != Some(SubscriptionStatus::Dismissed) {
                    fold_into(
                        tx,
                        &subscription.id,
                        duplicates.into_iter().filter(Subscription::is_dismissed),
                    )?;
                }
                if let Some(amount) = patch.expected_amount {
                    subscription.expected_amount = amount;
                }
                if let Some(cadence) = patch.cadence {
                    subscription.cadence = cadence;
                }
                if let Some(anchor_date) = patch.anchor_date {
                    subscription.anchor_date = anchor_date;
                }
                if let Some(varies) = patch.varies {
                    subscription.varies = varies;
                }
                subscription.updated_at = Utc::now();
                save_changed(tx, &subscription)?;
                keep_payments(tx, &subscription.id, payments)?;
                Ok(subscription)
            })
            .await?;
        Ok(saved)
    }

    async fn merge_duplicates(&self, id: &str) -> Result<String> {
        let id = id.to_string();
        let kept = self
            .writer
            .exec_tx(move |tx| {
                let payees = load_directory(tx.conn())?;
                let stored = load(tx.conn())?;
                require(stored.clone(), &id)?;
                let group = resolve_subscriptions(stored, &payees)
                    .into_iter()
                    .find(|saved| {
                        saved.subscription.id == id || saved.duplicates.iter().any(|d| d.id == id)
                    });
                let Some(group) = group else {
                    return Ok(id);
                };
                fold_into(tx, &group.subscription.id, group.duplicates)?;
                Ok(group.subscription.id)
            })
            .await?;
        Ok(kept)
    }
}
