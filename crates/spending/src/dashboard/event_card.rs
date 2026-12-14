//! The event a period is about: one under way, about to start, or just over.

use std::collections::HashMap;

use chrono::NaiveDate;
use wealthfolio_core::portfolio::dashboard_period::DayRange;
use wealthfolio_core::taxonomies::Category;

use super::model::{EventCard, EventCategory, EventPhase};
use crate::analytics::{DayBucket, EventSpendingSummary};
use crate::budget::service::top_category_id;

/// An event starting later than this isn't news yet.
const UPCOMING_DAYS: i64 = 30;
const RECENT_DAYS: i64 = 14;
/// Days that usual spending is averaged over, less those of the event.
const BASELINE_DAYS: i64 = 90;

struct Dated<'a> {
    summary: &'a EventSpendingSummary,
    start: NaiveDate,
    end: NaiveDate,
}

pub(super) fn event_card(
    summaries: &[EventSpendingSummary],
    by_day: &[DayBucket],
    range: DayRange,
    today: NaiveDate,
    meta: &HashMap<String, Category>,
) -> Option<EventCard> {
    let events: Vec<Dated> = summaries
        .iter()
        .filter_map(|summary| {
            Some(Dated {
                summary,
                start: calendar_day(&summary.start_date)?,
                end: calendar_day(&summary.end_date)?,
            })
        })
        .filter(|event| event.start <= range.to && event.end >= range.from)
        .collect();
    let (event, phase) = pick(&events, today)?;

    let total_days = (event.end - event.start).num_days() + 1;
    let spent = event.summary.total_spending.max(0.0);
    let elsewhere: f64 = by_day
        .iter()
        .filter(|day| {
            calendar_day(&day.date).is_some_and(|date| date < event.start || date > event.end)
        })
        .map(|day| day.outflow)
        .sum();
    let usual_per_day = elsewhere.max(0.0) / (BASELINE_DAYS - total_days).max(1) as f64;
    let usual = usual_per_day * total_days as f64;
    Some(EventCard {
        event_id: event.summary.event_id.clone(),
        name: event.summary.event_name.clone(),
        start: event.start,
        end: event.end,
        total_days,
        phase,
        currency: event.summary.currency.clone(),
        spent,
        transaction_count: event.summary.transaction_count,
        per_day: if total_days > 0 {
            spent / total_days as f64
        } else {
            0.0
        },
        typical_multiple: (usual > 0.0 && spent > 0.0).then(|| spent / usual),
        top_categories: top_categories(event.summary, meta),
    })
}

/// Event dates are stored as days, some with a time after them.
fn calendar_day(text: &str) -> Option<NaiveDate> {
    text.get(..10)?.parse().ok()
}

fn pick<'a, 'b>(events: &'b [Dated<'a>], today: NaiveDate) -> Option<(&'b Dated<'a>, EventPhase)> {
    if let Some(event) = events
        .iter()
        .find(|event| event.start <= today && event.end >= today)
    {
        let phase = EventPhase::Active {
            day: (today - event.start).num_days() + 1,
            days_left: (event.end - today).num_days(),
        };
        return Some((event, phase));
    }
    let next = events
        .iter()
        .filter(|event| event.start > today)
        .min_by_key(|event| event.start);
    if let Some(event) = next {
        let days_until = (event.start - today).num_days();
        if days_until <= UPCOMING_DAYS {
            return Some((event, EventPhase::Upcoming { days_until }));
        }
    }
    // The first of those ending last, as the list comes.
    let last = events
        .iter()
        .filter(|event| event.end < today)
        .rev()
        .max_by_key(|event| event.end)?;
    let days_since = (today - last.end).num_days();
    let phase = if days_since <= RECENT_DAYS {
        EventPhase::Recent { days_since }
    } else {
        EventPhase::Past
    };
    Some((last, phase))
}

fn top_categories(
    summary: &EventSpendingSummary,
    meta: &HashMap<String, Category>,
) -> Vec<EventCategory> {
    let mut totals: HashMap<Option<String>, EventCategory> = HashMap::new();
    for row in summary.by_category.values() {
        let top = row
            .category_id
            .as_deref()
            .map(|id| top_category_id(id, meta));
        let known = top.as_ref().and_then(|id| meta.get(id));
        totals
            .entry(top.clone())
            .or_insert_with(|| EventCategory {
                category_id: top.clone(),
                name: known.map_or_else(
                    || row.category_name.clone(),
                    |category| category.name.clone(),
                ),
                color: known
                    .map(|category| category.color.clone())
                    .or_else(|| row.color.clone()),
                icon: known.and_then(|category| category.icon.clone()),
                amount: 0.0,
            })
            .amount += row.amount;
    }
    let mut categories: Vec<EventCategory> = totals
        .into_values()
        .filter(|category| category.amount > 0.0)
        .collect();
    categories.sort_by(|a, b| {
        b.amount
            .total_cmp(&a.amount)
            .then_with(|| a.category_id.cmp(&b.category_id))
    });
    categories.truncate(2);
    categories
}

