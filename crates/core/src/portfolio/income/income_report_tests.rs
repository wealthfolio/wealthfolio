//! Unit tests for the income report.

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use wealthfolio_portfolio_engine as engine;

use super::income_dividends::DividendPerShare;
use super::income_report::{
    build_income_report, BalanceHistory, HeldNow, IncomeReport, IncomeReportHolding,
    IncomeReportInput, IncomeReportMonth, Payment,
};
use crate::portfolio::snapshot::{AccountStateSnapshot, Position, SnapshotSource};

fn day(date: &str) -> NaiveDate {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("a YYYY-MM-DD date")
}

/// A dividend of `asset` in account `acc`, in the base currency.
fn dividend(date: &str, asset: &str, amount: Decimal) -> Payment {
    Payment {
        date: day(date),
        income_type: "DIVIDEND".to_string(),
        asset_id: asset.to_string(),
        asset_kind: "INVESTMENT".to_string(),
        symbol: asset.to_string(),
        name: asset.to_string(),
        account_id: "acc".to_string(),
        account_name: "acc".to_string(),
        currency: "USD".to_string(),
        original_amount: amount,
        amount: Some(amount),
        amount_today: Some(amount),
    }
}

fn cash_interest(date: &str, amount: Decimal) -> Payment {
    Payment {
        income_type: "INTEREST".to_string(),
        asset_kind: "CASH".to_string(),
        ..dividend(date, "CASH", amount)
    }
}

fn state(date: &str, units: &[(&str, Decimal)], cash: Decimal) -> AccountStateSnapshot {
    AccountStateSnapshot {
        snapshot_date: day(date),
        positions: units
            .iter()
            .map(|(asset, quantity)| {
                let position = Position {
                    asset_id: asset.to_string(),
                    quantity: *quantity,
                    ..Default::default()
                };
                (asset.to_string(), position)
            })
            .collect(),
        cash_balances: HashMap::from([("USD".to_string(), cash)]),
        ..Default::default()
    }
}

/// Today is 2026-06-15; the period is the year to date.
struct Setup {
    start: Option<&'static str>,
    end: &'static str,
    payments: Vec<Payment>,
    accounts: Vec<(&'static str, Vec<AccountStateSnapshot>)>,
    splits: Vec<engine::SplitEvent>,
    held: Vec<(&'static str, Decimal, Option<Decimal>, Option<Decimal>)>,
    dividends: Vec<(&'static str, Vec<DividendPerShare>)>,
    unconverted_dividends: Vec<(String, String)>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            start: Some("2026-01-01"),
            end: "2026-06-15",
            payments: Vec::new(),
            accounts: Vec::new(),
            splits: Vec::new(),
            held: Vec::new(),
            dividends: Vec::new(),
            unconverted_dividends: Vec::new(),
        }
    }
}

impl Setup {
    fn report(self) -> IncomeReport {
        let today = day("2026-06-15");
        let mut history = BalanceHistory::default();
        for (account, states) in self.accounts {
            history.add_account(account, states, &self.splits, today);
        }
        build_income_report(IncomeReportInput {
            currency: "USD".to_string(),
            today,
            start: self.start.map(day),
            end: day(self.end),
            payments: self.payments,
            history,
            held: self
                .held
                .into_iter()
                .map(|(asset, quantity, value, cost)| {
                    (
                        asset.to_string(),
                        HeldNow {
                            symbol: asset.to_string(),
                            name: asset.to_string(),
                            quantity,
                            value,
                            cost,
                        },
                    )
                })
                .collect(),
            dividends: self
                .dividends
                .into_iter()
                .map(|(asset, dividends)| (asset.to_string(), dividends))
                .collect(),
            unconverted_dividends: self.unconverted_dividends,
            incomplete_accounts: Vec::new(),
        })
    }
}

fn holding<'a>(report: &'a IncomeReport, asset: &str) -> &'a IncomeReportHolding {
    report
        .holdings
        .iter()
        .find(|holding| holding.asset_id == asset)
        .expect("the asset is listed")
}

fn month<'a>(report: &'a IncomeReport, key: &str) -> &'a IncomeReportMonth {
    report
        .months
        .iter()
        .find(|month| month.month == key)
        .expect("the month is covered")
}

#[test]
fn a_period_counts_both_its_days_and_compares_the_same_dates_a_year_earlier() {
    let report = Setup {
        start: Some("2026-02-10"),
        end: "2026-04-20",
        payments: vec![
            dividend("2025-02-09", "KO", dec!(1000)),
            dividend("2025-02-10", "KO", dec!(30)),
            dividend("2025-04-20", "KO", dec!(50)),
            dividend("2025-04-21", "KO", dec!(1000)),
            dividend("2026-02-09", "KO", dec!(1000)),
            dividend("2026-02-10", "KO", dec!(40)),
            cash_interest("2026-03-05", dec!(10)),
            dividend("2026-04-20", "KO", dec!(50)),
            dividend("2026-04-21", "KO", dec!(1000)),
        ],
        ..Default::default()
    }
    .report();

    assert_eq!(report.received, dec!(100));
    assert_eq!(report.dividends, dec!(90));
    assert_eq!(report.interest, dec!(10));
    assert_eq!(report.previous, Some(dec!(80)));
    assert_eq!(report.growth, Some(dec!(0.25)));
    // A period that ended before today shows its own months only.
    let keys: Vec<_> = report.months.iter().map(|m| m.month.as_str()).collect();
    assert_eq!(keys, ["2026-02", "2026-03", "2026-04"]);
    assert_eq!(month(&report, "2026-02").previous, dec!(30));
    assert_eq!(month(&report, "2026-04").received, dec!(50));
    assert!(report.months.iter().all(|m| m.estimated.is_zero()));
}

