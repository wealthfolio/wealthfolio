use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use anyhow::Result;
use chrono::{Datelike, Days, Months, NaiveDate, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use wealthfolio_core::fx::currency::currency_minor_unit;
use wealthfolio_core::fx::FxServiceTrait;
use wealthfolio_core::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};

use super::detector::{agrees, detect, Payment, SavedSchedule};
use super::model::*;
use super::schedule::{Cadence, Schedule, POSTING_GRACE_DAYS};
use super::traits::SubscriptionRepositoryTrait;
use crate::cash_activities::CashActivityService;
use crate::payees::{PayeeDirectory, PayeeSummary};

/// Long enough for two yearly payments.
const WINDOW_MONTHS: u32 = 25;

pub struct SubscriptionService {
    repo: Arc<dyn SubscriptionRepositoryTrait>,
    cash: Arc<CashActivityService>,
    fx: Arc<dyn FxServiceTrait>,
}

/// The payments and saved subscriptions of one payee, direction and currency.
#[derive(Default)]
struct Series {
    payments: Vec<Payment>,
    saved: Vec<ResolvedSubscription>,
}

impl SubscriptionService {
    pub fn new(
        repo: Arc<dyn SubscriptionRepositoryTrait>,
        cash: Arc<CashActivityService>,
        fx: Arc<dyn FxServiceTrait>,
    ) -> Self {
        Self { repo, cash, fx }
    }

    /// The saved subscriptions, what is found now, and the totals. Empty while
    /// Spending is off.
    pub async fn overview(&self, base: &str, timezone: &str) -> Result<SubscriptionsOverview> {
        let today = activity_date_in_tz(Utc::now(), parse_user_timezone_or_default(timezone));
        self.overview_at(base, timezone, today).await
    }

    pub async fn overview_at(
        &self,
        base: &str,
        timezone: &str,
        as_of: NaiveDate,
    ) -> Result<SubscriptionsOverview> {
        let timezone = parse_user_timezone_or_default(timezone);
        let mut overview = self.found(timezone, as_of, None).await?;
        overview.currency = base.to_string();
        overview.totals = self.totals(&overview.subscriptions, base, as_of);
        Ok(overview)
    }

