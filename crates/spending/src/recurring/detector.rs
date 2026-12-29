//! Finds recurring payments: which payments belong to the saved
//! subscriptions, and which of the rest repeat on a schedule. Pure: the
//! result depends only on the payments, the saved schedules and the day.

use std::collections::{BTreeMap, HashSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use super::schedule::{Cadence, Schedule};

/// A payment of one payee, in one direction and currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    pub activity_id: String,
    pub account_id: String,
    /// The user's day.
    pub date: NaiveDate,
    /// Full amount used to match the schedule, positive in both directions.
    pub amount: Decimal,
    /// Actuals omit excluded income without changing the price used for detection.
    pub reported_amount: Decimal,
    /// Whether its category is left out of the Spending reports.
    pub excluded: bool,
    /// The category most of it is in, if any.
    pub category_id: Option<String>,
    /// The saved subscription it is kept with, if it is one of `saved`.
    pub subscription_id: Option<String>,
}

/// A saved subscription of the same payee, direction and currency, whatever
/// its status: a dismissed one keeps its payments from being proposed again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedSchedule {
    pub id: String,
    pub schedule: Schedule,
    pub expected_amount: Decimal,
    /// The user's day it was last changed.
    pub changed_on: NaiveDate,
    /// Any amount near a slot pays it, and no other amount is a new price.
    pub varies: bool,
}

/// The payments of a saved subscription by slot, at most one in each, as
/// positions in the list they were found in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Membership {
    pub members: BTreeMap<i64, usize>,
    /// Payments near a slot with another amount, before the members or after
    /// them. They can be another price, but are not members.
    pub adjacent: BTreeMap<i64, usize>,
    /// The payments kept with it, also those its amount and schedule no
    /// longer find.
    pub linked: Vec<usize>,
}

impl Membership {
    /// The latest payment after the last member that agrees with the one
    /// before it, which makes it a new price. One payment near a slot can be
    /// anything, such as a purchase. Without a member, only the payments after
    /// the last change count: those before it can be at the old price.
    fn at_new_price(
        &self,
        payments: &[Payment],
        saved: &SavedSchedule,
        unit: Decimal,
    ) -> Option<(i64, usize)> {
        let last_member = self.members.last_key_value().map(|(slot, _)| *slot);
        let after: Vec<(i64, usize)> = self
            .adjacent
            .iter()
            .map(|(slot, index)| (*slot, *index))
            .filter(|(slot, index)| match last_member {
                Some(last) => *slot > last,
                None => payments[*index].date > saved.changed_on,
            })
            .collect();
        after
            .windows(2)
            .rev()
            .find(|pair| agree(payments[pair[0].1].amount, payments[pair[1].1].amount, unit))
            .map(|pair| pair[1])
    }

    /// The payments at another price, before the members or after them: those
    /// that agree with the one next to them. One alone can be anything, such
    /// as a purchase.
    pub fn at_other_prices(&self, payments: &[Payment], unit: Decimal) -> Vec<usize> {
        let adjacent: Vec<usize> = self.adjacent.values().copied().collect();
        let agree = |a: usize, b: usize| agree(payments[a].amount, payments[b].amount, unit);
        (0..adjacent.len())
            .filter(|position| {
                let before = position.checked_sub(1).map(|before| adjacent[before]);
                let after = adjacent.get(position + 1).copied();
                before
                    .into_iter()
                    .chain(after)
                    .any(|other| agree(adjacent[*position], other))
            })
            .map(|position| adjacent[position])
            .collect()
    }

    /// The last slot that was paid for, at the expected amount or a new price,
    /// and what paid for it.
    pub fn last_paid(
        &self,
        payments: &[Payment],
        saved: &SavedSchedule,
        unit: Decimal,
    ) -> Option<(i64, usize)> {
        self.at_new_price(payments, saved, unit).or_else(|| {
            let (slot, index) = self.members.last_key_value()?;
            Some((*slot, *index))
        })
    }

    /// The new price, when there is one.
    pub fn new_amount(
        &self,
        payments: &[Payment],
        saved: &SavedSchedule,
        unit: Decimal,
    ) -> Option<Decimal> {
        let (_, index) = self.at_new_price(payments, saved, unit)?;
        Some(payments[index].amount)
    }
}

/// A schedule that payments without a subscription follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub schedule: Schedule,
    /// The amount of the last payment.
    pub expected_amount: Decimal,
    pub next_date: NaiveDate,
    /// Oldest first, as positions in the list they were found in.
    pub payments: Vec<usize>,
}

/// Whether an amount is the expected one, give or take 5% or the currency's
/// smallest unit, whichever is more.
pub fn agrees(amount: Decimal, expected: Decimal, unit: Decimal) -> bool {
    (amount - expected).abs() <= (expected * Decimal::new(5, 2)).max(unit)
}

/// [`agrees`] with neither amount the expected one.
pub fn agree(a: Decimal, b: Decimal, unit: Decimal) -> bool {
    agrees(a, b, unit) || agrees(b, a, unit)
}

/// The slot a payment pays as a member of a saved subscription, and how many
/// days off it is: a payment on a day it is due, at the expected amount, or
/// at any amount when it varies.
pub fn member_slot(
    schedule: &Schedule,
    expected_amount: Decimal,
    varies: bool,
    payment: (NaiveDate, Decimal),
    unit: Decimal,
) -> Option<(i64, u64)> {
    let (date, amount) = payment;
    if !varies && !agrees(amount, expected_amount, unit) {
        return None;
    }
    schedule.slot_of(date)
}

/// Whether two schedules of one payee, direction and currency are the same
/// series: they are due on the same dates and expect the same amount. One
/// payee can bill two plans on one day, so the amounts count.
pub fn same_series(a: (Schedule, Decimal), b: (Schedule, Decimal), unit: Decimal) -> bool {
    a.0.matches(&b.0) && agree(a.1, b.1, unit)
}