#[test]
fn all_time_starts_with_the_first_income_and_has_no_comparison() {
    let report = Setup {
        start: None,
        payments: vec![
            dividend("2024-11-03", "KO", dec!(5)),
            dividend("2026-01-02", "KO", dec!(7)),
        ],
        ..Default::default()
    }
    .report();

    assert_eq!(report.received, dec!(12));
    assert_eq!((report.previous, report.growth), (None, None));
    assert_eq!(report.months[0].month, "2024-11");
    assert_eq!(report.months.last().unwrap().month, "2027-06");
}

#[test]
fn a_period_of_more_than_a_year_has_no_comparison() {
    let previous_from = |start| {
        Setup {
            start: Some(start),
            payments: vec![dividend("2024-07-01", "KO", dec!(5))],
            ..Default::default()
        }
        .report()
        .previous
    };
    assert_eq!(previous_from("2025-06-16"), Some(dec!(5)));
    assert_eq!(previous_from("2023-06-16"), None);
}

#[test]
fn income_dated_after_today_is_left_out() {
    let report = Setup {
        payments: vec![dividend("2026-06-16", "KO", dec!(5))],
        ..Default::default()
    }
    .report();

    assert!(report.received.is_zero());
    assert!(report.holdings.is_empty());
}

#[test]
fn payments_repeat_a_year_later_on_the_units_held_now() {
    // 100 units a year ago, 150 since March.
    let report = Setup {
        payments: vec![
            // More than a year ago: no longer part of a year of payments.
            dividend("2025-06-15", "KO", dec!(99)),
            dividend("2025-09-10", "KO", dec!(20)),
            dividend("2026-04-10", "KO", dec!(30)),
        ],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("KO", dec!(100))], dec!(0)),
                state("2026-03-01", &[("KO", dec!(150))], dec!(0)),
            ],
        )],
        held: vec![("KO", dec!(150), Some(dec!(1000)), Some(dec!(800)))],
        ..Default::default()
    }
    .report();

    // 0.20 and 0.20 a unit.
    assert_eq!(report.next_year, Some(dec!(60)));
    assert_eq!(month(&report, "2026-09").estimated, dec!(30));
    assert_eq!(month(&report, "2027-04").estimated, dec!(30));
    assert_eq!(report.yield_on_value, Some(dec!(0.06)));
    assert_eq!(report.yield_on_cost, Some(dec!(0.075)));
    assert_eq!(holding(&report, "KO").yield_on_value, Some(dec!(0.06)));
    assert_eq!(report.short_history_count, 0);
}

#[test]
fn a_reinvested_payment_was_made_on_the_units_held_before_it() {
    let report = Setup {
        payments: vec![dividend("2026-04-10", "KO", dec!(100))],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("KO", dec!(100))], dec!(0)),
                state("2026-04-10", &[("KO", dec!(200))], dec!(0)),
            ],
        )],
        held: vec![("KO", dec!(200), None, None)],
        ..Default::default()
    }
    .report();

    assert_eq!(report.next_year, Some(dec!(200)));
}

#[test]
fn units_sold_shortly_before_a_payment_were_paid_too() {
    let report = Setup {
        payments: vec![dividend("2026-03-20", "KO", dec!(50))],
        accounts: vec![(
            "acc",
            vec![
                state("2025-01-02", &[("KO", dec!(100))], dec!(0)),
                state("2026-03-10", &[("KO", dec!(1))], dec!(0)),
            ],
        )],
        held: vec![("KO", dec!(1), Some(dec!(10)), None)],
        ..Default::default()
    }
    .report();

    assert_eq!(report.next_year, Some(dec!(0.5)));
    assert_eq!(report.yield_on_value, Some(dec!(0.05)));
}

/// What `payments` of 30 make the next 12 months on 2026-06-15.
fn next_year_after(payments: &[&str]) -> Option<Decimal> {
    Setup {
        payments: payments
            .iter()
            .map(|date| dividend(date, "KO", dec!(30)))
            .collect(),
        accounts: vec![(
            "acc",
            vec![state("2025-01-02", &[("KO", dec!(10))], dec!(0))],
        )],
        held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
        ..Default::default()
    }
    .report()
    .next_year
}

#[test]
fn a_first_dividend_counts_once_its_amount_is_announced() {
    let announced = |amount| per_share("2026-06-20", Some("2026-07-01"), amount);
    let report = |payments, amount| holding_ko("2026-05-01", payments, vec![announced(amount)]);
    assert_eq!(
        upcoming(&report(vec![], Some(dec!(1)))),
        vec![row("2026-07-01", dec!(10), false, true)]
    );
    assert!(upcoming(&report(vec![], None)).is_empty());
    // A payer the provider has no past of: what was recorded says more.
    let recorded = Setup {
        payments: vec![dividend("2026-03-10", "KO", dec!(9))],
        accounts: vec![(
            "acc",
            vec![state("2025-01-02", &[("KO", dec!(10))], dec!(0))],
        )],
        held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
        dividends: vec![("KO", vec![announced(Some(dec!(1)))])],
        ..Default::default()
    }
    .report();
    assert_eq!(
        upcoming(&recorded),
        vec![row("2027-03-10", dec!(9), true, false)]
    );
}