    /// Build the overview or, for an edit, collect the subscription's matches
    /// before applying report exclusions.
    async fn found(
        &self,
        timezone: Tz,
        as_of: NaiveDate,
        mut keep: Option<(&str, &mut Vec<String>)>,
    ) -> Result<SubscriptionsOverview> {
        let mut overview = SubscriptionsOverview::default();
        if !self.cash.context().await?.enabled {
            return Ok(overview);
        }
        let payees = self.cash.payee_directory().await?;
        let saved = resolve_subscriptions(self.repo.list().await?, &payees);
        let since = as_of
            .checked_sub_months(Months::new(WINDOW_MONTHS))
            .and_then(|date| date.checked_sub_days(Days::new(POSTING_GRACE_DAYS)))
            .unwrap_or(as_of);
        let RecurringPayments {
            payments,
            newest_by_account,
        } = self.cash.recurring_payments(since, as_of, timezone).await?;

        // A payment kept with a duplicate is kept with the one that counts.
        let kept_as: HashMap<String, String> = saved
            .iter()
            .flat_map(|saved| {
                saved
                    .duplicates
                    .iter()
                    .map(|duplicate| (duplicate.id.clone(), saved.subscription.id.clone()))
            })
            .collect();

        let payee_of: HashMap<String, String> = saved
            .iter()
            .map(|saved| {
                (
                    saved.subscription.id.clone(),
                    saved.subscription.payee_id.clone(),
                )
            })
            .collect();

        // In order, so the result is the same each time.
        let mut series: BTreeMap<(String, PaymentDirection, String), Series> = BTreeMap::new();
        for found in payments {
            let mut payment = found.payment;
            if let Some(kept) = payment
                .subscription_id
                .as_ref()
                .and_then(|id| kept_as.get(id))
            {
                payment.subscription_id = Some(kept.clone());
            }
            // One whose payee was taken off stays with the subscription it is
            // kept with, which would otherwise lose its history.
            let kept_with = || payee_of.get(payment.subscription_id.as_ref()?).cloned();
            let Some(payee_id) = found.payee.map(|payee| payee.id).or_else(kept_with) else {
                continue;
            };
            let key = (payee_id, found.direction, found.currency);
            series.entry(key).or_default().payments.push(payment);
        }
        for saved in saved {
            let Subscription {
                payee_id,
                direction,
                currency,
                ..
            } = &saved.subscription;
            let key = (payee_id.clone(), *direction, currency.clone());
            series.entry(key).or_default().saved.push(saved);
        }

        for ((payee_id, direction, currency), Series { payments, saved }) in series {
            let Some(payee) = summary(&payees, &payee_id) else {
                continue;
            };
            let unit = currency_minor_unit(&currency);
            let schedules: Vec<SavedSchedule> = saved
                .iter()
                .map(|ResolvedSubscription { subscription, .. }| SavedSchedule {
                    id: subscription.id.clone(),
                    schedule: subscription.schedule(),
                    expected_amount: subscription.expected_amount,
                    changed_on: activity_date_in_tz(subscription.updated_at, timezone),
                    varies: subscription.varies,
                })
                .collect();
            let (memberships, candidates) = detect(&payments, &schedules, unit, as_of);
            for ((saved, schedule), membership) in
                saved.into_iter().zip(&schedules).zip(memberships)
            {
                let last_paid = membership.last_paid(&payments, schedule, unit);
                // What paid its slots, at the expected amount or another price,
                // and what is kept with it.
                let mut paid: Vec<usize> = membership.members.values().copied().collect();
                paid.extend(membership.at_other_prices(&payments, unit));
                paid.extend(last_paid.map(|(_, index)| index));
                paid.extend(&membership.linked);
                paid.sort_by_key(|index| (payments[*index].date, *index));
                paid.dedup();
                // A schedule edit keeps every match, including payments that
                // may reappear when their category is included again.
                if let Some((id, ref mut ids)) = keep {
                    if saved.subscription.id == id {
                        ids.extend(paid.iter().map(|&i| payments[i].activity_id.clone()));
                        return Ok(overview);
                    }
                    continue;
                }
                paid.retain(|index| !payments[*index].reported_amount.is_zero());
                // Until a slot is paid, the last one kept with it.
                let last_kept = || {
                    let linked = membership.linked.iter().copied();
                    linked.max_by_key(|index| (payments[*index].date, *index))
                };
                let last_payment = last_paid
                    .map(|(_, index)| index)
                    .or_else(last_kept)
                    .map(|index| &payments[index]);
                if last_payment.is_some_and(|payment| payment.excluded) {
                    continue;
                }
                let duplicate_ids = saved
                    .duplicates
                    .into_iter()
                    .filter(|duplicate| !duplicate.is_dismissed())
                    .map(|duplicate| duplicate.id)
                    .collect();
                // One whose amount varies has no price to change.
                let price_changes = match saved.subscription.varies {
                    true => Vec::new(),
                    false => price_changes(&payments, &paid, unit),
                };
                let mut view = SubscriptionView {
                    subscription: saved.subscription,
                    payee: payee.clone(),
                    next_date: None,
                    last_payment: last_payment.map(Into::into),
                    late: None,
                    new_amount: None,
                    duplicate_ids,
                    payments: paid
                        .iter()
                        .map(|index| (&payments[*index]).into())
                        .collect(),
                    price_changes,
                    yearly_amount: Decimal::ZERO,
                    category_id: last_payment.and_then(|payment| payment.category_id.clone()),
                    due_dates: Vec::new(),
                };
                if view.subscription.status == SubscriptionStatus::Active {
                    view.due_dates = due_dates(view.subscription.schedule(), as_of);
                    view.new_amount = membership.new_amount(&payments, schedule, unit);
                    // A payment kept with it pays its slot, also at another amount.
                    let kept_slot = last_kept()
                        .and_then(|index| schedule.schedule.slot_of(payments[index].date))
                        .map(|(slot, _)| slot);
                    let last_slot = last_paid.map(|(slot, _)| slot).max(kept_slot);
                    if let Some(due) = view.subscription.schedule().next_due(last_slot, as_of) {
                        view.next_date = Some(due.date);
                        // One of an earlier month that is still in its grace
                        // days is late too: it is not this month's to pay.
                        let overdue = (last_slot.is_some() && Some(due.date) < as_of.with_day(1))
                            .then_some(due.date);
                        view.late = due
                            .first_missed
                            .or(overdue)
                            .map(|expected_date| LatePayment {
                                expected_date,
                                imported: last_payment
                                    .and_then(|payment| newest_by_account.get(&payment.account_id))
                                    .is_some_and(|newest| *newest >= expected_date),
                            });
                    }
                }
                view.yearly_amount =
                    view.amount() * Decimal::from(view.subscription.cadence.payments_per_year());
                let list = match view.subscription.is_dismissed() {
                    true => &mut overview.dismissed,
                    false => &mut overview.subscriptions,
                };
                list.push(view);
            }
            if keep.is_some() {
                continue;
            }
            for candidate in candidates {
                if candidate
                    .payments
                    .last()
                    .is_some_and(|last| payments[*last].excluded)
                {
                    continue;
                }
                overview.proposals.push(SubscriptionProposal {
                    payee: payee.clone(),
                    direction,
                    currency: currency.clone(),
                    cadence: candidate.schedule.cadence,
                    anchor_date: candidate.schedule.anchor,
                    expected_amount: candidate.expected_amount,
                    next_date: candidate.next_date,
                    payments: candidate
                        .payments
                        .iter()
                        .filter(|&&index| !payments[index].reported_amount.is_zero())
                        .map(|index| (&payments[*index]).into())
                        .collect(),
                });
            }
        }

        overview.subscriptions.sort_by_key(|view| {
            (
                view.next_date.is_none(),
                view.next_date,
                view.subscription.id.clone(),
            )
        });
        overview.dismissed.sort_by_key(|view| {
            let Subscription { updated_at, id, .. } = &view.subscription;
            (Reverse(*updated_at), id.clone())
        });
        Ok(overview)
    }