/// `payments` and `saved` are those of one payee, direction and currency, and
/// `unit` is the currency's smallest. The memberships are in the order of
/// `saved`. Nothing depends on the order of either.
pub fn detect(
    payments: &[Payment],
    saved: &[SavedSchedule],
    unit: Decimal,
    as_of: NaiveDate,
) -> (Vec<Membership>, Vec<Candidate>) {
    let linked = linked_to(payments, saved);
    let mut memberships = allocate_members(payments, saved, &linked, unit);
    let members: HashSet<usize> = memberships
        .iter()
        .flat_map(|membership| membership.members.values().copied())
        .collect();
    let open = (0..payments.len()).filter(|index| !members.contains(index));
    let mut groups = same_amount_groups(payments, open.collect(), unit);
    allocate_other_prices(payments, saved, &linked, &mut groups, &mut memberships);
    // A payment kept with a saved subscription is no series of its own.
    for group in &mut groups {
        group.retain(|index| linked[*index].is_none());
    }
    groups.retain(|group| !group.is_empty());
    for (index, position) in linked.iter().enumerate() {
        if let Some(position) = position {
            memberships[*position].linked.push(index);
        }
    }
    let mut candidates: Vec<Candidate> = fit_groups(payments, groups, unit, as_of)
        .into_iter()
        // A second plan that is the same series as a saved one, paid in the
        // same slots, could not be saved apart from it.
        .filter(|found| {
            let found = (found.schedule, found.expected_amount);
            !saved
                .iter()
                .any(|saved| same_series(found, (saved.schedule, saved.expected_amount), unit))
        })
        .collect();
    candidates.sort_by_key(|found| (found.next_date, found.expected_amount));
    (memberships, candidates)
}

/// The saved subscription, as a position in `saved`, that counts the payment
/// at `index` as one of its members, as [`detect`] gives them.
pub fn member_of(
    payments: &[Payment],
    saved: &[SavedSchedule],
    unit: Decimal,
    index: usize,
) -> Option<usize> {
    let linked = linked_to(payments, saved);
    allocate_members(payments, saved, &linked, unit)
        .iter()
        .position(|membership| membership.members.values().any(|member| *member == index))
}

/// The saved subscription each payment is kept with, as a position in `saved`.
fn linked_to(payments: &[Payment], saved: &[SavedSchedule]) -> Vec<Option<usize>> {
    payments
        .iter()
        .map(|payment| {
            let id = payment.subscription_id.as_ref()?;
            saved.iter().position(|saved| saved.id == *id)
        })
        .collect()
}

/// Whether a payment is kept with another saved subscription than this one.
fn kept_elsewhere(linked: &[Option<usize>], index: usize, position: usize) -> bool {
    linked[index].is_some_and(|other| other != position)
}

/// Gives each payment of an expected amount to one saved subscription, and
/// each slot one payment. A payment goes where it is nearest, and one kept
/// with a subscription to no other.
fn allocate_members(
    payments: &[Payment],
    saved: &[SavedSchedule],
    linked: &[Option<usize>],
    unit: Decimal,
) -> Vec<Membership> {
    let mut near = Vec::new();
    for (position, subscription) in saved.iter().enumerate() {
        for (index, payment) in payments.iter().enumerate() {
            if kept_elsewhere(linked, index, position) {
                continue;
            }
            if let Some((slot, days)) = member_slot(
                &subscription.schedule,
                subscription.expected_amount,
                subscription.varies,
                (payment.date, payment.amount),
                unit,
            ) {
                let difference = (payment.amount - subscription.expected_amount).abs();
                near.push((days, difference, position, slot, index));
            }
        }
    }
    // One whose amount varies takes what the others leave: a payment of
    // another's amount is that one's, also a day off its date.
    near.sort_by(|a, b| {
        (
            saved[a.2].varies,
            a.0,
            a.1,
            &saved[a.2].id,
            a.3,
            &payments[a.4].activity_id,
        )
            .cmp(&(
                saved[b.2].varies,
                b.0,
                b.1,
                &saved[b.2].id,
                b.3,
                &payments[b.4].activity_id,
            ))
    });
    let mut memberships = vec![Membership::default(); saved.len()];
    let mut claimed = HashSet::new();
    for (_, _, position, slot, index) in near {
        let members = &mut memberships[position].members;
        if !members.contains_key(&slot) && claimed.insert(index) {
            members.insert(slot, index);
        }
    }
    memberships
}

/// Takes the groups that are another price of a saved subscription: before
/// its members and after them, they follow its schedule as a series of their
/// own would, in slots nothing was paid for. An amount paid beside the members
/// is something else.
fn allocate_other_prices(
    payments: &[Payment],
    saved: &[SavedSchedule],
    linked: &[Option<usize>],
    groups: &mut Vec<Vec<usize>>,
    memberships: &mut [Membership],
) {
    let mut found = Vec::new();
    for (group_position, group) in groups.iter().enumerate() {
        let dates = dates_of(payments, group);
        for (position, subscription) in saved.iter().enumerate() {
            // One whose amount varies has no other price.
            if subscription.varies
                || group
                    .iter()
                    .any(|index| kept_elsewhere(linked, *index, position))
            {
                continue;
            }
            let members = &memberships[position].members;
            let Some((distance, slots)) = slots_around(&subscription.schedule, &dates, members)
            else {
                continue;
            };
            let earliest = &payments[group[0]];
            found.push((
                distance,
                &subscription.id,
                (earliest.date, &earliest.activity_id),
                group_position,
                position,
                slots,
            ));
        }
    }
    found.sort();
    let mut taken = HashSet::new();
    for (_, _, _, group_position, position, slots) in found {
        let adjacent = &mut memberships[position].adjacent;
        if taken.contains(&group_position) || slots.iter().any(|slot| adjacent.contains_key(slot)) {
            continue;
        }
        taken.insert(group_position);
        adjacent.extend(
            slots
                .into_iter()
                .zip(groups[group_position].iter().copied()),
        );
    }
    let mut position = 0;
    groups.retain(|_| {
        position += 1;
        !taken.contains(&(position - 1))
    });
}