#[test]
fn recording_a_payment_changes_nothing_about_what_is_expected() {
    let held = || vec![state("2025-01-01", &[("KO", dec!(10))], dec!(0))];
    let paid = |account: &str, date| Payment {
        account_id: account.to_string(),
        ..dividend(date, "KO", dec!(11))
    };
    // The one of June 1, paid on `payment_date`.
    let report = |payment_date, payments| {
        let mut dividends = quarterly();
        dividends[4].payment_date = Some(day(payment_date));
        Setup {
            payments,
            accounts: vec![
                ("acc", held()),
                ("other", held()),
                ("cash", vec![state("2025-01-01", &[], dec!(100))]),
            ],
            held: vec![("KO", dec!(20), Some(dec!(2000)), None)],
            dividends: vec![("KO", dividends)],
            ..Default::default()
        }
        .report()
    };
    for (payment_date, next) in [
        ("2026-06-20", "2026-06-20"),
        ("2026-06-16", "2026-06-16"),
        // Past its date, recorded or not, it is the one of a year later.
        ("2026-06-15", "2027-06-15"),
        ("2026-06-12", "2027-06-12"),
    ] {
        for payments in [
            vec![],
            // Early, by one broker, by both, or into an account for cash.
            vec![paid("acc", "2026-06-14")],
            vec![paid("acc", "2026-06-01"), paid("other", "2026-06-15")],
            vec![paid("cash", "2026-06-15")],
        ] {
            let report = report(payment_date, payments);
            assert_eq!(report.next_year, Some(dec!(84)), "{payment_date}");
            assert_eq!(report.upcoming.len(), 4, "{payment_date}");
            assert!(
                report
                    .upcoming
                    .iter()
                    .any(|payment| payment.date == day(next) && payment.amount == dec!(22)),
                "{payment_date}"
            );
            // Half of it in each account that holds the shares.
            for account in ["acc", "other"] {
                let estimated: Decimal = report
                    .months
                    .iter()
                    .flat_map(|month| &month.items)
                    .filter(|item| item.account_id == account)
                    .map(|item| item.estimated)
                    .sum();
                assert_eq!(estimated, dec!(42), "{payment_date}");
            }
        }
    }
}

#[test]
fn shares_moved_to_another_broker_pay_as_before() {
    let paid = |date, account: &str| Payment {
        account_id: account.to_string(),
        ..dividend(date, "KO", dec!(10))
    };
    let report = |dividends| {
        Setup {
            payments: vec![
                paid("2025-09-10", "old"),
                paid("2025-12-10", "old"),
                paid("2026-03-20", "new"),
                paid("2026-06-10", "new"),
            ],
            // Some days in neither.
            accounts: vec![
                (
                    "old",
                    vec![
                        state("2025-01-01", &[("KO", dec!(10))], dec!(0)),
                        state("2026-02-01", &[], dec!(0)),
                    ],
                ),
                (
                    "new",
                    vec![state("2026-02-06", &[("KO", dec!(10))], dec!(0))],
                ),
            ],
            held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
            dividends,
            ..Default::default()
        }
        .report()
    };
    let recorded = report(vec![]);
    assert_eq!(recorded.next_year, Some(dec!(40)));
    // Paid where the shares are now.
    let accounts: BTreeSet<_> = recorded
        .months
        .iter()
        .flat_map(|month| &month.items)
        .filter(|item| !item.estimated.is_zero())
        .map(|item| item.account_id.as_str())
        .collect();
    assert_eq!(accounts, BTreeSet::from(["new"]));
    assert_eq!(report(vec![("KO", quarterly())]).upcoming.len(), 4);
}

#[test]
fn a_recorded_payment_is_expected_in_the_account_it_was_paid_into() {
    let held = |units| vec![state("2025-01-01", &[("KO", units)], dec!(0))];
    let report = Setup {
        payments: vec![dividend("2026-04-10", "KO", dec!(40))],
        // The other one records its holdings only.
        accounts: vec![("acc", held(dec!(10))), ("other", held(dec!(30)))],
        held: vec![("KO", dec!(40), Some(dec!(1000)), None)],
        ..Default::default()
    }
    .report();
    let april = &month(&report, "2027-04").items;
    assert_eq!(april.len(), 1);
    assert_eq!(
        (april[0].account_id.as_str(), april[0].estimated),
        ("acc", dec!(40))
    );
}

#[test]
fn a_bonus_is_not_interest_that_came_early() {
    let interest = cash_interest("2025-06-23", dec!(20));
    let bonus = |date, kind: &str, currency: &str| Payment {
        income_type: kind.to_string(),
        currency: currency.to_string(),
        ..cash_interest(date, dec!(5))
    };
    let next_year = |other| {
        Setup {
            payments: vec![interest.clone(), other],
            accounts: vec![("acc", vec![state("2025-01-02", &[], dec!(1000))])],
            ..Default::default()
        }
        .report()
        .upcoming
        .iter()
        .any(|payment| payment.date == day("2026-06-23"))
    };
    assert!(next_year(bonus("2026-06-12", "OTHER_INCOME", "USD")));
    assert!(next_year(bonus("2026-06-12", "INTEREST", "EUR")));
    assert!(!next_year(bonus("2026-06-12", "INTEREST", "USD")));
}

