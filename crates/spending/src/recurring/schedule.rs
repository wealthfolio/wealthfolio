//! When a recurring payment is due: slots repeated from an anchor date.

use chrono::{Datelike, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};

/// A payment may post this many days after its slot's tolerance before the
/// slot counts as missed.
pub const POSTING_GRACE_DAYS: u64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cadence {
    Weekly,
    Biweekly,
    Monthly,
    Quarterly,
    Yearly,
}

impl Cadence {
    pub const ALL: [Self; 5] = [
        Self::Weekly,
        Self::Biweekly,
        Self::Monthly,
        Self::Quarterly,
        Self::Yearly,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Weekly => "weekly",
            Self::Biweekly => "biweekly",
            Self::Monthly => "monthly",
            Self::Quarterly => "quarterly",
            Self::Yearly => "yearly",
        }
    }

    pub fn try_parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == value)
    }

    /// How many days a payment may be from its slot. Less than half the time
    /// between slots, so a payment is near one slot at most.
    pub fn tolerance(self) -> u64 {
        match self {
            Self::Weekly | Self::Biweekly => 3,
            Self::Monthly => 4,
            Self::Quarterly | Self::Yearly => 7,
        }
    }

    /// The fewest payments that show this cadence.
    pub(super) fn min_payments(self) -> usize {
        match self {
            Self::Weekly => 4,
            Self::Biweekly | Self::Monthly | Self::Quarterly => 3,
            Self::Yearly => 2,
        }
    }

    /// The most slots without a payment between the first and the last one.
    pub(super) fn max_skipped(self) -> i64 {
        match self {
            Self::Weekly | Self::Biweekly | Self::Monthly => 1,
            Self::Quarterly | Self::Yearly => 0,
        }
    }

    pub fn payments_per_year(self) -> u32 {
        match self {
            Self::Weekly => 52,
            Self::Biweekly => 26,
            Self::Monthly => 12,
            Self::Quarterly => 4,
            Self::Yearly => 1,
        }
    }

    fn step(self) -> Step {
        match self {
            Self::Weekly => Step::Days(7),
            Self::Biweekly => Step::Days(14),
            Self::Monthly => Step::Months(1),
            Self::Quarterly => Step::Months(3),
            Self::Yearly => Step::Months(12),
        }
    }
}

enum Step {
    Days(i64),
    Months(i64),
}

/// A cadence and one of its dates. Slot 0 is the anchor. Slots before and
/// after it are counted from the anchor itself, so one on the 31st or on
/// February 29 returns to that day after the months that do not have it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub cadence: Cadence,
    pub anchor: NaiveDate,
}

/// What a schedule expects next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub date: NaiveDate,
    /// How many slots passed without a payment before it, and the first.
    pub missed: i64,
    pub first_missed: Option<NaiveDate>,
}

impl Schedule {
    /// None outside the dates the calendar has.
    pub fn slot(&self, index: i64) -> Option<NaiveDate> {
        match self.cadence.step() {
            Step::Days(days) => {
                let days = index.checked_mul(days)?;
                let distance = Days::new(days.unsigned_abs());
                if days < 0 {
                    self.anchor.checked_sub_days(distance)
                } else {
                    self.anchor.checked_add_days(distance)
                }
            }
            Step::Months(months) => {
                let months = index.checked_mul(months)?;
                let distance = Months::new(u32::try_from(months.unsigned_abs()).ok()?);
                if months < 0 {
                    self.anchor.checked_sub_months(distance)
                } else {
                    self.anchor.checked_add_months(distance)
                }
            }
        }
    }

    /// The slot nearest a date and how many days away it is.
    pub fn nearest(&self, date: NaiveDate) -> Option<(i64, u64)> {
        let about = match self.cadence.step() {
            Step::Days(days) => (date - self.anchor).num_days() / days,
            Step::Months(months) => {
                let month = |date: NaiveDate| i64::from(date.year()) * 12 + i64::from(date.month());
                (month(date) - month(self.anchor)) / months
            }
        };
        (about - 1..=about + 1)
            .filter_map(|index| {
                let days = (self.slot(index)? - date).num_days().unsigned_abs();
                Some((index, days))
            })
            .min_by_key(|(index, days)| (*days, *index))
    }

    /// The slot a payment on this date is for, and how many days away it is.
    pub fn slot_of(&self, date: NaiveDate) -> Option<(i64, u64)> {
        self.nearest(date)
            .filter(|(_, days)| *days <= self.cadence.tolerance())
    }

    /// The first slot after the last paid one that is not missed. Nothing is
    /// missed when no slot was paid, because there is no history to tell from.
    pub fn next_due(&self, last_paid: Option<i64>, as_of: NaiveDate) -> Option<Due> {
        let grace = Days::new(self.cadence.tolerance() + POSTING_GRACE_DAYS);
        let passed = |date: NaiveDate| Some(date.checked_add_days(grace)? < as_of);
        let mut index = match last_paid {
            Some(index) => index + 1,
            None => self.nearest(as_of.checked_sub_days(grace)?)?.0 - 1,
        };
        let mut due = Due {
            date: self.slot(index)?,
            missed: 0,
            first_missed: None,
        };
        while passed(due.date)? {
            if last_paid.is_some() {
                due.missed += 1;
                due.first_missed.get_or_insert(due.date);
            }
            index += 1;
            due.date = self.slot(index)?;
        }
        Some(due)
    }