/// As [`slots_of`], apart for the dates before the members and those after
/// them, as a price can return. None when one is among the members.
fn slots_around(
    schedule: &Schedule,
    dates: &[NaiveDate],
    members: &BTreeMap<i64, usize>,
) -> Option<(u64, Vec<i64>)> {
    let (Some((&first, _)), Some((&last, _))) =
        (members.first_key_value(), members.last_key_value())
    else {
        return slots_of(schedule, dates);
    };
    let mut distance = 0;
    let mut slots = Vec::with_capacity(dates.len());
    let start = schedule.slot(first)?;
    let (before, after) = dates.split_at(dates.partition_point(|date| *date < start));
    for (run, outside) in [(before, i64::MIN..first), (after, last + 1..i64::MAX)] {
        if run.is_empty() {
            continue;
        }
        let (run_distance, run_slots) = slots_of(schedule, run)?;
        if !run_slots.iter().all(|slot| outside.contains(slot)) {
            return None;
        }
        distance += run_distance;
        slots.extend(run_slots);
    }
    Some((distance, slots))
}

fn dates_of(payments: &[Payment], group: &[usize]) -> Vec<NaiveDate> {
    group.iter().map(|index| payments[*index].date).collect()
}

/// Groups payments by amount: they are split where one amount does not agree
/// with the next. Each group is ordered by date. One with an amount too far
/// from the middle one is left out.
fn same_amount_groups(
    payments: &[Payment],
    mut open: Vec<usize>,
    unit: Decimal,
) -> Vec<Vec<usize>> {
    let amount = |index: &usize| payments[*index].amount;
    open.sort_by_key(amount);
    open.chunk_by(|a, b| agree(amount(a), amount(b), unit))
        .filter_map(|group| same_amount_group(payments, group.to_vec(), unit))
        .collect()
}

/// The payments by date, when each amount agrees with the middle one.
fn same_amount_group(
    payments: &[Payment],
    mut group: Vec<usize>,
    unit: Decimal,
) -> Option<Vec<usize>> {
    let amount = |index: &usize| payments[*index].amount;
    group.sort_by_key(amount);
    let middle = group.len() / 2;
    let median = match group.len() % 2 {
        0 => (amount(&group[middle - 1]) + amount(&group[middle])) / Decimal::TWO,
        _ => amount(&group[middle]),
    };
    if !group
        .iter()
        .all(|index| agrees(amount(index), median, unit))
    {
        return None;
    }
    group.sort_by_key(|index| (payments[*index].date, &payments[*index].activity_id));
    Some(group)
}

/// The series among the groups, which are in order of amount. Two that are
/// none alone can be one together: 95 and 105 do not agree, but both agree
/// with the amount in the middle of them.
fn fit_groups(
    payments: &[Payment],
    groups: Vec<Vec<usize>>,
    unit: Decimal,
    as_of: NaiveDate,
) -> Vec<Candidate> {
    let mut found = Vec::new();
    let mut previous: Option<Vec<usize>> = None;
    for group in groups {
        if let Some(candidate) = fit(payments, group.clone(), as_of) {
            found.push(candidate);
            previous = None;
            continue;
        }
        let together = previous
            .take()
            .and_then(|previous| {
                same_amount_group(payments, [previous, group.clone()].concat(), unit)
            })
            .and_then(|both| fit(payments, both, as_of));
        match together {
            Some(candidate) => found.push(candidate),
            None => previous = Some(group),
        }
    }
    found
}

/// The schedule a group follows, if it follows just one and is still current.
fn fit(payments: &[Payment], group: Vec<usize>, as_of: NaiveDate) -> Option<Candidate> {
    let dates = dates_of(payments, &group);
    let mut fits = Cadence::ALL
        .into_iter()
        .map(|cadence| phases(cadence, &dates))
        .filter(|phases| !phases.is_empty());
    let phases = fits.next()?;
    if fits.next().is_some() {
        return None;
    }
    let Phase {
        schedule,
        last_paid,
        ..
    } = best_phase(&phases)?;
    let due = schedule.next_due(Some(last_paid), as_of)?;
    if due.missed > schedule.cadence.max_skipped() {
        return None;
    }
    Some(Candidate {
        schedule,
        expected_amount: payments[*group.last()?].amount,
        next_date: due.date,
        payments: group,
    })
}

/// A schedule of a cadence that the payments follow.
#[derive(Debug, Clone, Copy)]
struct Phase {
    /// How many days the payments are from their slots together.
    distance: u64,
    schedule: Schedule,
    /// The slot of the last payment.
    last_paid: i64,
}

/// The phases of a cadence that the payments follow. Each payment's date is
/// tried as the anchor.
fn phases(cadence: Cadence, dates: &[NaiveDate]) -> Vec<Phase> {
    if dates.len() < cadence.min_payments() {
        return Vec::new();
    }
    dates
        .iter()
        .filter_map(|anchor| {
            let schedule = Schedule {
                cadence,
                anchor: *anchor,
            };
            let (distance, slots) = slots_of(&schedule, dates)?;
            Some(Phase {
                distance,
                schedule,
                last_paid: *slots.last()?,
            })
        })
        .collect()
}

/// The phase the payments are nearest to, the earliest when several are. None
/// when another one expects the next payment on a date that differs by more
/// than the tolerance. A weekly payment can be near the end of one slot in
/// one phase and near the start of the next slot in another, and then it is
/// not known which date comes next. The slots after the last payment are
/// compared, not the next due dates: those also differ on the days when only
/// one of them has passed.
fn best_phase(phases: &[Phase]) -> Option<Phase> {
    let following = |phase: &Phase| phase.schedule.slot(phase.last_paid + 1);
    let best = *phases
        .iter()
        .min_by_key(|phase| (phase.distance, phase.schedule.anchor))?;
    let expected = following(&best)?;
    let tolerance = best.schedule.cadence.tolerance();
    phases
        .iter()
        .all(|phase| {
            following(phase)
                .is_some_and(|date| (date - expected).num_days().unsigned_abs() <= tolerance)
        })
        .then_some(best)
}