#[test]
fn a_payment_that_came_earlier_than_last_year_counts_once() {
    // Yearly, paid on 23 June last year and on 12 June this year.
    assert_eq!(
        next_year_after(&["2025-06-23", "2026-06-12"]),
        Some(dec!(30))
    );
    // Two payments in June of both years are two.
    assert_eq!(
        next_year_after(&["2025-06-12", "2025-06-23", "2026-06-12"]),
        Some(dec!(60))
    );
    // One came early, so only one of last year's is left out.
    assert_eq!(
        next_year_after(&["2025-06-18", "2025-06-24", "2026-06-12"]),
        Some(dec!(60))
    );
    // Monthly: the last payment isn't the next one come early.
    assert_eq!(
        next_year_after(&["2025-06-20", "2026-05-20"]),
        Some(dec!(60))
    );
}

#[test]
fn upcoming_payments_do_not_depend_on_the_period() {
    let report = |end| {
        Setup {
            end,
            payments: vec![dividend("2025-06-23", "KO", dec!(30))],
            accounts: vec![(
                "acc",
                vec![state("2025-01-02", &[("KO", dec!(10))], dec!(0))],
            )],
            held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
            ..Default::default()
        }
        .report()
    };
    for (end, in_months) in [("2026-06-15", dec!(30)), ("2026-06-10", dec!(0))] {
        let report = report(end);
        assert_eq!(
            upcoming(&report),
            vec![row("2026-06-23", dec!(30), true, false)]
        );
        // A period that ended earlier shows none of it in its months.
        let estimated: Decimal = report.months.iter().map(|month| month.estimated).sum();
        assert_eq!(estimated, in_months);
    }
}

#[test]
fn a_split_since_a_payment_does_not_multiply_it() {
    let report = Setup {
        payments: vec![dividend("2026-02-10", "NVDA", dec!(40))],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("NVDA", dec!(10))], dec!(0)),
                state("2026-05-01", &[("NVDA", dec!(100))], dec!(0)),
            ],
        )],
        splits: vec![engine::SplitEvent {
            asset: engine::model::AssetId::new("NVDA"),
            split_date: day("2026-05-01"),
            ratio: dec!(10),
        }],
        held: vec![("NVDA", dec!(100), Some(dec!(4000)), None)],
        ..Default::default()
    }
    .report();

    assert_eq!(report.next_year, Some(dec!(40)));
    assert_eq!(report.yield_on_value, Some(dec!(0.01)));
}

#[test]
fn a_dividend_paid_into_another_account_is_spread_over_the_units_that_earned_it() {
    let paid_elsewhere = Payment {
        account_id: "usd".to_string(),
        account_name: "usd".to_string(),
        ..dividend("2026-04-10", "KO", dec!(50))
    };
    let report = Setup {
        payments: vec![paid_elsewhere],
        accounts: vec![
            (
                "acc",
                vec![state("2024-01-01", &[("KO", dec!(100))], dec!(0))],
            ),
            ("usd", vec![state("2024-01-01", &[], dec!(500))]),
        ],
        held: vec![("KO", dec!(100), Some(dec!(1000)), None)],
        ..Default::default()
    }
    .report();

    assert_eq!(holding(&report, "KO").yield_on_value, Some(dec!(0.05)));
    let april = month(&report, "2027-04");
    assert_eq!(april.items[0].account_id, "usd");
}

#[test]
fn a_holding_of_less_than_a_year_is_in_neither_the_estimate_nor_the_yield() {
    let report = Setup {
        payments: vec![
            dividend("2026-04-10", "KO", dec!(10)),
            dividend("2026-04-10", "NEW", dec!(500)),
        ],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("KO", dec!(100))], dec!(0)),
                state(
                    "2026-03-01",
                    &[("KO", dec!(100)), ("NEW", dec!(10))],
                    dec!(0),
                ),
            ],
        )],
        held: vec![
            ("KO", dec!(100), Some(dec!(1000)), None),
            ("NEW", dec!(10), Some(dec!(9000)), None),
        ],
        ..Default::default()
    }
    .report();

    assert_eq!(report.received, dec!(510));
    assert_eq!(report.next_year, Some(dec!(10)));
    assert_eq!(report.yield_on_value, Some(dec!(0.01)));
    assert_eq!(report.short_history_count, 1);
    let new = holding(&report, "NEW");
    assert!(new.is_short_history);
    assert_eq!((new.next_year, new.yield_on_value), (None, None));
}

#[test]
fn a_sold_holding_keeps_its_income_and_expects_no_more() {
    let report = Setup {
        payments: vec![dividend("2026-02-10", "OLD", dec!(10))],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("OLD", dec!(100))], dec!(0)),
                state("2026-03-01", &[], dec!(0)),
            ],
        )],
        ..Default::default()
    }
    .report();

    assert_eq!(report.next_year, None);
    assert_eq!(report.short_history_count, 0);
    assert_eq!(holding(&report, "OLD").received, dec!(10));
    assert_eq!(holding(&report, "OLD").share, Some(dec!(1)));
}

#[test]
fn an_investment_that_pays_nothing_lowers_the_yield() {
    let report = Setup {
        payments: vec![dividend("2026-04-10", "KO", dec!(30))],
        accounts: vec![(
            "acc",
            vec![
                state("2024-01-01", &[("KO", dec!(100))], dec!(0)),
                // Even one bought lately.
                state(
                    "2026-05-01",
                    &[("KO", dec!(100)), ("BRK", dec!(1))],
                    dec!(0),
                ),
            ],
        )],
        held: vec![
            ("KO", dec!(100), Some(dec!(1000)), Some(dec!(500))),
            // Its cost is unknown: only the yield on cost leaves it out.
            ("BRK", dec!(1), Some(dec!(2000)), None),
        ],
        ..Default::default()
    }
    .report();

    assert_eq!(report.yield_on_value, Some(dec!(0.01)));
    assert_eq!(report.yield_on_cost, Some(dec!(0.06)));
}