    pub async fn decide(&self, mut decision: NewSubscription) -> Result<Subscription> {
        decision.currency = decision.currency.trim().to_string();
        decision.validate()?;
        self.repo.decide(decision).await
    }

    pub async fn update(
        &self,
        id: &str,
        patch: UpdateSubscription,
        timezone: &str,
    ) -> Result<Subscription> {
        let today = activity_date_in_tz(Utc::now(), parse_user_timezone_or_default(timezone));
        self.update_at(id, patch, timezone, today).await
    }

    /// A change of its amount or schedule keeps the payments it has with it,
    /// as the new terms may not find them.
    pub async fn update_at(
        &self,
        id: &str,
        patch: UpdateSubscription,
        timezone: &str,
        as_of: NaiveDate,
    ) -> Result<Subscription> {
        patch.validate()?;
        let mut payments = Vec::new();
        if patch.changes_terms() {
            let timezone = parse_user_timezone_or_default(timezone);
            self.found(timezone, as_of, Some((id, &mut payments)))
                .await?;
        }
        self.repo.update(id, patch, payments).await
    }

    pub async fn merge_duplicates(&self, id: &str) -> Result<String> {
        self.repo.merge_duplicates(id).await
    }

    /// The directions with an active subscription, spending first.
    fn totals(
        &self,
        subscriptions: &[SubscriptionView],
        base: &str,
        as_of: NaiveDate,
    ) -> Vec<SubscriptionTotals> {
        let active = || {
            subscriptions
                .iter()
                .filter(|view| view.subscription.status == SubscriptionStatus::Active)
        };
        PaymentDirection::ALL
            .into_iter()
            .filter_map(|direction| {
                let mut by_currency: BTreeMap<&str, CurrencyRunRate> = BTreeMap::new();
                let views: Vec<&SubscriptionView> = active()
                    .filter(|view| view.subscription.direction == direction)
                    .collect();
                for view in &views {
                    let subscription = &view.subscription;
                    let total = by_currency
                        .entry(&subscription.currency)
                        .or_insert_with(|| CurrencyRunRate {
                            currency: subscription.currency.clone(),
                            monthly: Decimal::ZERO,
                            count: 0,
                        });
                    total.count += 1;
                    total.monthly += monthly_amount(view.amount(), subscription.cadence);
                }
                let by_currency: Vec<CurrencyRunRate> = by_currency.into_values().collect();
                if by_currency.is_empty() {
                    return None;
                }
                let mut without_rate = 0;
                let mut converted = Decimal::ZERO;
                for total in &by_currency {
                    let fx = self.fx.as_ref();
                    match crate::fx::convert(fx, total.monthly, &total.currency, base, as_of) {
                        Some(amount) => converted += amount,
                        None => without_rate += total.count,
                    }
                }
                let monthly = (without_rate == 0).then_some(converted);
                Some(SubscriptionTotals {
                    direction,
                    count: by_currency.iter().map(|total| total.count).sum(),
                    monthly,
                    yearly: monthly.map(|amount| amount * Decimal::from(12)),
                    by_currency,
                    without_rate,
                    this_month: self.this_month(&views, base, as_of),
                })
            })
            .collect()
    }
}