/// How many days the payments are from their slots together, and the slots.
/// None unless each has its own slot and few are skipped. `dates` is in order.
fn slots_of(schedule: &Schedule, dates: &[NaiveDate]) -> Option<(u64, Vec<i64>)> {
    let mut distance = 0;
    let mut slots = Vec::with_capacity(dates.len());
    for date in dates {
        let (slot, days) = schedule.slot_of(*date)?;
        // In order, so a slot that is shared is the last one again.
        if slots.last() == Some(&slot) {
            return None;
        }
        distance += days;
        slots.push(slot);
    }
    let (first, last) = (*slots.first()?, *slots.last()?);
    let skipped = last - first + 1 - i64::try_from(slots.len()).ok()?;
    (skipped <= schedule.cadence.max_skipped()).then_some((distance, slots))
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! dec {
        ($value:literal) => {
            stringify!($value).parse::<Decimal>().unwrap()
        };
    }

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// Payments of one amount on these days.
    fn paid(amount: Decimal, dates: &[&str]) -> Vec<Payment> {
        dates
            .iter()
            .map(|day| Payment {
                activity_id: format!("{day}/{amount}"),
                account_id: "checking".into(),
                date: date(day),
                amount,
                reported_amount: amount,
                excluded: false,
                category_id: None,
                subscription_id: None,
            })
            .collect()
    }

    fn saved(id: &str, cadence: Cadence, anchor: &str, amount: Decimal) -> SavedSchedule {
        SavedSchedule {
            id: id.into(),
            schedule: Schedule {
                cadence,
                anchor: date(anchor),
            },
            expected_amount: amount,
            changed_on: date("2026-12-31"),
            varies: false,
        }
    }

    /// The result, which must not depend on the order of the payments or of
    /// the saved subscriptions: by subscription, the days of the members and
    /// of the other prices; then each candidate's cadence, anchor, next day
    /// and amount.
    #[derive(Debug, PartialEq)]
    struct Found {
        members: BTreeMap<String, (Vec<String>, Vec<String>)>,
        candidates: Vec<(Cadence, String, String, Decimal)>,
    }

    fn found(payments: &[Payment], saved: &[SavedSchedule], as_of: &str) -> Found {
        let run = |payments: &[Payment], saved: &[SavedSchedule]| {
            let (memberships, candidates) = detect(payments, saved, dec!(0.01), date(as_of));
            let days = |slots: &BTreeMap<i64, usize>| {
                let day = |index: &usize| payments[*index].date.to_string();
                slots.values().map(day).collect()
            };
            Found {
                members: saved
                    .iter()
                    .zip(&memberships)
                    .map(|(s, m)| (s.id.clone(), (days(&m.members), days(&m.adjacent))))
                    .collect(),
                candidates: candidates
                    .into_iter()
                    .map(|c| {
                        (
                            c.schedule.cadence,
                            c.schedule.anchor.to_string(),
                            c.next_date.to_string(),
                            c.expected_amount,
                        )
                    })
                    .collect(),
            }
        };
        let result = run(payments, saved);
        let reversed = |items: &[Payment]| items.iter().rev().cloned().collect::<Vec<_>>();
        let mut other_order = saved.to_vec();
        other_order.reverse();
        assert_eq!(run(&reversed(payments), &other_order), result);
        result
    }

    fn candidates(payments: &[Payment], as_of: &str) -> Vec<(Cadence, String, String, Decimal)> {
        found(payments, &[], as_of).candidates
    }

    fn one(cadence: Cadence, anchor: &str, next: &str) -> Vec<(Cadence, String, String, Decimal)> {
        vec![(cadence, anchor.into(), next.into(), dec!(10))]
    }

    /// Each cadence is found from its fewest payments, and not from fewer.
    #[test]
    fn each_cadence_needs_its_own_number_of_payments() {
        for (cadence, dates, as_of, next) in [
            (
                Cadence::Weekly,
                &["2026-03-02", "2026-03-09", "2026-03-16", "2026-03-23"][..],
                "2026-03-25",
                "2026-03-30",
            ),
            (
                Cadence::Biweekly,
                &["2026-03-02", "2026-03-16", "2026-03-30"],
                "2026-04-01",
                "2026-04-13",
            ),
            (
                Cadence::Monthly,
                &["2026-01-05", "2026-02-05", "2026-03-05"],
                "2026-03-25",
                "2026-04-05",
            ),
            (
                Cadence::Quarterly,
                &["2025-09-05", "2025-12-05", "2026-03-05"],
                "2026-03-25",
                "2026-06-05",
            ),
            (
                Cadence::Yearly,
                &["2025-03-05", "2026-03-05"],
                "2026-03-25",
                "2027-03-05",
            ),
        ] {
            let payments = paid(dec!(10), dates);
            let found = candidates(&payments, as_of);
            assert_eq!(found, one(cadence, dates[0], next));
            assert_eq!(candidates(&payments[1..], as_of), vec![], "{cadence:?}");
        }
    }

    #[test]
    fn month_ends_and_leap_days_keep_their_day() {
        let month_end = ["2025-11-30", "2025-12-31", "2026-01-31", "2026-02-28"];
        assert_eq!(
            candidates(&paid(dec!(10), &month_end), "2026-03-01"),
            one(Cadence::Monthly, "2025-12-31", "2026-03-31")
        );
        let leap_day = ["2024-02-29", "2025-02-28", "2026-02-28"];
        assert_eq!(
            candidates(&paid(dec!(10), &leap_day), "2026-03-01"),
            one(Cadence::Yearly, "2024-02-29", "2027-02-28")
        );
    }

    /// The date most payments are near is the anchor, also around the end of a
    /// month, whichever one was paid first.
    #[test]
    fn the_phase_nearest_to_the_payments_is_used() {
        let dates = ["2025-12-29", "2026-02-01", "2026-03-01", "2026-04-02"];
        assert_eq!(
            candidates(&paid(dec!(10), &dates), "2026-04-10"),
            one(Cadence::Monthly, "2026-02-01", "2026-05-01")
        );
    }

    #[test]
    fn one_payment_can_be_skipped_for_months_and_shorter_only() {
        let monthly = ["2026-01-05", "2026-03-05", "2026-04-05"];
        assert_eq!(
            candidates(&paid(dec!(10), &monthly), "2026-04-10"),
            one(Cadence::Monthly, "2026-01-05", "2026-05-05")
        );
        for dates in [
            &["2026-01-05", "2026-03-05", "2026-05-05"][..],
            &["2025-06-05", "2025-09-05", "2026-03-05"],
            &["2024-03-05", "2026-03-05"],
        ] {
            let as_of = dates[dates.len() - 1];
            assert_eq!(
                candidates(&paid(dec!(10), dates), as_of),
                vec![],
                "{dates:?}"
            );
        }
    }

    /// Payments still due are not missed, and one that is missed at the end
    /// counts apart from one skipped earlier. A series that stopped is not
    /// proposed.
    #[test]
    fn only_a_current_series_is_proposed() {
        let dates = ["2025-12-05", "2026-02-05", "2026-03-05"];
        let next = |as_of| {
            let found = candidates(&paid(dec!(10), &dates), as_of);
            found.first().map(|found| found.2.clone())
        };
        assert_eq!(next("2026-04-16").as_deref(), Some("2026-04-05"));
        assert_eq!(next("2026-04-17").as_deref(), Some("2026-05-05"));
        assert_eq!(next("2026-05-16").as_deref(), Some("2026-05-05"));
        assert_eq!(next("2026-05-17"), None);

        let yearly = paid(dec!(10), &["2025-03-05", "2026-03-05"]);
        assert_eq!(candidates(&yearly, "2027-03-19").len(), 1);
        assert_eq!(candidates(&yearly, "2027-03-20"), vec![]);
    }

    #[test]
    fn irregular_payments_and_two_in_one_slot_are_not_a_series() {
        for dates in [
            // Out of reach of every monthly phase.
            &["2026-01-05", "2026-02-12", "2026-03-05"][..],
            // Two on one day, and two in one slot.
            &["2026-01-05", "2026-01-05", "2026-02-05", "2026-03-05"],
            &["2026-01-05", "2026-02-05", "2026-02-07", "2026-03-05"],
            // Two plans of one price, half a month apart.
            &[
                "2026-01-05",
                "2026-01-20",
                "2026-02-05",
                "2026-02-20",
                "2026-03-05",
                "2026-03-25",
            ],
        ] {
            assert_eq!(
                candidates(&paid(dec!(10), dates), "2026-03-26"),
                vec![],
                "{dates:?}"
            );
        }
    }

    /// Payments 28 days apart are monthly, not every other fortnight.
    #[test]
    fn payments_four_weeks_apart_are_monthly() {
        let dates = ["2026-01-01", "2026-01-29", "2026-02-26"];
        let found = candidates(&paid(dec!(10), &dates), "2026-03-01");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, Cadence::Monthly);
    }

    /// The last payment is for January 9 counted from December 26, and for
    /// January 15 counted from January 1, so January 16 or 22 comes next.
    #[test]
    fn a_series_whose_next_date_is_unclear_is_not_proposed() {
        let clear = ["2025-12-19", "2025-12-26", "2026-01-01", "2026-01-09"];
        assert_eq!(
            candidates(&paid(dec!(10), &clear), "2026-01-13"),
            one(Cadence::Weekly, "2025-12-19", "2026-01-16")
        );
        let unclear = ["2025-12-19", "2025-12-26", "2026-01-01", "2026-01-12"];
        assert_eq!(candidates(&paid(dec!(10), &unclear), "2026-01-13"), vec![]);
    }

    /// A proposal does not come and go as days pass, which it would if phases
    /// were compared by the next date still due.
    #[test]
    fn a_proposal_stays_while_its_slots_pass() {
        let uneven = ["2026-03-02", "2026-03-09", "2026-03-17", "2026-03-24"];
        let payments = paid(dec!(10), &uneven);
        let mut day = date("2026-03-24");
        let mut found = Vec::new();
        while day < date("2026-05-01") {
            found.push(candidates(&payments, &day.to_string()).len());
            day = day.succ_opt().unwrap();
        }
        found.dedup();
        assert_eq!(found, [1, 0], "proposed until it is stale");
    }

    /// One payment at the edge of its slot does not hide a steady series,
    /// although counting from it is further from the other payments' dates.
    #[test]
    fn a_late_payment_keeps_the_schedule_of_the_others() {
        let dates = [
            "2023-03-25",
            "2023-06-24",
            "2023-09-24",
            "2023-12-25",
            "2024-03-25",
            "2024-06-24",
            "2024-10-01",
        ];
        assert_eq!(
            candidates(&paid(dec!(10), &dates), "2024-10-10"),
            one(Cadence::Quarterly, "2023-03-25", "2024-12-25")
        );
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig {
            cases: 5_000,
            failure_persistence: None,
            ..Default::default()
        })]

        /// Payments a day or less from their slots are found in any month:
        /// one series, of their cadence, with the slot that comes next.
        #[test]
        fn a_steady_series_is_always_found(
            cadence in 0..Cadence::ALL.len(),
            start in 0..1_500u64,
            jitters in proptest::collection::vec(-1..=1i64, 4..9),
        ) {
            let base = Schedule {
                cadence: Cadence::ALL[cadence],
                anchor: date("2022-01-01") + chrono::Days::new(start),
            };
            let slot = |index: usize| base.slot(i64::try_from(index).unwrap()).unwrap();
            let dates: Vec<NaiveDate> = jitters
                .iter()
                .enumerate()
                .map(|(index, days)| slot(index) + chrono::Duration::days(*days))
                .collect();
            let days: Vec<String> = dates.iter().map(NaiveDate::to_string).collect();
            let days: Vec<&str> = days.iter().map(String::as_str).collect();
            let found = candidates(&paid(dec!(10), &days), days[days.len() - 1]);
            proptest::prop_assert_eq!(found.len(), 1, "{:?}", &days);
            proptest::prop_assert_eq!(found[0].0, base.cadence);
            let off = date(&found[0].2) - slot(dates.len());
            proptest::prop_assert!(
                off.num_days().unsigned_abs() <= base.cadence.tolerance(),
                "{:?} after {:?}", &found[0], &days
            );
        }

        /// Whatever the payments, they follow one cadence at most, so the
        /// check that they do never hides a series.
        #[test]
        fn payments_follow_one_cadence(
            cadence in 0..Cadence::ALL.len(),
            start in 0..1_500u64,
            jitters in proptest::collection::vec(-8..=8i64, 2..9),
            skipped in proptest::option::of(1..8usize),
        ) {
            let base = Schedule {
                cadence: Cadence::ALL[cadence],
                anchor: date("2022-01-01") + chrono::Days::new(start),
            };
            let mut dates: Vec<NaiveDate> = (0..)
                .filter(|slot| Some(*slot) != skipped)
                .zip(&jitters)
                .map(|(slot, days)| {
                    base.slot(i64::try_from(slot).unwrap()).unwrap() + chrono::Duration::days(*days)
                })
                .collect();
            dates.sort_unstable();
            let followed = Cadence::ALL
                .into_iter()
                .filter(|cadence| !phases(*cadence, &dates).is_empty());
            proptest::prop_assert!(followed.count() <= 1);
        }
    }

    #[test]
    fn amounts_agree_within_five_percent_or_the_smallest_unit() {
        let cent = dec!(0.01);
        assert!(agrees(dec!(10.50), dec!(10), cent));
        assert!(agrees(dec!(9.50), dec!(10), cent));
        assert!(!agrees(dec!(10.51), dec!(10), cent));
        assert!(agrees(dec!(0.11), dec!(0.10), cent), "one cent");
        assert!(!agrees(dec!(0.12), dec!(0.10), cent));
        assert!(agrees(dec!(11), dec!(10), dec!(1)), "one yen");

        let dates = ["2026-01-05", "2026-02-05", "2026-03-05"];
        let series = |amounts: [Decimal; 3]| {
            let mut payments = paid(dec!(10), &dates);
            for (payment, amount) in payments.iter_mut().zip(amounts) {
                payment.amount = amount;
            }
            candidates(&payments, "2026-03-10")
        };
        let found = series([dec!(9.8), dec!(10.3), dec!(10)]);
        assert_eq!(found[0].3, dec!(10), "the last one is expected");
        // Each agrees with the next one, but the ends not with the middle.
        assert_eq!(series([dec!(9.40), dec!(9.8), dec!(10.31)]), vec![]);
        assert_eq!(series([dec!(10), dec!(10), dec!(12)]), vec![]);
    }

    /// One payee can have several plans, also on one day, beside payments that
    /// do not repeat.
    /// The amounts are within 5% of the one in the middle, not of each other.
    #[test]
    fn two_yearly_payments_are_one_series_within_five_percent_of_their_median() {
        for (second, count) in [(dec!(105), 1), (dec!(95), 1), (dec!(106), 0)] {
            let first = if second == dec!(95) {
                dec!(105)
            } else {
                dec!(95)
            };
            let mut payments = paid(first, &["2025-03-10"]);
            payments.extend(paid(second, &["2026-03-10"]));
            let candidates = found(&payments, &[], "2026-06-20").candidates;
            assert_eq!(candidates.len(), count, "{first}, {second}");
            if let Some((cadence, _, _, expected)) = candidates.first() {
                assert_eq!((*cadence, *expected), (Cadence::Yearly, second));
            }
        }
    }

    #[test]
    fn plans_of_different_amounts_are_found_apart() {
        let mut payments = paid(dec!(10), &["2026-01-05", "2026-02-05", "2026-03-05"]);
        payments.extend(paid(dec!(3), &["2026-01-05", "2026-02-05", "2026-03-06"]));
        payments.extend(paid(dec!(57), &["2026-01-19"]));
        let found = candidates(&payments, "2026-03-10");
        let amounts: Vec<Decimal> = found.iter().map(|found| found.3).collect();
        assert_eq!(amounts, [dec!(3), dec!(10)]);

        // Saving one leaves only the other to propose.
        let one = [saved("small", Cadence::Monthly, "2026-01-05", dec!(3))];
        let found = super::tests::found(&payments, &one, "2026-03-10");
        assert_eq!(found.candidates.len(), 1);
        assert_eq!(found.candidates[0].3, dec!(10));
        assert_eq!(found.members["small"].0.len(), 3);
        assert_eq!(found.members["small"].1.len(), 0);
    }

    /// A saved schedule keeps its payments when the phase that fits the
    /// window best has moved, whatever its status, which is not looked at.
    #[test]
    fn saved_schedules_claim_their_payments_first() {
        let payments = paid(
            dec!(10),
            &["2026-01-03", "2026-02-01", "2026-03-01", "2026-04-01"],
        );
        let unsaved = candidates(&payments, "2026-04-05");
        assert_eq!(unsaved[0].1, "2026-02-01", "the best phase is the 1st");
        let third = [saved("s", Cadence::Monthly, "2025-06-03", dec!(10))];
        let found = found(&payments, &third, "2026-04-05");
        assert_eq!(found.candidates, vec![]);
        assert_eq!(found.members["s"].0.len(), 4);
    }

    /// A payment belongs to one subscription and a slot has one payment: the
    /// nearest, else the one of the smaller ID. The rest stay unclaimed.
    #[test]
    fn membership_is_one_to_one() {
        let payments = paid(dec!(10), &["2026-01-05", "2026-01-07", "2026-02-06"]);
        let both = [
            saved("a", Cadence::Monthly, "2026-01-05", dec!(10)),
            saved("b", Cadence::Monthly, "2026-01-07", dec!(10)),
        ];
        let found = found(&payments, &both, "2026-02-10");
        let days = |id: &str| found.members[id].0.clone();
        assert_eq!(days("a"), ["2026-01-05", "2026-02-06"]);
        assert_eq!(days("b"), ["2026-01-07"]);

        let one = [both[0].clone()];
        let found = super::tests::found(&payments, &one, "2026-02-10");
        assert_eq!(found.members["a"].0, ["2026-01-05", "2026-02-06"]);
        assert_eq!(found.candidates, vec![]);
    }

    /// One whose amount varies takes any amount near a slot, the nearest in
    /// days when two are, and has no other price. A fixed one beside it
    /// keeps the payments of its amount.
    #[test]
    fn a_varying_amount_pays_its_slot_at_any_amount() {
        let mut payments = paid(dec!(80), &["2026-01-05"]);
        payments.extend(paid(dec!(131.4), &["2026-02-06"]));
        payments.extend(paid(dec!(64), &["2026-03-05"]));
        payments.extend(paid(dec!(64.5), &["2026-04-05"]));
        let fixed = saved("bill", Cadence::Monthly, "2026-01-05", dec!(80));
        let result = found(&payments, std::slice::from_ref(&fixed), "2026-04-10");
        assert_eq!(result.members["bill"].0, ["2026-01-05"]);
        assert_eq!(new_amount(&payments, &fixed), Some(dec!(64.5)));

        let varying = SavedSchedule {
            varies: true,
            ..fixed
        };
        let result = found(&payments, std::slice::from_ref(&varying), "2026-04-10");
        assert_eq!(result.members["bill"].0.len(), 4);
        assert_eq!(result.members["bill"].1.len(), 0);
        assert_eq!(result.candidates, vec![]);
        assert_eq!(new_amount(&payments, &varying), None);

        // A purchase two days after the bill is not the payment.
        payments.extend(paid(dec!(5), &["2026-04-07"]));
        let result = found(&payments, std::slice::from_ref(&varying), "2026-04-10");
        assert_eq!(result.members["bill"].0[3], "2026-04-05");

        // Another plan of the payee keeps the payments of its own amount.
        payments.extend(paid(dec!(12), &["2026-02-05", "2026-03-05", "2026-04-05"]));
        let plan = saved("plan", Cadence::Monthly, "2026-02-05", dec!(12));
        let result = found(&payments, &[varying, plan], "2026-04-10");
        assert_eq!(result.members["plan"].0.len(), 3);
        assert_eq!(
            result.members["bill"].0,
            ["2026-01-05", "2026-02-06", "2026-03-05", "2026-04-05"]
        );
    }

    /// A plan's payment, posted a day early on the day a varying bill is due,
    /// stays the plan's: the bill takes its own payment two days late.
    #[test]
    fn a_varying_amount_leaves_another_plan_its_payment() {
        let mut payments = paid(dec!(12), &["2026-02-05", "2026-03-06"]);
        payments.extend(paid(dec!(70), &["2026-02-07", "2026-03-05"]));
        let plan = saved("plan", Cadence::Monthly, "2026-02-06", dec!(12));
        let bill = SavedSchedule {
            varies: true,
            ..saved("bill", Cadence::Monthly, "2026-02-05", dec!(80))
        };
        let result = found(&payments, &[bill, plan], "2026-03-10");
        assert_eq!(result.members["plan"].0, ["2026-02-05", "2026-03-06"]);
        assert_eq!(result.members["bill"].0, ["2026-02-07", "2026-03-05"]);
    }

    fn new_amount(payments: &[Payment], saved: &SavedSchedule) -> Option<Decimal> {
        let (memberships, _) = detect(
            payments,
            std::slice::from_ref(saved),
            dec!(0.01),
            date("2026-06-20"),
        );
        memberships[0].new_amount(payments, saved, dec!(0.01))
    }

    /// Payments at a new price stay with the subscription, and two in a row
    /// that agree suggest it. At the new price, the old payments stay too.
    #[test]
    fn a_new_price_stays_with_its_subscription() {
        let mut payments = paid(dec!(10), &["2026-01-05", "2026-02-05", "2026-03-05"]);
        payments.extend(paid(dec!(12), &["2026-04-05"]));
        let old = saved("s", Cadence::Monthly, "2026-01-05", dec!(10));
        assert_eq!(new_amount(&payments, &old), None, "one may be an exception");

        payments.extend(paid(dec!(12.1), &["2026-05-05"]));
        payments.extend(paid(dec!(12), &["2026-06-05"]));
        assert_eq!(new_amount(&payments, &old), Some(dec!(12)));
        let result = found(&payments, std::slice::from_ref(&old), "2026-06-20");
        assert_eq!(result.candidates, vec![]);
        assert_eq!(result.members["s"].1.len(), 3);

        let mut uneven = payments.clone();
        uneven[5].amount = dec!(15);
        assert_eq!(
            new_amount(&uneven, &old),
            Some(dec!(12.1)),
            "the last two to agree"
        );
        uneven[4].amount = dec!(20);
        assert_eq!(new_amount(&uneven, &old), None, "they must agree");

        let new = saved("s", Cadence::Monthly, "2026-01-05", dec!(12));
        assert_eq!(new_amount(&payments, &new), None);
        let result = found(&payments, &[new], "2026-06-20");
        assert_eq!(result.candidates, vec![]);
        assert_eq!(result.members["s"].0.len(), 3);
        assert_eq!(result.members["s"].1.len(), 3);

        // Changed before the first payment at it, it has no members yet.
        let early = saved("s", Cadence::Monthly, "2026-01-05", dec!(12));
        assert_eq!(new_amount(&payments[..3], &early), None);
        let result = found(&payments[..3], &[early], "2026-03-20");
        assert_eq!(result.candidates, vec![]);
    }

    /// Its amount was never paid, or not for so long that those payments are
    /// not read. What was paid before it was last changed can be the old price.
    #[test]
    fn a_new_price_is_found_without_a_payment_at_the_saved_one() {
        let payments = paid(
            dec!(12),
            &["2026-02-05", "2026-03-05", "2026-04-05", "2026-05-05"],
        );
        for (changed_on, expected) in [
            ("2024-01-05", Some(dec!(12))),
            ("2026-03-20", Some(dec!(12))),
            ("2026-04-05", None),
        ] {
            let saved = SavedSchedule {
                changed_on: date(changed_on),
                ..saved("s", Cadence::Monthly, "2024-01-05", dec!(10))
            };
            assert_eq!(new_amount(&payments, &saved), expected, "{changed_on}");
            assert_eq!(found(&payments, &[saved], "2026-05-20").candidates, vec![]);
        }
    }

    /// A price that returns is paid before the saved one and after it, with
    /// none of it beside the saved one.
    #[test]
    fn a_price_that_returns_is_a_new_price() {
        let mut payments = paid(
            dec!(10),
            &[
                "2026-01-05",
                "2026-02-05",
                "2026-03-05",
                "2026-06-05",
                "2026-07-05",
            ],
        );
        payments.extend(paid(dec!(12), &["2026-04-05", "2026-05-05"]));
        let current = saved("s", Cadence::Monthly, "2026-01-05", dec!(12));
        assert_eq!(new_amount(&payments, &current), Some(dec!(10)));
        let result = found(&payments, std::slice::from_ref(&current), "2026-07-20");
        assert_eq!(result.candidates, vec![]);
        assert_eq!(result.members["s"].1.len(), 5);

        // One payment in a slot that was paid for makes it another plan.
        payments.extend(paid(dec!(10), &["2026-04-06", "2026-05-06"]));
        assert_eq!(new_amount(&payments, &current), None);
        let result = found(&payments, &[current], "2026-07-20");
        assert_eq!(result.members["s"].1, Vec::<String>::new());
    }

    /// Another plan is not the new price of a subscription that ended: it was
    /// paid beside it, or does not follow its schedule.
    #[test]
    fn another_plan_is_not_a_new_price() {
        let ended = saved("s", Cadence::Monthly, "2026-01-05", dec!(10));
        let mut payments = paid(dec!(10), &["2026-01-05", "2026-02-05", "2026-03-05"]);
        let months = ["2026-03-06", "2026-04-06", "2026-05-06", "2026-06-06"];
        payments.extend(paid(dec!(20), &months));
        assert_eq!(new_amount(&payments, &ended), None);
        let result = found(&payments, &[ended], "2026-06-20");
        assert_eq!(result.candidates.len(), 1);

        // Every day is near a weekly slot, so an old one could take anything.
        let weekly = saved("w", Cadence::Weekly, "2023-01-02", dec!(4));
        let result = found(&payments[3..], &[weekly], "2026-06-20");
        assert_eq!(result.members["w"], (vec![], vec![]));
        assert_eq!(result.candidates.len(), 1);
    }

    fn kept(payments: &[Payment], id: &str) -> Vec<Payment> {
        let keep = |payment: &Payment| Payment {
            subscription_id: Some(id.into()),
            ..payment.clone()
        };
        payments.iter().map(keep).collect()
    }

    /// A saved subscription that moved to other days no longer finds its
    /// payments. Those kept with it stay its own and are not found again as
    /// a series. A second plan paid on other days still is, and so are
    /// payments kept with a subscription that is gone.
    #[test]
    fn a_kept_payment_is_no_series_of_its_own() {
        let months = ["2026-01-05", "2026-02-05", "2026-03-05", "2026-04-05"];
        let moved = [saved("s", Cadence::Monthly, "2026-04-20", dec!(10))];
        let payments = paid(dec!(10), &months);
        assert_eq!(found(&payments, &moved, "2026-04-10").candidates.len(), 1);

        let own = kept(&payments, "s");
        let result = found(&own, &moved, "2026-04-10");
        assert_eq!(result.members["s"], (vec![], vec![]));
        assert_eq!(result.candidates, vec![]);
        let (memberships, _) = detect(&own, &moved, dec!(0.01), date("2026-04-10"));
        assert_eq!(memberships[0].linked, [0, 1, 2, 3]);

        let mut both = own.clone();
        let second = ["2026-01-12", "2026-02-12", "2026-03-12", "2026-04-12"];
        both.extend(paid(dec!(10), &second));
        let result = found(&both, &moved, "2026-04-15");
        assert_eq!(result.candidates.len(), 1, "{:?}", result.candidates);
        assert_eq!(result.candidates[0].2, "2026-05-12");

        let gone = kept(&payments, "gone");
        assert_eq!(found(&gone, &moved, "2026-04-10").candidates.len(), 1);
    }

    /// A payment kept with one subscription pays no slot of another, though
    /// that one expects its amount on its day.
    #[test]
    fn a_kept_payment_is_a_member_of_no_other() {
        let payments = kept(&paid(dec!(10), &["2026-01-05", "2026-02-05"]), "b");
        let both = [
            saved("a", Cadence::Monthly, "2026-01-05", dec!(10)),
            saved("b", Cadence::Monthly, "2026-01-20", dec!(10)),
        ];
        let result = found(&payments, &both, "2026-02-10");
        assert_eq!(result.members["a"], (vec![], vec![]));
        assert_eq!(result.candidates, vec![]);

        // Kept with the one that expects it, it pays its slots as before.
        let payments = kept(&payments, "a");
        let result = found(&payments, &both, "2026-02-10");
        assert_eq!(result.members["a"].0, ["2026-01-05", "2026-02-05"]);
    }
}