#[test]
fn cash_interest_follows_the_balance() {
    let expected = |then: Decimal, now: Decimal| {
        let report = Setup {
            payments: vec![cash_interest("2026-02-10", dec!(20))],
            accounts: vec![(
                "acc",
                vec![
                    state("2024-01-01", &[], then),
                    state("2026-03-01", &[], now),
                ],
            )],
            ..Default::default()
        }
        .report();
        // Interest on cash has no part in the yield of investments.
        assert_eq!(report.yield_on_value, None);
        report.next_year
    };

    assert_eq!(expected(dec!(10000), dec!(10000)), Some(dec!(20)));
    assert_eq!(expected(dec!(10000), dec!(2500)), Some(dec!(5)));
    assert_eq!(expected(dec!(10000), dec!(25000)), Some(dec!(50)));
    // No bank pays 200%: the deposits were not recorded.
    assert_eq!(expected(dec!(10), dec!(9000)), Some(dec!(20)));
    assert_eq!(expected(dec!(10000), dec!(0)), None);
}

#[test]
fn the_first_interest_was_not_earned_on_the_cash_of_the_months_before() {
    let expected = |dates: &[&str]| {
        Setup {
            payments: dates
                .iter()
                .map(|date| cash_interest(date, dec!(4)))
                .collect(),
            accounts: vec![(
                "acc",
                vec![
                    state("2024-01-01", &[], dec!(5)),
                    state("2025-12-31", &[], dec!(1000)),
                ],
            )],
            ..Default::default()
        }
        .report()
        .next_year
    };
    assert_eq!(expected(&["2026-01-31"]), Some(dec!(4)));
    assert_eq!(
        expected(&["2026-01-31", "2026-02-28", "2026-03-31"]),
        Some(dec!(12))
    );
}

#[test]
fn cash_interest_is_compared_with_the_cash_it_was_earned_on() {
    let expected = |payments: Vec<Payment>| {
        Setup {
            payments,
            accounts: vec![(
                "acc",
                vec![
                    state("2025-06-20", &[], dec!(1000)),
                    // Half of the 20 days between the two payments.
                    state("2026-02-10", &[], dec!(3000)),
                    // Only passing through.
                    state("2026-02-20", &[], dec!(90000)),
                    state("2026-02-21", &[], dec!(4000)),
                ],
            )],
            ..Default::default()
        }
        .report()
        .next_year
    };
    let january = || cash_interest("2026-01-31", dec!(5));
    // On 1000 until then.
    assert_eq!(expected(vec![january()]), Some(dec!(20)));
    // Then on 2000 on average.
    let february = cash_interest("2026-02-20", dec!(10));
    assert_eq!(expected(vec![january(), february]), Some(dec!(40)));

    // The rate is the one in the account's currency, not in the base one.
    let in_yen = Payment {
        amount: Some(dec!(500)),
        amount_today: Some(dec!(500)),
        ..january()
    };
    assert_eq!(expected(vec![in_yen]), Some(dec!(2000)));
}

#[test]
fn other_income_is_received_but_not_expected_again() {
    let bonus = Payment {
        income_type: "OTHER_INCOME".to_string(),
        ..cash_interest("2026-02-10", dec!(200))
    };
    let report = Setup {
        payments: vec![bonus],
        accounts: vec![("acc", vec![state("2024-01-01", &[], dec!(1000))])],
        ..Default::default()
    }
    .report();

    assert_eq!(report.other_income, dec!(200));
    assert_eq!(report.received, dec!(200));
    assert_eq!(report.next_year, None);
}

#[test]
fn income_without_an_exchange_rate_is_named_and_left_out_of_the_yield() {
    let unconverted = Payment {
        currency: "XYZ".to_string(),
        amount: None,
        amount_today: None,
        ..dividend("2026-04-10", "KO", dec!(0))
    };
    let report = Setup {
        payments: vec![unconverted, dividend("2026-04-10", "PEP", dec!(10))],
        accounts: vec![(
            "acc",
            vec![state(
                "2024-01-01",
                &[("KO", dec!(100)), ("PEP", dec!(100))],
                dec!(0),
            )],
        )],
        held: vec![
            ("KO", dec!(100), Some(dec!(9000)), None),
            ("PEP", dec!(100), Some(dec!(1000)), None),
        ],
        ..Default::default()
    }
    .report();

    assert_eq!(report.received, dec!(10));
    assert_eq!(report.yield_on_value, Some(dec!(0.01)));
    assert!(report.unconverted_currencies.contains("XYZ"));
}

#[test]
fn the_current_month_holds_what_came_in_and_what_is_still_expected() {
    let report = Setup {
        payments: vec![
            dividend("2025-06-25", "KO", dec!(8)),
            dividend("2026-06-10", "PEP", dec!(5)),
        ],
        accounts: vec![(
            "acc",
            vec![state(
                "2024-01-01",
                &[("KO", dec!(100)), ("PEP", dec!(100))],
                dec!(0),
            )],
        )],
        held: vec![
            ("KO", dec!(100), None, None),
            ("PEP", dec!(100), None, None),
        ],
        ..Default::default()
    }
    .report();

    let june = month(&report, "2026-06");
    assert_eq!((june.received, june.estimated), (dec!(5), dec!(8)));
    // The whole month a year earlier, though the period's total compares
    // the same dates only.
    assert_eq!(june.previous, dec!(8));
    assert_eq!(report.previous, Some(dec!(0)));
    assert_eq!(report.growth, None);
}