#[cfg(test)]
mod tests {
    //! Includes the cases of the web's `events-card.test.tsx`.
    use super::super::categories::tests::category;
    use super::*;
    use crate::analytics::EventCategorySpending;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn event(id: &str, start: &str, end: &str, total: f64) -> EventSpendingSummary {
        EventSpendingSummary {
            calculation_quality: Default::default(),
            event_id: id.into(),
            event_name: id.into(),
            event_type_id: "travel".into(),
            event_type_name: "Travel".into(),
            event_type_color: None,
            start_date: start.into(),
            end_date: end.into(),
            total_spending: total,
            transaction_count: 2,
            currency: "USD".into(),
            by_category: HashMap::new(),
            daily_spending: HashMap::new(),
        }
    }

    fn card(
        events: &[EventSpendingSummary],
        by_day: &[DayBucket],
        today: &str,
    ) -> Option<EventCard> {
        let range = DayRange {
            from: day("2026-01-01"),
            to: day("2026-12-31"),
        };
        event_card(events, by_day, range, day(today), &HashMap::new())
    }

    fn phase(events: &[EventSpendingSummary], today: &str) -> Option<(String, EventPhase)> {
        card(events, &[], today).map(|card| (card.event_id, card.phase))
    }

    #[test]
    fn an_event_under_way_comes_first_then_the_next_then_the_last() {
        let events = [
            event("past", "2026-05-01", "2026-05-05", 10.0),
            event("later", "2026-07-20", "2026-07-25", 0.0),
            event("next", "2026-07-01", "2026-07-04T00:00:00Z", 0.0),
        ];
        assert_eq!(
            phase(&events, "2026-07-02"),
            Some((
                "next".into(),
                EventPhase::Active {
                    day: 2,
                    days_left: 2
                }
            ))
        );
        assert_eq!(
            phase(&events, "2026-06-21"),
            Some(("next".into(), EventPhase::Upcoming { days_until: 10 }))
        );
        assert_eq!(
            phase(&events, "2026-05-15"),
            Some(("past".into(), EventPhase::Recent { days_since: 10 }))
        );
        assert_eq!(
            phase(&events, "2026-05-25"),
            Some(("past".into(), EventPhase::Past))
        );
        assert_eq!(phase(&events, "2026-03-31"), None);
        assert_eq!(phase(&[], "2026-04-01"), None);
    }

    #[test]
    fn spending_is_compared_with_the_days_outside_the_event() {
        let outflow = |date: &str, outflow: f64| DayBucket {
            date: date.into(),
            income: 0.0,
            outflow,
        };
        let days = [outflow("2026-04-01", 850.0), outflow("2026-05-02", 400.0)];
        let events = [event("trip", "2026-05-01", "2026-05-05", 100.0)];
        let shown = card(&events, &days, "2026-05-10").unwrap();
        // 850 over the 85 other days is 10 a day, 50 for five days.
        assert_eq!(shown.typical_multiple, Some(2.0));
        assert_eq!((shown.total_days, shown.per_day), (5, 20.0));
        assert_eq!(
            card(&events, &[], "2026-05-10").unwrap().typical_multiple,
            None
        );
        // A refunded event never shows a negative total.
        let refunded = [event("trip", "2026-05-01", "2026-05-05", -20.0)];
        assert_eq!(card(&refunded, &days, "2026-05-10").unwrap().spent, 0.0);
    }

    #[test]
    fn the_two_largest_top_level_categories_are_listed() {
        let meta = HashMap::from([
            category("food", "Food", None),
            category("dining", "Dining", Some("food")),
            category("cafes", "Cafes", Some("food")),
            category("home", "Home", None),
        ]);
        let mut trip = event("trip", "2026-05-01", "2026-05-05", 100.0);
        for (id, amount) in [
            (Some("dining"), 30.0),
            (Some("cafes"), 20.0),
            (Some("home"), 10.0),
            (None, 40.0),
        ] {
            trip.by_category.insert(
                id.unwrap_or("uncategorized").into(),
                EventCategorySpending {
                    category_id: id.map(str::to_string),
                    category_name: id.unwrap_or("Uncategorized").into(),
                    color: None,
                    amount,
                    transaction_count: 1,
                },
            );
        }
        let top: Vec<_> = top_categories(&trip, &meta)
            .into_iter()
            .map(|category| (category.category_id, category.amount))
            .collect();
        assert_eq!(top, [(Some("food".into()), 50.0), (None, 40.0)]);
    }
}