impl SubscriptionService {
    /// What these subscriptions paid in the month of `as_of`, and what they
    /// expect on its days from their next date on, in `base`. A date of an
    /// earlier month that is still open is late, and not this month's.
    fn this_month(
        &self,
        views: &[&SubscriptionView],
        base: &str,
        as_of: NaiveDate,
    ) -> Option<MonthProgress> {
        let start = as_of.with_day(1)?;
        let end = start.checked_add_months(Months::new(1))?.pred_opt()?;
        let mut progress = MonthProgress {
            paid: Decimal::ZERO,
            left: Decimal::ZERO,
        };
        for view in views {
            let subscription = &view.subscription;
            let paid: Decimal = view
                .payments
                .iter()
                .filter(|payment| (start..=end).contains(&payment.date))
                .map(|payment| payment.amount)
                .sum();
            let left = view
                .next_date
                .map(|next| {
                    let from = next.max(start);
                    view.amount() * Decimal::from(due_between(subscription.schedule(), from, end))
                })
                .unwrap_or_default();
            let convert = |amount| {
                crate::fx::convert(
                    self.fx.as_ref(),
                    amount,
                    &subscription.currency,
                    base,
                    as_of,
                )
            };
            progress.paid += convert(paid)?;
            progress.left += convert(left)?;
        }
        Some(progress)
    }
}

/// The dates of a schedule from the first of `as_of`'s month, for twelve
/// months.
fn due_dates(schedule: Schedule, as_of: NaiveDate) -> Vec<NaiveDate> {
    let Some(start) = as_of.with_day(1) else {
        return Vec::new();
    };
    let Some(end) = start.checked_add_months(Months::new(12)) else {
        return Vec::new();
    };
    let Some((first, _)) = schedule.nearest(start) else {
        return Vec::new();
    };
    let mut dates = Vec::new();
    let mut index = first - 1;
    while let Some(date) = schedule.slot(index).filter(|date| *date < end) {
        if date >= start {
            dates.push(date);
        }
        index += 1;
    }
    dates
}

/// How many dates of a schedule fall from `next` to `end`, both included.
fn due_between(schedule: Schedule, next: NaiveDate, end: NaiveDate) -> u32 {
    let Some((mut index, _)) = schedule.nearest(next) else {
        return 0;
    };
    let mut count = 0;
    while let Some(date) = schedule.slot(index).filter(|date| *date <= end) {
        if date >= next {
            count += 1;
        }
        index += 1;
    }
    count
}

