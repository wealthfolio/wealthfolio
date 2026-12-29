use std::cmp::Reverse;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use wealthfolio_core::fx::currency::currency_minor_unit;

use super::detector::{member_slot, same_series, Payment};
use super::schedule::{Cadence, Schedule};
use crate::error::SpendingError;
use crate::payees::{PayeeDirectory, PayeeSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentDirection {
    Outflow,
    Inflow,
}

impl PaymentDirection {
    pub const ALL: [Self; 2] = [Self::Outflow, Self::Inflow];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Outflow => "outflow",
            Self::Inflow => "inflow",
        }
    }

    pub fn try_parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.as_str() == value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    Active,
    Paused,
    Cancelled,
    /// The user said a found series is not a subscription to add. It is listed
    /// apart, to undo it.
    Dismissed,
}

impl SubscriptionStatus {
    pub const ALL: [Self; 4] = [Self::Active, Self::Paused, Self::Cancelled, Self::Dismissed];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Cancelled => "cancelled",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn try_parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == value)
    }
}

/// A decision of the user about a series of payments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: String,
    pub payee_id: String,
    pub direction: PaymentDirection,
    pub currency: String,
    pub cadence: Cadence,
    pub anchor_date: NaiveDate,
    pub expected_amount: Decimal,
    pub status: SubscriptionStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Its amount differs each time, as a utility bill's does: any amount on
    /// a day it is due pays it, and no other amount is a new price.
    #[serde(default)]
    pub varies: bool,
}

impl Subscription {
    pub fn schedule(&self) -> Schedule {
        Schedule {
            cadence: self.cadence,
            anchor: self.anchor_date,
        }
    }

    pub fn is_dismissed(&self) -> bool {
        self.status == SubscriptionStatus::Dismissed
    }

    /// Whether a payment of its payee, direction and currency on this day of
    /// the user's pays it by its expected amount and date, as the recurring
    /// view's members do. A payment at a new price, which the view can also
    /// count, does not.
    pub fn fits(&self, date: NaiveDate, amount: Decimal) -> bool {
        let unit = currency_minor_unit(&self.currency);
        member_slot(
            &self.schedule(),
            self.expected_amount,
            self.varies,
            (date, amount.abs()),
            unit,
        )
        .is_some()
    }

    /// Whether both are the same series, as two devices can each save it, and
    /// as a merge of their payees can show: they have the same payee,
    /// direction and currency, and are the [`same_series`].
    pub fn is_duplicate_of(&self, other: &Self, payees: &PayeeDirectory) -> bool {
        let payee = payees.canonical_id(&self.payee_id);
        payee.is_some()
            && payee == payees.canonical_id(&other.payee_id)
            && self.direction == other.direction
            && self.currency == other.currency
            && same_series(
                (self.schedule(), self.expected_amount),
                (other.schedule(), other.expected_amount),
                currency_minor_unit(&self.currency),
            )
    }
}

/// The most a recurring payment can expect: more than any payment in any
/// currency, and far from where a year of them no longer fits a decimal.
pub const MAX_EXPECTED_AMOUNT: i64 = 1_000_000_000_000;

/// A saved subscription with a payee this device has, and its duplicates.
#[derive(Debug, Clone)]
pub struct ResolvedSubscription {
    pub subscription: Subscription,
    pub duplicates: Vec<Subscription>,
}

/// The saved subscriptions that count. The payee is the one shown; without
/// one, a subscription has no effect. Of duplicates, the one changed last
/// counts, or the one with the smaller ID, so every device agrees. A dismissed
/// one counts only without another, as dismissing what was found again does
/// not say that the subscription is over.
pub fn resolve_subscriptions(
    mut subscriptions: Vec<Subscription>,
    payees: &PayeeDirectory,
) -> Vec<ResolvedSubscription> {
    subscriptions.sort_by(|a, b| {
        (a.is_dismissed(), Reverse(a.updated_at), &a.id).cmp(&(
            b.is_dismissed(),
            Reverse(b.updated_at),
            &b.id,
        ))
    });
    let mut resolved: Vec<ResolvedSubscription> = Vec::new();
    for mut subscription in subscriptions {
        let Some(payee_id) = payees.canonical_id(&subscription.payee_id) else {
            continue;
        };
        subscription.payee_id = payee_id.to_string();
        match resolved
            .iter_mut()
            .find(|kept| kept.subscription.is_duplicate_of(&subscription, payees))
        {
            Some(kept) => kept.duplicates.push(subscription),
            None => resolved.push(ResolvedSubscription {
                subscription,
                duplicates: Vec::new(),
            }),
        }
    }
    resolved
}

/// The decision about a found series: confirmed as active, or dismissed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewSubscription {
    pub payee_id: String,
    pub direction: PaymentDirection,
    pub currency: String,
    pub cadence: Cadence,
    pub anchor_date: NaiveDate,
    pub expected_amount: Decimal,
    pub status: SubscriptionStatus,
    /// The payments it was found from or made from. They are kept with it,
    /// whatever their amount and day.
    #[serde(default)]
    pub activity_ids: Vec<String>,
    #[serde(default)]
    pub varies: bool,
}

impl NewSubscription {
    pub fn validate(&self) -> Result<(), SpendingError> {
        if !matches!(
            self.status,
            SubscriptionStatus::Active | SubscriptionStatus::Dismissed
        ) {
            return Err(invalid("A found subscription is confirmed or dismissed"));
        }
        // Letters only, of any length (USDT), as exchange rates take them.
        if self.currency.is_empty() || !self.currency.chars().all(char::is_alphabetic) {
            return Err(invalid("A subscription needs a currency code"));
        }
        validate_amount(self.expected_amount)
    }
}