/// Per share, in the base currency.
fn per_share(
    ex_date: &str,
    payment_date: Option<&str>,
    amount: Option<Decimal>,
) -> DividendPerShare {
    DividendPerShare {
        ex_date: day(ex_date),
        payment_date: payment_date.map(day),
        amount,
        is_in_base: true,
    }
}

/// `KO`, of which account `acc` has held 10 since `since`, with `dividends`.
fn holding_ko(
    since: &str,
    payments: Vec<Payment>,
    dividends: Vec<DividendPerShare>,
) -> IncomeReport {
    Setup {
        payments,
        accounts: vec![("acc", vec![state(since, &[("KO", dec!(10))], dec!(0))])],
        held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
        dividends: vec![("KO", dividends)],
        ..Default::default()
    }
    .report()
}

/// Date, amount, whether it is an estimate and whether it is announced.
fn upcoming(report: &IncomeReport) -> Vec<(String, Decimal, bool, bool)> {
    report
        .upcoming
        .iter()
        .map(|payment| {
            (
                payment.date.to_string(),
                payment.amount,
                payment.is_estimate,
                payment.ex_date.is_some(),
            )
        })
        .collect()
}

fn row(
    date: &str,
    amount: Decimal,
    is_estimate: bool,
    is_announced: bool,
) -> (String, Decimal, bool, bool) {
    (date.to_string(), amount, is_estimate, is_announced)
}

/// The four quarterly dividends before 2026-06-15, and the one a year before.
fn quarterly() -> Vec<DividendPerShare> {
    vec![
        per_share("2025-06-02", None, Some(dec!(1))),
        per_share("2025-09-01", None, Some(dec!(1))),
        per_share("2025-12-01", None, Some(dec!(1))),
        per_share("2026-03-02", None, Some(dec!(1.1))),
        per_share("2026-06-01", None, Some(dec!(1.1))),
    ]
}

#[test]
fn an_investment_bought_lately_is_estimated_from_its_dividends_per_share() {
    let report = holding_ko("2026-06-10", Vec::new(), quarterly());
    // Three weeks after the ex-dates, as no payment says otherwise. The one of
    // June 1 is not paid yet, but was bought too late for it.
    assert_eq!(
        upcoming(&report),
        vec![
            row("2026-09-22", dec!(10), true, false),
            row("2026-12-22", dec!(10), true, false),
            row("2027-03-23", dec!(11), true, false),
        ]
    );
    let ko = holding(&report, "KO");
    assert_eq!(ko.next_year, Some(dec!(31)));
    // The yield is of a whole year, whenever it was bought.
    assert_eq!(ko.yield_on_value, Some(dec!(0.042)));
    assert!(!ko.is_short_history);
    assert_eq!(report.yield_on_value, Some(dec!(0.042)));
    assert_eq!(month(&report, "2026-09").items[0].account_id, "acc");

    // Nothing is due within 12 months, but it does pay.
    let yearly = vec![
        per_share("2025-06-03", None, Some(dec!(4))),
        per_share("2026-06-01", None, Some(dec!(4.2))),
    ];
    let report = holding_ko("2026-06-10", Vec::new(), yearly);
    assert!(report.upcoming.is_empty());
    assert_eq!(report.yield_on_value, Some(dec!(0.042)));
}

#[test]
fn units_sold_since_the_ex_date_are_paid_but_not_in_the_yield() {
    let report = Setup {
        accounts: vec![(
            "acc",
            vec![
                state("2025-01-02", &[("KO", dec!(100))], dec!(0)),
                state("2026-06-10", &[("KO", dec!(10))], dec!(0)),
            ],
        )],
        held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
        dividends: vec![("KO", quarterly())],
        ..Default::default()
    }
    .report();
    assert_eq!(
        upcoming(&report)[0],
        row("2026-06-22", dec!(110), true, false)
    );
    assert_eq!(report.next_year, Some(dec!(141)));
    assert_eq!(holding(&report, "KO").yield_on_value, Some(dec!(0.042)));
    assert_eq!(report.yield_on_value, Some(dec!(0.042)));
}

#[test]
fn a_payment_on_its_way_to_an_account_known_only_by_its_holdings_is_expected() {
    let mut first = state("2026-06-15", &[("KO", dec!(10))], dec!(0));
    first.source = SnapshotSource::BrokerImported;
    let setup = |payments, dividends| Setup {
        payments,
        accounts: vec![("acc", vec![first.clone()])],
        held: vec![("KO", dec!(10), Some(dec!(1000)), None)],
        dividends,
        ..Default::default()
    };
    let report = setup(Vec::new(), vec![("KO", quarterly())]).report();
    assert_eq!(
        upcoming(&report)[0],
        row("2026-06-22", dec!(11), true, false)
    );
    assert_eq!(report.next_year, Some(dec!(42)));

    // It tells nothing of what was held a year ago.
    let report = setup(vec![dividend("2026-06-15", "KO", dec!(11))], Vec::new()).report();
    assert!(holding(&report, "KO").is_short_history);
}