    /// Whether both are due on the same dates, allowing for how far payments
    /// may be from them.
    pub fn matches(&self, other: &Self) -> bool {
        self.cadence == other.cadence
            && (self.slot_of(other.anchor).is_some() || other.slot_of(self.anchor).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn schedule(cadence: Cadence, anchor: &str) -> Schedule {
        Schedule {
            cadence,
            anchor: date(anchor),
        }
    }

    fn slots(schedule: &Schedule, indexes: std::ops::RangeInclusive<i64>) -> Vec<String> {
        indexes
            .map(|index| schedule.slot(index).unwrap().to_string())
            .collect()
    }

    #[test]
    fn slots_repeat_from_the_anchor_in_both_directions() {
        assert_eq!(
            slots(&schedule(Cadence::Weekly, "2026-03-04"), -1..=1),
            ["2026-02-25", "2026-03-04", "2026-03-11"]
        );
        assert_eq!(
            slots(&schedule(Cadence::Biweekly, "2026-03-04"), -1..=1),
            ["2026-02-18", "2026-03-04", "2026-03-18"]
        );
        assert_eq!(
            slots(&schedule(Cadence::Quarterly, "2026-11-30"), -1..=1),
            ["2026-08-30", "2026-11-30", "2027-02-28"]
        );
    }

    #[test]
    fn a_day_some_months_lack_comes_back() {
        assert_eq!(
            slots(&schedule(Cadence::Monthly, "2026-01-31"), -2..=3),
            [
                "2025-11-30",
                "2025-12-31",
                "2026-01-31",
                "2026-02-28",
                "2026-03-31",
                "2026-04-30"
            ]
        );
        assert_eq!(
            slots(&schedule(Cadence::Yearly, "2024-02-29"), -1..=4),
            [
                "2023-02-28",
                "2024-02-29",
                "2025-02-28",
                "2026-02-28",
                "2027-02-28",
                "2028-02-29"
            ]
        );
    }

    #[test]
    fn a_payment_is_for_the_one_slot_within_tolerance() {
        for (cadence, tolerance) in [
            (Cadence::Weekly, 3),
            (Cadence::Biweekly, 3),
            (Cadence::Monthly, 4),
            (Cadence::Quarterly, 7),
            (Cadence::Yearly, 7),
        ] {
            let schedule = schedule(cadence, "2024-01-15");
            for index in [-3, 0, 5] {
                let slot = schedule.slot(index).unwrap();
                for days in 0..=tolerance {
                    let found = Some((index, days));
                    assert_eq!(schedule.slot_of(slot + Days::new(days)), found);
                    assert_eq!(schedule.slot_of(slot - Days::new(days)), found);
                }
                if cadence != Cadence::Weekly {
                    let outside = slot + Days::new(tolerance + 1);
                    assert_eq!(schedule.slot_of(outside), None, "{cadence:?}");
                }
            }
        }
        // Across the end of a month, and of a year.
        let first = schedule(Cadence::Monthly, "2026-01-01");
        assert_eq!(first.slot_of(date("2025-12-29")), Some((0, 3)));
        assert_eq!(first.slot_of(date("2026-03-28")), Some((3, 4)));
    }

    #[test]
    fn a_slot_is_missed_only_after_its_tolerance_and_grace() {
        let monthly = schedule(Cadence::Monthly, "2026-01-10");
        let due = |last_paid, as_of: &str| {
            let due = monthly.next_due(last_paid, date(as_of)).unwrap();
            let first = due.first_missed.map(|date| date.to_string());
            (due.date.to_string(), due.missed, first)
        };
        assert_eq!(
            due(Some(0), "2026-02-21"),
            ("2026-02-10".into(), 0, None),
            "the last day of grace"
        );
        let missed = Some("2026-02-10".to_string());
        assert_eq!(
            due(Some(0), "2026-02-22"),
            ("2026-03-10".into(), 1, missed.clone())
        );
        assert_eq!(due(Some(0), "2026-04-01"), ("2026-04-10".into(), 2, missed));
        // A payment can be early for a slot still to come.
        assert_eq!(due(Some(1), "2026-02-06"), ("2026-03-10".into(), 0, None));
        // Without a payment nothing is missed.
        assert_eq!(due(None, "2026-04-01"), ("2026-04-10".into(), 0, None));
        assert_eq!(due(None, "2026-04-15"), ("2026-04-10".into(), 0, None));
    }

    #[test]
    fn schedules_match_within_the_tolerance_of_one_cadence() {
        let on = |cadence, day: &str| schedule(cadence, day);
        let third = on(Cadence::Monthly, "2026-01-03");
        assert!(third.matches(&on(Cadence::Monthly, "2026-06-07")));
        assert!(third.matches(&on(Cadence::Monthly, "2025-12-30")));
        assert!(!third.matches(&on(Cadence::Monthly, "2026-06-08")));
        assert!(!third.matches(&on(Cadence::Quarterly, "2026-01-03")));
        let last = on(Cadence::Monthly, "2026-01-31");
        assert!(last.matches(&on(Cadence::Monthly, "2026-02-28")));
        assert!(!on(Cadence::Biweekly, "2026-01-05").matches(&on(Cadence::Biweekly, "2026-01-12")));
    }
}