/// An omitted field is left as it is.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSubscription {
    pub status: Option<SubscriptionStatus>,
    pub expected_amount: Option<Decimal>,
    pub cadence: Option<Cadence>,
    /// Any day it is due; the others follow from it.
    pub anchor_date: Option<NaiveDate>,
    pub varies: Option<bool>,
}

impl UpdateSubscription {
    pub fn validate(&self) -> Result<(), SpendingError> {
        self.expected_amount.map_or(Ok(()), validate_amount)
    }

    /// Whether it changes the amount or the schedule.
    pub fn changes_terms(&self) -> bool {
        self.expected_amount.is_some() || self.cadence.is_some() || self.anchor_date.is_some()
    }
}

fn validate_amount(amount: Decimal) -> Result<(), SpendingError> {
    if amount <= Decimal::ZERO {
        return Err(invalid("The expected amount must be more than zero"));
    }
    if amount > Decimal::from(MAX_EXPECTED_AMOUNT) {
        return Err(invalid("The expected amount is too large"));
    }
    Ok(())
}

fn invalid(message: &str) -> SpendingError {
    SpendingError::InvalidInput {
        message: message.to_string(),
    }
}

/// A payment that can be part of a series.
#[derive(Debug, Clone)]
pub struct PayeePayment {
    /// None once the payee was taken off a payment that is kept with a
    /// subscription: it is still that subscription's payment.
    pub payee: Option<PayeeSummary>,
    pub direction: PaymentDirection,
    pub currency: String,
    pub payment: Payment,
}

/// What detection reads from the transactions.
#[derive(Debug, Clone, Default)]
pub struct RecurringPayments {
    pub payments: Vec<PayeePayment>,
    /// The day of each account's newest transaction, of any kind.
    pub newest_by_account: std::collections::HashMap<String, NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesPayment {
    pub activity_id: String,
    pub date: NaiveDate,
    pub amount: Decimal,
}

impl From<&Payment> for SeriesPayment {
    fn from(payment: &Payment) -> Self {
        Self {
            activity_id: payment.activity_id.clone(),
            date: payment.date,
            amount: payment.reported_amount,
        }
    }
}

/// An expected payment that was not found.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatePayment {
    pub expected_date: NaiveDate,
    /// Whether the account has transactions from that day or later. Without
    /// them, the payment may just not be imported yet.
    pub imported: bool,
}

/// A saved subscription as shown. Only an active one expects payments.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionView {
    #[serde(flatten)]
    pub subscription: Subscription,
    pub payee: PayeeSummary,
    pub next_date: Option<NaiveDate>,
    pub last_payment: Option<SeriesPayment>,
    pub late: Option<LatePayment>,
    /// What the last payments were, when they agree on another amount.
    pub new_amount: Option<Decimal>,
    /// The same series saved again, which merging deletes. Dismissed ones are
    /// left out, as there is nothing to decide about them.
    pub duplicate_ids: Vec<String>,
    /// The payments found for it, oldest first, from the last two years.
    pub payments: Vec<SeriesPayment>,
    /// Where one of those payments does not agree with the one before it,
    /// oldest first. None for one whose amount varies.
    pub price_changes: Vec<PriceChange>,
    /// What its amount comes to in a year, in its currency.
    pub yearly_amount: Decimal,
    /// The category of the last payment, if it has one.
    pub category_id: Option<String>,
    /// For an active one, the days it is due from the first of this month,
    /// for twelve months.
    pub due_dates: Vec<NaiveDate>,
}

impl SubscriptionView {
    /// What a payment of it is taken to be: the new price while one is
    /// offered, else the expected amount.
    pub fn amount(&self) -> Decimal {
        self.new_amount.unwrap_or(self.subscription.expected_amount)
    }
}

/// A payment at another price than the one before it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PriceChange {
    pub date: NaiveDate,
    pub from: Decimal,
    pub to: Decimal,
}

/// A found series the user has not decided about.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionProposal {
    pub payee: PayeeSummary,
    pub direction: PaymentDirection,
    pub currency: String,
    pub cadence: Cadence,
    pub anchor_date: NaiveDate,
    pub expected_amount: Decimal,
    pub next_date: NaiveDate,
    /// Oldest first.
    pub payments: Vec<SeriesPayment>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyRunRate {
    pub currency: String,
    pub monthly: Decimal,
    pub count: usize,
}

/// What the active subscriptions of a direction come to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionTotals {
    pub direction: PaymentDirection,
    pub count: usize,
    /// In the base currency. None unless every one has an exchange rate.
    pub monthly: Option<Decimal>,
    pub yearly: Option<Decimal>,
    pub by_currency: Vec<CurrencyRunRate>,
    /// How many have no exchange rate.
    pub without_rate: usize,
    /// In the base currency. None unless every one has an exchange rate.
    pub this_month: Option<MonthProgress>,
}

/// The active subscriptions of a direction in the current month: what they
/// paid, and what they still expect before it ends.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthProgress {
    pub paid: Decimal,
    pub left: Decimal,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionsOverview {
    /// The base currency.
    pub currency: String,
    /// Active ones first, by their next date. As in the other lists, those
    /// last paid in a category left out of the Spending reports are left out.
    pub subscriptions: Vec<SubscriptionView>,
    /// The last one dismissed first. They are in no total.
    pub dismissed: Vec<SubscriptionView>,
    pub proposals: Vec<SubscriptionProposal>,
    pub totals: Vec<SubscriptionTotals>,
}