/// Where one of these payments, which are in order, is not the price of the
/// one before it, by the rule that finds a new price: within 5% of what was
/// paid before is the same price.
fn price_changes(payments: &[Payment], paid: &[usize], unit: Decimal) -> Vec<PriceChange> {
    paid.windows(2)
        .map(|pair| (&payments[pair[0]], &payments[pair[1]]))
        .filter(|(before, payment)| !agrees(payment.amount, before.amount, unit))
        .map(|(before, payment)| PriceChange {
            date: payment.date,
            from: before.amount,
            to: payment.amount,
        })
        .collect()
}

fn summary(payees: &PayeeDirectory, id: &str) -> Option<PayeeSummary> {
    payees.get(id).map(PayeeSummary::from)
}

fn monthly_amount(amount: Decimal, cadence: Cadence) -> Decimal {
    amount * Decimal::from(cadence.payments_per_year()) / Decimal::from(12)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 105.10 after 100 is found as a new price, so it is listed as a change
    /// too, though 100 is within 5% of 105.10.
    #[test]
    fn a_price_change_is_measured_from_the_price_before() {
        let payment = |day: u32, amount: Decimal| Payment {
            activity_id: day.to_string(),
            account_id: "checking".into(),
            date: NaiveDate::from_ymd_opt(2026, day, 5).unwrap(),
            amount,
            reported_amount: amount,
            excluded: false,
            category_id: None,
            subscription_id: None,
        };
        let hundred = Decimal::from(100);
        let more = Decimal::new(10510, 2);
        let payments = [payment(1, hundred), payment(2, more), payment(3, more)];
        let changes = price_changes(&payments, &[0, 1, 2], Decimal::new(1, 2));
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].from, changes[0].to), (hundred, more));
    }

    #[test]
    fn a_currency_of_four_letters_is_a_currency() {
        let new = |currency: &str| NewSubscription {
            payee_id: "p".into(),
            direction: PaymentDirection::Outflow,
            currency: currency.into(),
            cadence: Cadence::Monthly,
            anchor_date: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
            expected_amount: Decimal::from(10),
            status: SubscriptionStatus::Active,
            activity_ids: vec![],
            varies: false,
        };
        assert!(new("USDT").validate().is_ok());
        assert!(new("").validate().is_err());
        assert!(new("US1").validate().is_err());
    }

    #[test]
    fn the_due_dates_run_twelve_months_from_the_first_of_the_month() {
        let date = |text: &str| text.parse::<NaiveDate>().unwrap();
        let monthly = Schedule {
            cadence: Cadence::Monthly,
            anchor: date("2026-01-31"),
        };
        let dates = due_dates(monthly, date("2026-04-10"));
        assert_eq!(dates.len(), 12);
        assert_eq!(dates[0], date("2026-04-30"));
        assert_eq!(dates[11], date("2027-03-31"));
        let yearly = Schedule {
            cadence: Cadence::Yearly,
            anchor: date("2025-04-01"),
        };
        assert_eq!(due_dates(yearly, date("2026-04-10")), [date("2026-04-01")]);
    }

    #[test]
    fn the_dates_left_in_a_month_are_counted_from_the_next_one() {
        let date = |text: &str| text.parse::<NaiveDate>().unwrap();
        let weekly = Schedule {
            cadence: Cadence::Weekly,
            anchor: date("2026-04-03"),
        };
        let end = date("2026-04-30");
        assert_eq!(due_between(weekly, date("2026-04-10"), end), 3);
        assert_eq!(due_between(weekly, date("2026-05-01"), end), 0);
        let monthly = Schedule {
            cadence: Cadence::Monthly,
            anchor: date("2026-01-31"),
        };
        assert_eq!(due_between(monthly, date("2026-04-30"), end), 1);
    }
}