#[test]
fn an_announced_dividend_takes_the_place_of_its_estimate() {
    let mut dividends = quarterly();
    // Past its ex-date, with its amount and its payment date.
    dividends[4].payment_date = Some(day("2026-06-25"));
    // Announced two weeks later than a year ago, without its amount.
    dividends.push(per_share("2026-09-15", Some("2026-10-02"), None));
    let recorded = vec![dividend("2026-03-20", "KO", dec!(11))];
    let report = holding_ko("2025-01-02", recorded, dividends);
    assert_eq!(
        upcoming(&report),
        vec![
            row("2026-06-25", dec!(11), false, true),
            row("2026-10-02", dec!(10), true, true),
            // 18 days after the ex-date, the usual lead here.
            row("2026-12-19", dec!(10), true, false),
            row("2027-03-20", dec!(11), true, false),
        ]
    );
    assert_eq!(report.next_year, Some(dec!(42)));
    assert_eq!(month(&report, "2026-10").estimated, dec!(10));
}

#[test]
fn a_dividend_that_came_early_this_year_is_not_expected_again() {
    let mut dividends = quarterly();
    // Last year's was on July 1; this year's on June 1.
    dividends[0].ex_date = day("2025-07-01");
    let recorded = vec![dividend("2026-06-12", "KO", dec!(11))];
    let report = holding_ko("2025-01-02", recorded, dividends);
    let days: Vec<String> = report
        .upcoming
        .iter()
        .map(|payment| payment.date.to_string())
        .collect();
    assert_eq!(
        days,
        ["2026-09-12", "2026-12-12", "2027-03-13", "2027-06-12"]
    );
}

#[test]
fn monthly_dividends_stay_twelve_a_year() {
    let dividends = (0..16)
        .map(|index| {
            let date = day("2025-03-10") + chrono::Months::new(index);
            // Not on the same day every month.
            let date = date + chrono::Days::new(u64::from(index % 4) * 3);
            per_share(&date.to_string(), None, Some(dec!(0.1)))
        })
        .filter(|dividend| dividend.ex_date <= day("2026-06-15"))
        .collect();
    let report = holding_ko("2025-01-02", Vec::new(), dividends);
    assert_eq!(report.next_year, Some(dec!(12)));
}

#[test]
fn recorded_payments_are_repeated_when_the_provider_knows_no_dividend() {
    let recorded = || vec![dividend("2025-08-20", "KO", dec!(30))];
    // Too long before the payment to be its dividend.
    let old = vec![per_share("2025-05-10", None, Some(dec!(9)))];
    for dividends in [Vec::new(), old] {
        let report = holding_ko("2025-01-02", recorded(), dividends);
        assert_eq!(
            upcoming(&report),
            vec![row("2026-08-20", dec!(30), true, false)]
        );
    }
}

#[test]
fn a_dividend_past_its_ex_date_is_expected_before_its_amount_is_known() {
    let mut dividends = quarterly();
    // This year's of June 1 is announced, without its amount.
    dividends[4] = per_share("2026-06-01", Some("2026-06-25"), None);
    let report = holding_ko("2025-01-02", Vec::new(), dividends);
    assert_eq!(
        upcoming(&report)[0],
        row("2026-06-25", dec!(10), true, true)
    );
    assert_eq!(report.upcoming.len(), 4);
}

#[test]
fn a_dividend_later_than_last_year_is_expected_until_its_payment_is_due() {
    let mut dividends = quarterly();
    // Last year's was on June 2; this year's is not known yet.
    dividends.pop();
    let days: Vec<String> = holding_ko("2025-01-02", Vec::new(), dividends)
        .upcoming
        .iter()
        .map(|payment| payment.date.to_string())
        .collect();
    assert_eq!(
        days,
        ["2026-06-23", "2026-09-22", "2026-12-22", "2027-03-23"]
    );
}

#[test]
fn dividends_recorded_on_their_ex_dates_are_expected_on_them() {
    let recorded = ["2025-09-01", "2025-12-01", "2026-03-02", "2026-06-01"]
        .map(|date| dividend(date, "KO", dec!(10)))
        .to_vec();
    let report = holding_ko("2025-01-02", recorded, quarterly());
    let days: Vec<String> = report
        .upcoming
        .iter()
        .map(|payment| payment.date.to_string())
        .collect();
    assert_eq!(
        days,
        ["2026-09-01", "2026-12-01", "2027-03-02", "2027-06-01"]
    );
}

#[test]
fn a_dividend_without_a_payment_date_is_no_announcement() {
    let report = holding_ko("2025-01-02", Vec::new(), quarterly());
    // Past its ex-date of June 1, and due in the usual three weeks.
    assert_eq!(
        upcoming(&report)[0],
        row("2026-06-22", dec!(11), true, false)
    );
}

#[test]
fn a_dividend_not_reported_yet_is_expected_the_year_after() {
    let report = |last_year: &str| {
        let mut dividends = quarterly();
        dividends.pop();
        dividends[0].ex_date = day(last_year);
        holding_ko("2025-01-02", Vec::new(), dividends)
    };
    // Its payment was due on June 10, three weeks after May 20.
    assert_eq!(
        upcoming(&report("2025-05-20")).last(),
        Some(&row("2027-06-10", dec!(10), true, false))
    );
    // Too long ago to be only late.
    assert_eq!(report("2025-04-20").upcoming.len(), 3);
}

#[test]
fn a_weekly_payment_does_not_hide_the_next_one() {
    // Every Monday, recorded that Thursday, through this one: June 15.
    let mondays: Vec<NaiveDate> = (0..70)
        .map(|weeks| day("2026-06-15") - chrono::Days::new(7 * weeks))
        .rev()
        .collect();
    let recorded = mondays
        .iter()
        .map(|monday| *monday + chrono::Days::new(3))
        .filter(|date| *date <= day("2026-06-15"))
        .map(|date| dividend(&date.to_string(), "KO", dec!(1)))
        .collect();
    let dividends = mondays
        .iter()
        .map(|monday| per_share(&monday.to_string(), None, Some(dec!(0.1))))
        .collect();
    let report = holding_ko("2025-01-02", recorded, dividends);
    let days: Vec<NaiveDate> = report.upcoming.iter().map(|payment| payment.date).collect();
    assert_eq!(days[0], day("2026-06-18"));
    assert!(days[1] <= day("2026-06-26"), "{:?}", &days[..3]);
    assert_eq!(days.len(), 52);
}

#[test]
fn a_weekly_payment_two_brokers_post_on_different_days_hides_none() {
    let mondays: Vec<NaiveDate> = (0..70)
        .map(|weeks| day("2026-06-15") - chrono::Days::new(7 * weeks))
        .rev()
        .collect();
    let recorded = [("acc", 1), ("other", 4)]
        .into_iter()
        .flat_map(|(account, later)| {
            mondays
                .iter()
                .map(move |monday| (account, *monday + chrono::Days::new(later)))
        })
        .filter(|(_, date)| *date <= day("2026-06-15"))
        .map(|(account, date)| Payment {
            account_id: account.to_string(),
            ..dividend(&date.to_string(), "KO", dec!(1))
        })
        .collect();
    let held = || vec![state("2025-01-02", &[("KO", dec!(10))], dec!(0))];
    let report = Setup {
        payments: recorded,
        accounts: vec![("acc", held()), ("other", held())],
        held: vec![("KO", dec!(20), Some(dec!(2000)), None)],
        dividends: vec![(
            "KO",
            mondays
                .iter()
                .map(|monday| per_share(&monday.to_string(), None, Some(dec!(0.1))))
                .collect(),
        )],
        ..Default::default()
    }
    .report();
    let days: Vec<NaiveDate> = report.upcoming.iter().map(|payment| payment.date).collect();
    assert_eq!(days.len(), 52);
    assert!(
        days.windows(2)
            .all(|pair| (pair[1] - pair[0]).num_days() <= 9),
        "{days:?}"
    );
}

#[test]
fn a_yearly_dividend_later_than_last_year_stays_expected() {
    // Last year's was on 2 June, and this year's on the 20th.
    let last_year = || per_share("2025-06-02", None, Some(dec!(3)));
    let bought_lately = |dividends| holding_ko("2026-01-02", vec![], dividends);
    let late = bought_lately(vec![last_year()]);
    assert_eq!(late.next_year, Some(dec!(30)));
    assert_eq!(
        upcoming(&bought_lately(vec![
            last_year(),
            per_share("2026-06-20", Some("2026-06-25"), None),
        ])),
        vec![row("2026-06-25", dec!(30), true, true)]
    );
    // Nor does it go for a day, a year after its recorded payment.
    let recorded = vec![dividend("2025-06-15", "KO", dec!(30))];
    assert_eq!(
        holding_ko("2025-01-02", recorded, vec![last_year()]).next_year,
        Some(dec!(30))
    );
    // One long past was the last.
    let stopped = per_share("2025-04-01", None, Some(dec!(3)));
    assert_eq!(bought_lately(vec![stopped]).next_year, None);
}

#[test]
fn an_announced_yearly_dividend_comes_before_last_years_payment() {
    // Last year's ex-date is over a year ago, its payment is not.
    let report = holding_ko(
        "2025-01-02",
        vec![dividend("2025-06-24", "KO", dec!(10))],
        vec![
            per_share("2025-06-02", None, Some(dec!(1))),
            per_share("2026-06-20", Some("2026-07-05"), Some(dec!(2))),
        ],
    );
    assert_eq!(
        upcoming(&report),
        vec![row("2026-07-05", dec!(20), false, true)]
    );
}

#[test]
fn a_dividend_paid_before_its_amount_is_known_repeats_a_year_later() {
    let mut dividends = quarterly();
    dividends[4] = per_share("2026-06-01", Some("2026-06-14"), None);
    let report = holding_ko("2025-01-02", vec![], dividends);
    assert_eq!(report.upcoming.len(), 4);
    assert_eq!(
        upcoming(&report).last(),
        Some(&row("2027-06-14", dec!(10), true, false))
    );
}

#[test]
fn dividends_without_an_exchange_rate_are_named_and_left_out_of_the_yield() {
    let report = |payments| {
        Setup {
            payments,
            accounts: vec![(
                "acc",
                vec![state("2025-01-02", &[("SAN", dec!(10))], dec!(0))],
            )],
            held: vec![("SAN", dec!(10), Some(dec!(100)), None)],
            unconverted_dividends: vec![("SAN".to_string(), "EUR".to_string())],
            ..Default::default()
        }
        .report()
    };
    let unknown = report(vec![]);
    assert!(unknown.unconverted_currencies.contains("EUR"));
    assert_eq!(unknown.yield_on_value, None);
    // What was recorded is known in the base currency.
    let recorded = report(vec![dividend("2026-03-10", "SAN", dec!(5))]);
    assert!(recorded.unconverted_currencies.is_empty());
    assert_eq!(recorded.yield_on_value, Some(dec!(0.05)));
}
