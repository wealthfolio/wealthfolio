use super::mixed::*;
use super::money_weighted::*;
use super::replay::*;
use super::twr::*;
use super::*;
use rust_decimal::prelude::FromPrimitive;

fn samples(periods: &[i64]) -> Vec<RiskSample> {
    let start = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    periods
        .iter()
        .enumerate()
        .map(|(index, days)| RiskSample {
            date: start + chrono::Days::new(index as u64),
            simple_return: if index % 2 == 0 {
                dec!(0.01)
            } else {
                dec!(-0.01)
            },
            period_days: *days,
        })
        .collect()
}

#[test]
fn frequency_follows_the_periods_the_samples_cover() {
    // Calendar-daily rows: 365.25 a year.
    assert_eq!(periods_per_year(&samples(&[1; 10])), Some(DAYS_PER_YEAR));
    // Trading days (a weekend every five returns): about 261 a year.
    let trading: Vec<i64> = (0..20).map(|i| if i % 5 == 4 { 3 } else { 1 }).collect();
    let per_year = periods_per_year(&samples(&trading)).unwrap();
    assert!(per_year > dec!(260) && per_year < dec!(262), "{per_year}");
    // The same returns annualise less on a trading-day series than on a
    // calendar-daily one.
    let calendar = volatility(&samples(&[1; 20])).unwrap();
    let weekdays = volatility(&samples(&trading)).unwrap();
    assert!(weekdays < calendar, "{weekdays} vs {calendar}");
}

#[test]
fn frequency_ignores_gaps_left_by_excluded_days() {
    // Every third day excluded; each surviving return still covers one day.
    let start = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    let gapped: Vec<RiskSample> = (0..90u64)
        .filter(|offset| offset % 3 != 0)
        .map(|offset| RiskSample {
            date: start + chrono::Days::new(offset),
            simple_return: Decimal::ZERO,
            period_days: 1,
        })
        .collect();
    assert_eq!(periods_per_year(&gapped), Some(DAYS_PER_YEAR));
}

#[test]
fn frequency_counts_the_first_returns_own_period() {
    // Two returns covering eight days: 2 * 365.25 / 8. Reading the one-day
    // gap between the two sample dates would claim 365.25.
    let per_year = periods_per_year(&samples(&[7, 1])).unwrap();
    assert_eq!(per_year.round_dp(2), dec!(91.31));
}

#[test]
fn volatility_declines_when_the_returns_cover_no_period() {
    assert_eq!(volatility(&samples(&[0, 0])), None);
}

#[test]
fn volatility_scales_with_the_sampling_rate() {
    let returns = [dec!(0), dec!(0.01), dec!(-0.01), dec!(0.02), dec!(-0.02)];
    let at = |step: i64| {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let series: Vec<RiskSample> = returns
            .iter()
            .enumerate()
            .map(|(index, simple_return)| RiskSample {
                date: start + chrono::Days::new(index as u64 * step as u64),
                simple_return: *simple_return,
                period_days: step,
            })
            .collect();
        volatility(&series).unwrap()
    };
    // Same returns at one seventh the rate: sqrt(1/7) of the figure.
    let ratio = at(7) / at(1);
    assert!((ratio - dec!(0.3779)).abs() < dec!(0.001), "{ratio}");
}

fn row(date: &str, total: Decimal) -> DailyValuation {
    DailyValuation {
        date: date.parse().unwrap(),
        fx_rate_to_base: Decimal::ONE,
        cash_balance: Decimal::ZERO,
        investment_market_value: total,
        total_value: total,
        cost_basis: dec!(100),
        book_basis: dec!(100),
        net_contribution: dec!(100),
        cash_balance_base: Decimal::ZERO,
        investment_market_value_base: total,
        total_value_base: total,
        cost_basis_base: dec!(100),
        book_basis_base: dec!(100),
        net_contribution_base: dec!(100),
        performance_eligible_value_base: total,
        value_status: ValueStatus::Complete,
        basis_status: BasisStatus::default(),
        flow: DailyFlow::default(),
    }
}

#[test]
fn an_excluded_day_does_not_change_the_annualisation_around_it() {
    let volatility_of = |history: &[DailyValuation]| {
        let currency = Currency::parse("CAD").unwrap();
        performance_core(
            history,
            &period_flows(history),
            PerformanceOptions {
                holdings: false,
                window_start: None,
                baseline: Baseline::Inception,
                opening: Opening::Contribution,
                include_series: false,
                profile: MeasureProfile::Full,
                account_is_base: true,
                currency: &currency,
                risk_free: RiskFreeRate::Zero,
            },
        )
        .risk
        .volatility
        .expect("three returns are enough for a volatility")
    };
    // 05-04 is unavailable, so the returns into and out of it are
    // dropped; +10%, -10%, -10% survive.
    let mut gapped = vec![
        row("2026-05-01", dec!(100)),
        row("2026-05-02", dec!(110)),
        row("2026-05-03", dec!(99)),
        row("2026-05-04", dec!(108.9)),
        row("2026-05-05", dec!(108.9)),
        row("2026-05-06", dec!(98.01)),
    ];
    gapped[3].value_status = ValueStatus::Unavailable;
    let contiguous = vec![
        row("2026-05-01", dec!(100)),
        row("2026-05-02", dec!(110)),
        row("2026-05-03", dec!(99)),
        row("2026-05-04", dec!(89.1)),
    ];
    let gapped_volatility = volatility_of(&gapped);
    assert!(gapped_volatility > Decimal::ZERO);
    // Annualising by the span between the first and last surviving dates
    // would scale the gapped series by sqrt(1/2) of this.
    assert_eq!(gapped_volatility, volatility_of(&contiguous));
}

#[test]
fn annualisation_overflow_is_not_applicable_instead_of_a_panic() {
    let start = NaiveDate::from_ymd_opt(2025, 1, 2).unwrap();
    let end = NaiveDate::from_ymd_opt(2025, 2, 2).unwrap();
    // 2,499x in 31 days: (2500)^(365.25/31) exceeds Decimal's range.
    assert_eq!(annualized_return(start, end, dec!(2499)), None);
    assert_eq!(annualize(start, end, Some(dec!(2499))), None);
    // Ordinary returns are unaffected.
    let ordinary = annualized_return(start, end, dec!(0.05)).unwrap();
    assert!(ordinary > dec!(0.7) && ordinary < dec!(0.8), "{ordinary}");
}

fn dated(date: &str, total: Decimal, inflow: Decimal, outflow: Decimal) -> DailyValuation {
    let mut day = row(date, total);
    if !inflow.is_zero() || !outflow.is_zero() {
        day.flow = DailyFlow {
            inflow_base: inflow,
            outflow_base: outflow,
            source: FlowSource::CashAmount,
        };
    }
    day
}

/// A dated window: each period opens on its first close.
fn measured(history: &[DailyValuation], profile: MeasureProfile) -> PerformanceResult {
    measured_from(history, profile, Baseline::PeriodStart)
}

fn measured_from(
    history: &[DailyValuation],
    profile: MeasureProfile,
    baseline: Baseline,
) -> PerformanceResult {
    let currency = Currency::parse("USD").unwrap();
    let opening = match baseline {
        Baseline::Inception => Opening::Contribution,
        Baseline::PeriodStart => Opening::Close,
    };
    performance_core(
        history,
        &period_flows(history),
        PerformanceOptions {
            holdings: false,
            window_start: None,
            baseline,
            opening,
            include_series: true,
            profile,
            account_is_base: true,
            currency: &currency,
            risk_free: RiskFreeRate::Zero,
        },
    )
}

/// Money-weighted returns worked by hand: the period return R at which
/// the opening capital and each flow grow to the closing value, each for
/// the share of the period it was invested (a deposit counts from the
/// previous close, a withdrawal until the close it leaves on).
#[test]
fn money_weighted_matches_hand_worked_cases() {
    let z = Decimal::ZERO;
    let cases: Vec<(&str, Vec<DailyValuation>, Decimal)> = vec![
        (
            // No flows: the simple return, equal to the TWR.
            "no flows",
            vec![
                dated("2026-01-01", dec!(100), z, z),
                dated("2026-01-02", dec!(110), z, z),
                dated("2026-01-03", dec!(121), z, z),
            ],
            dec!(0.21),
        ),
        (
            // 100 deposited after the Jan 2 close, 3 of 4 days invested:
            // 100 (1+R) + 100 (1+R)^(3/4) = 220.
            "deposit mid-period",
            vec![
                dated("2026-01-01", dec!(100), z, z),
                dated("2026-01-02", dec!(105), z, z),
                dated("2026-01-03", dec!(210), dec!(100), z),
                dated("2026-01-05", dec!(220), z, z),
            ],
            dec!(0.11496185),
        ),
        (
            // 600 withdrawn on Jan 3, a third of the period before the end:
            // 1000 (1+R) - 600 (1+R)^(1/3) = 530.
            "withdrawal larger than the gain",
            vec![
                dated("2026-01-01", dec!(1000), z, z),
                dated("2026-01-02", dec!(1100), z, z),
                dated("2026-01-03", dec!(520), z, dec!(600)),
                dated("2026-01-04", dec!(530), z, z),
            ],
            dec!(0.16052578),
        ),
        (
            // 99% lost, then refunded with 1000 that gains 10%: the TWR
            // stays near -100%; 1000 (1+R) + 1000 (1+R)^(2/3) = 1111.
            "wiped out and refunded",
            vec![
                dated("2026-01-01", dec!(1000), z, z),
                dated("2026-01-02", dec!(10), z, z),
                dated("2026-01-03", dec!(1010), dec!(1000), z),
                dated("2026-01-04", dec!(1111), z, z),
            ],
            dec!(-0.51028867),
        ),
        (
            // A pre-funding negative close is skipped: measured from 995.
            "pre-funding prefix",
            vec![
                dated("2026-01-01", dec!(-5), z, z),
                dated("2026-01-02", dec!(995), dec!(1000), z),
                dated("2026-01-03", dec!(1045), z, z),
            ],
            dec!(0.05025126),
        ),
    ];
    for (name, history, expected) in cases {
        for profile in [MeasureProfile::Full, MeasureProfile::Dashboard] {
            let result = measured(&history, profile);
            let view = &result.returns.money_weighted;
            assert_eq!(view.period, Some(expected), "{name} ({profile:?})");
            assert_eq!(view.unavailable_reason, None, "{name}");
        }
        let full = measured(&history, MeasureProfile::Full);
        let curve = &full.returns.money_weighted.series;
        assert_eq!(
            curve.iter().map(|p| p.date).collect::<Vec<_>>(),
            history.iter().map(|d| d.date).collect::<Vec<_>>(),
            "{name}: one point per close"
        );
        assert_eq!(
            curve.first().map(|p| p.value),
            Some(Decimal::ZERO),
            "{name}"
        );
        assert_eq!(curve.last().map(|p| p.value), Some(expected), "{name}");
    }
}

#[test]
fn money_weighted_from_inception_counts_the_first_day_gain() {
    // 1000 deposited and invested on day one, closing at 1095.45; the
    // account ends at 1107.97. The money earned 107.97 on 1000, while a
    // window opening on the first close sees only 12.52 on 1095.45.
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-30", dec!(1095.45), z, z),
        dated("2026-10-30", dec!(1107.97), z, z),
    ];
    for day in &mut history {
        day.net_contribution_base = dec!(1000);
    }
    let from_inception = measured_from(&history, MeasureProfile::Full, Baseline::Inception);
    assert_eq!(
        from_inception.returns.money_weighted.period,
        Some(dec!(0.10797))
    );
    let curve = &from_inception.returns.money_weighted.series;
    assert_eq!(curve.first().map(|p| p.value), Some(dec!(0.09545)));
    assert_eq!(curve.last().map(|p| p.value), Some(dec!(0.10797)));
    let from_close = measured(&history, MeasureProfile::Full);
    assert_eq!(
        from_close.returns.money_weighted.period,
        Some(dec!(0.01142909))
    );
    assert_eq!(
        from_close.returns.money_weighted.period,
        from_close.returns.twr.period
    );
}

/// A close `day` days after `base`, with that day's deposits and
/// withdrawals.
fn on_day(
    base: &str,
    day: i64,
    total: Decimal,
    inflow: Decimal,
    outflow: Decimal,
) -> DailyValuation {
    let base: NaiveDate = base.parse().unwrap();
    let date = base + chrono::Duration::days(day);
    dated(&date.to_string(), total, inflow, outflow)
}

/// Published worked examples. A deposit is the row after the close it
/// counts from; a withdrawal is the row it leaves on. Values between the
/// flows do not enter a money-weighted return.
#[test]
fn money_weighted_matches_published_examples() {
    let z = Decimal::ZERO;
    // TD Wealth, "Personal (Money-Weighted) Rate of Return" (2016),
    // calendar 2015.
    let td = "2014-12-31";
    // Portfolio Performance manual, money-weighted examples 4 and 6
    // (demo-portfolio-03): remaining days 730/514/255 and
    // 1095/878/514/179/61, yearly rates on a 365-day year.
    let pp4 = "2021-06-12";
    let pp6 = "2020-06-12";
    let cases: Vec<(&str, Vec<DailyValuation>, Decimal, Decimal)> = vec![
        (
            // 550,000, +30,000 on 1 Aug, 667,980: TD prints 15.7%.
            "TD, a deposit",
            vec![
                on_day(td, 0, dec!(550000), z, z),
                on_day(td, 212, dec!(600000), z, z),
                on_day(td, 213, dec!(630000), dec!(30000), z),
                on_day(td, 365, dec!(667980), z, z),
            ],
            dec!(0.157),
            dec!(0.001),
        ),
        (
            // 12,000, +5,000 on 1 Apr, 15,000: TD prints -12.7%.
            "TD, a deposit before a fall",
            vec![
                on_day(td, 0, dec!(12000), z, z),
                on_day(td, 90, dec!(11000), z, z),
                on_day(td, 91, dec!(16000), dec!(5000), z),
                on_day(td, 365, dec!(15000), z, z),
            ],
            dec!(-0.127),
            dec!(0.001),
        ),
        (
            // 1,500,000, -600,000 on 19 Feb, 1,050,000: TD prints 15.19%.
            "TD, a withdrawal",
            vec![
                on_day(td, 0, dec!(1500000), z, z),
                on_day(td, 50, dec!(950000), z, dec!(600000)),
                on_day(td, 365, dec!(1050000), z, z),
            ],
            dec!(0.1519),
            dec!(0.001),
        ),
        (
            // 177.94, +84, +67, 426.82 over 730 days: 17.63% a year, so
            // 1.1763^2 - 1 for the period.
            "Portfolio Performance, example 4",
            vec![
                on_day(pp4, 0, dec!(177.94), z, z),
                on_day(pp4, 216, dec!(160.26), z, z),
                on_day(pp4, 217, dec!(244.26), dec!(84), z),
                on_day(pp4, 475, dec!(264.57), z, z),
                on_day(pp4, 476, dec!(331.57), dec!(67), z),
                on_day(pp4, 730, dec!(426.82), z, z),
            ],
            dec!(0.38368),
            dec!(0.0002),
        ),
        (
            // From nothing: +153, +83, -30, -107, 190.06 over 1095 days:
            // 18.00% a year, so 1.18^3 - 1 for the period.
            "Portfolio Performance, example 6",
            vec![
                on_day(pp6, 0, z, z, z),
                on_day(pp6, 217, z, z, z),
                on_day(pp6, 218, dec!(153), dec!(153), z),
                on_day(pp6, 581, dec!(160), z, z),
                on_day(pp6, 582, dec!(243), dec!(83), z),
                on_day(pp6, 916, dec!(310), z, dec!(30)),
                on_day(pp6, 1034, dec!(232), z, dec!(107)),
                on_day(pp6, 1095, dec!(190.06), z, z),
            ],
            dec!(0.643032),
            dec!(0.0005),
        ),
    ];
    for (name, history, published, tolerance) in cases {
        let result = measured(&history, MeasureProfile::Full);
        let period = result
            .returns
            .money_weighted
            .period
            .unwrap_or_else(|| panic!("{name}: no money-weighted return"));
        assert!(
            (period - published).abs() <= tolerance,
            "{name}: {period} against the published {published}"
        );
    }
    // The same Portfolio Performance example prints a 25.58% cumulative
    // time-weighted return.
    let history = vec![
        on_day(pp4, 0, dec!(177.94), z, z),
        on_day(pp4, 216, dec!(160.26), z, z),
        on_day(pp4, 217, dec!(244.26), dec!(84), z),
        on_day(pp4, 475, dec!(264.57), z, z),
        on_day(pp4, 476, dec!(331.57), dec!(67), z),
        on_day(pp4, 730, dec!(426.82), z, z),
    ];
    let twr = measured(&history, MeasureProfile::Full)
        .returns
        .twr
        .period
        .unwrap();
    assert!((twr - dec!(0.2558)).abs() <= dec!(0.0001), "{twr}");
}

#[test]
fn the_two_methods_can_disagree_on_the_sign() {
    // Wealthsimple's help-centre example: 100 falls to 50, another 100
    // goes in, and it ends at 250. The investment lost a sixth; the money
    // gained, because most of it arrived after the fall:
    // 100 (1+R) + 100 (1+R)^(2/3) = 250.
    let z = Decimal::ZERO;
    let history = vec![
        dated("2026-01-01", dec!(100), z, z),
        dated("2026-01-02", dec!(50), z, z),
        dated("2026-01-03", dec!(150), dec!(100), z),
        dated("2026-01-04", dec!(250), z, z),
    ];
    let result = measured(&history, MeasureProfile::Full);
    assert_eq!(result.returns.twr.period, Some(dec!(-0.16666667)));
    assert_eq!(result.returns.money_weighted.period, Some(dec!(0.30550268)));
}

#[test]
fn a_long_history_of_deposits_returns_the_rate_it_grew_at() {
    // 10,000 a year for twenty years into something that grows 8% a
    // year: the yearly money-weighted rate is 8%, however many deposits.
    let base = "2006-01-01";
    let daily = 1.08_f64.powf(1.0 / 365.25);
    let cents = |value: f64| Decimal::from_f64(value).unwrap().round_dp(2);
    let mut value = 10_000.0_f64;
    let mut day = 0_i64;
    let mut history = vec![on_day(
        base,
        day,
        cents(value),
        Decimal::ZERO,
        Decimal::ZERO,
    )];
    for year in 1..20 {
        // Grow to the close the deposit counts from, then a day with it.
        value *= daily.powi((365 * year - day) as i32);
        day = 365 * year;
        history.push(on_day(
            base,
            day,
            cents(value),
            Decimal::ZERO,
            Decimal::ZERO,
        ));
        value = (value + 10_000.0) * daily;
        day += 1;
        history.push(on_day(base, day, cents(value), dec!(10000), Decimal::ZERO));
    }
    value *= daily.powi((7300 - day) as i32);
    history.push(on_day(
        base,
        7300,
        cents(value),
        Decimal::ZERO,
        Decimal::ZERO,
    ));
    let view = measured(&history, MeasureProfile::Full)
        .returns
        .money_weighted;
    let yearly = view.annualized.expect("twenty years have a yearly rate");
    assert!((yearly - dec!(0.08)).abs() < dec!(0.000001), "{yearly}");
    // 1.08^(7300/365.25) - 1.
    let period = view.period.unwrap();
    assert!((period - dec!(3.65604923)).abs() < dec!(0.0001), "{period}");
}

/// Histories the solve must answer the same way every time, or decline.
#[test]
fn money_weighted_answers_awkward_histories() {
    let z = Decimal::ZERO;
    let base = "2026-01-01";
    let measure =
        |history: &[DailyValuation], profile| measured(history, profile).returns.money_weighted;

    // Everything lost, nothing taken out.
    let lost = vec![
        on_day(base, 0, dec!(1000), z, z),
        on_day(base, 1, dec!(500), z, z),
        on_day(base, 2, z, z, z),
    ];
    assert_eq!(measure(&lost, MeasureProfile::Full).period, Some(dec!(-1)));

    // Nearly everything lost after a second deposit halfway:
    // 100 (1+R) + 100 (1+R)^(1/2) = 1.
    let nearly = vec![
        on_day(base, 0, dec!(100), z, z),
        on_day(base, 5, dec!(50), z, z),
        on_day(base, 6, dec!(150), dec!(100), z),
        on_day(base, 10, dec!(1), z, z),
    ];
    assert_eq!(
        measure(&nearly, MeasureProfile::Full).period,
        Some(dec!(-0.99990195))
    );

    // Sold out at a gain, empty for a while, bought back and nearly
    // lost: 100 (1+R) - 150 (1+R)^(2/3) + 66 (1+R)^(1/3) = 8 holds at
    // -99.2%, -87.5% and -48.8%. The solve gives one of them, the same
    // one for the headline alone and as the end of the curve.
    let back = |end: Decimal| {
        vec![
            on_day(base, 0, dec!(100), z, z),
            on_day(base, 3, z, z, dec!(150)),
            on_day(base, 6, z, z, z),
            on_day(base, 7, dec!(66), dec!(66), z),
            on_day(base, 9, end, z, z),
        ]
    };
    let history = back(dec!(8));
    let full = measure(&history, MeasureProfile::Full);
    let period = full.period.expect("one of the three rates");
    assert!(
        [dec!(-0.992), dec!(-0.875), dec!(-0.488)]
            .iter()
            .any(|rate| (period - rate).abs() < dec!(0.000001)),
        "{period}"
    );
    assert_eq!(
        measure(&history, MeasureProfile::Dashboard).period,
        full.period
    );
    assert_eq!(measure(&history, MeasureProfile::Full).period, full.period);
    assert_eq!(full.series.last().map(|p| p.value), full.period);
    assert_eq!(
        full.series.iter().map(|p| p.date).collect::<Vec<_>>(),
        history.iter().map(|d| d.date).collect::<Vec<_>>(),
        "a point for every close, the empty ones included"
    );
    // The time-weighted return carries on across the empty stretch:
    // +50%, then 66 down to 8.
    assert_eq!(
        measured(&history, MeasureProfile::Full).returns.twr.period,
        Some(dec!(-0.81818182))
    );

    // The same history ending at nothing: no rate fits it.
    let none = measure(&back(z), MeasureProfile::Full);
    assert_eq!(none.period, None);
    assert_eq!(
        none.unavailable_reason,
        Some(QualityNote::MoneyWeightedNoSolution)
    );
    assert!(none.series.is_empty());
}

fn quotes(points: &[(&str, Decimal)]) -> Vec<(NaiveDate, Decimal)> {
    points
        .iter()
        .map(|(date, price)| (date.parse().unwrap(), *price))
        .collect()
}

fn cash(
    opening: &str,
    end: &str,
    capital: Decimal,
    flows: &[(&str, Decimal, Decimal)],
) -> ScopeCashFlows {
    ScopeCashFlows {
        opening_date: opening.parse().unwrap(),
        end_date: end.parse().unwrap(),
        opening_capital: capital,
        opening_outflow: Decimal::ZERO,
        invested_before_opening: false,
        idle_days: vec![],
        flows: flows
            .iter()
            .map(|(date, inflow, outflow)| (date.parse().unwrap(), *inflow, *outflow))
            .collect(),
    }
}

/// The scope's own money replayed into a benchmark, worked by hand.
#[test]
fn a_benchmark_replays_the_scopes_deposits_and_withdrawals() {
    let currency = Currency::parse("USD").unwrap();
    let z = Decimal::ZERO;
    let rally = quotes(&[
        ("2026-01-01", dec!(100)),
        ("2026-01-02", dec!(100)),
        ("2026-01-03", dec!(200)),
    ]);
    let cases: Vec<(&str, ScopeCashFlows, Option<Decimal>)> = vec![
        (
            // No flows: the replay is the price return.
            "no flows",
            cash("2026-01-01", "2026-01-03", dec!(1000), &[]),
            Some(dec!(1)),
        ),
        (
            // 1000 more bought at the Jan 2 close (100) before the rally:
            // 20 units worth 4000; 1000 (1+R) + 1000 (1+R)^(1/2) = 4000.
            "deposit before the rally",
            cash(
                "2026-01-01",
                "2026-01-03",
                dec!(1000),
                &[("2026-01-03", dec!(1000), z)],
            ),
            Some(dec!(1.43844719)),
        ),
        (
            // 500 sold at the Jan 2 close (100): 5 units left, worth 1000;
            // 1000 (1+R) - 500 (1+R)^(1/2) = 1000.
            "withdrawal before the rally",
            cash(
                "2026-01-01",
                "2026-01-03",
                dec!(1000),
                &[("2026-01-02", z, dec!(500))],
            ),
            Some(dec!(0.6403882)),
        ),
        (
            // A deposit dated before the first quote joins the opening
            // capital: 2000 from the start, the price return.
            "deposit before the first quote",
            cash(
                "2025-12-31",
                "2026-01-03",
                dec!(1000),
                &[("2025-12-31", dec!(1000), z)],
            ),
            Some(dec!(1)),
        ),
    ];
    for (name, flows, expected) in cases {
        let result = measure_price_series_replayed(
            "SPY",
            &currency,
            &rally,
            None,
            &flows,
            RiskFreeRate::Zero,
        );
        assert_eq!(
            result.returns.twr.period,
            Some(dec!(1)),
            "{name}: price return"
        );
        assert_eq!(result.returns.money_weighted.period, expected, "{name}");
        let curve = &result.returns.money_weighted.series;
        assert_eq!(
            curve.last().map(|p| p.value),
            expected,
            "{name}: curve ends there"
        );
    }
}

#[test]
fn a_replay_without_quotes_after_the_opening_says_why() {
    let currency = Currency::parse("USD").unwrap();
    let before = quotes(&[("2026-01-01", dec!(100)), ("2026-01-02", dec!(110))]);
    let result = measure_price_series_replayed(
        "SPY",
        &currency,
        &before,
        None,
        &cash("2026-02-01", "2026-02-10", dec!(1000), &[]),
        RiskFreeRate::Zero,
    );
    assert_eq!(result.returns.twr.period, Some(dec!(0.1)));
    assert_eq!(result.returns.money_weighted.period, None);
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::TwoQuotePointsRequired)
    );
}

#[test]
fn a_replay_with_no_money_to_replay_withholds_the_money_weighted_view() {
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[("2026-01-01", dec!(100)), ("2026-01-02", dec!(110))]);
    let result = measure_price_series_unreplayed("SPY", &currency, &prices, RiskFreeRate::Zero);
    // The price return stays; it is not presented as the scope's money.
    assert_eq!(result.returns.twr.period, Some(dec!(0.1)));
    assert_eq!(result.returns.money_weighted.period, None);
    assert!(result.returns.money_weighted.series.is_empty());
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::BenchmarkReplayUnavailable)
    );
    // Without a scope to replay, a benchmark is one sum invested at the
    // first close: both views are its price return.
    let plain = measure_price_series("SPY", &currency, &prices, RiskFreeRate::Zero);
    assert_eq!(plain.returns.money_weighted.period, Some(dec!(0.1)));
}

/// The opening day's money, replayed as the scope's own return counts
/// it: the deposits bought at the close before, the withdrawals sold at
/// the day's close.
#[test]
fn a_replay_counts_the_first_days_money_in_and_out_apart() {
    let currency = Currency::parse("USD").unwrap();
    let earlier = ("2026-01-01".parse().unwrap(), dec!(100));
    let prices = quotes(&[("2026-01-02", dec!(110)), ("2026-01-03", dec!(121))]);
    let opening = |money_in: Decimal, money_out: Decimal| ScopeCashFlows {
        opening_date: "2026-01-02".parse().unwrap(),
        end_date: "2026-01-03".parse().unwrap(),
        opening_capital: money_in,
        opening_outflow: money_out,
        invested_before_opening: true,
        idle_days: vec![],
        flows: vec![],
    };
    // 1000 buys 10 units at 100; 800 sells 7.27 at 110, leaving 300,
    // worth 330 a day later: 1000·g² − 800·g = 330 with g = √(1 + R),
    // so R = 1.1² − 1, the price's own 21 %.
    for (money_in, money_out) in [(dec!(1000), dec!(800)), (dec!(1000), dec!(1000))] {
        let result = measure_price_series_replayed(
            "SPY",
            &currency,
            &prices,
            Some(earlier),
            &opening(money_in, money_out),
            RiskFreeRate::Zero,
        );
        // The price return keeps its own window.
        assert_eq!(result.returns.twr.period, Some(dec!(0.1)));
        assert_eq!(
            result.returns.money_weighted.period,
            Some(dec!(0.21)),
            "{money_in} in, {money_out} out"
        );
        // The replay curve opens on the scope's first day, not on the
        // synthetic day-before anchor.
        assert_eq!(
            result
                .returns
                .money_weighted
                .series
                .first()
                .map(|point| point.date),
            Some("2026-01-02".parse().unwrap())
        );
    }
    // Without a close before the opening day, the day's money is netted
    // at its close: 200 bought at 110 earns the 10 % that follows.
    let netted = measure_price_series_replayed(
        "SPY",
        &currency,
        &prices,
        None,
        &opening(dec!(1000), dec!(800)),
        RiskFreeRate::Zero,
    );
    assert_eq!(netted.returns.money_weighted.period, Some(dec!(0.1)));
}

#[test]
fn a_replay_matches_an_account_holding_the_benchmark_across_weekends() {
    use chrono::Datelike;
    // Monday opening (2026-01-05) with a Friday prior close (2026-01-02), a 3%
    // day-one move, a 10x deposit on a later Monday (2026-01-19), weekday-only
    // benchmark quotes, and a Sunday window end (2026-02-01).
    let currency = Currency::parse("USD").unwrap();
    let friday: NaiveDate = "2026-01-02".parse().unwrap();
    let monday_open: NaiveDate = "2026-01-05".parse().unwrap();
    let monday_deposit: NaiveDate = "2026-01-19".parse().unwrap();
    let sunday_end: NaiveDate = "2026-02-01".parse().unwrap();

    // Weekday-only prices: Friday 100, Monday 103, then +0.5% per trading day.
    let mut trading_prices = vec![(friday, dec!(100))];
    let mut p = dec!(100);
    let mut d = monday_open;
    while d <= sunday_end {
        if !matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun) {
            p = if d == monday_open {
                dec!(103)
            } else {
                (p * dec!(1.005)).round_dp(4)
            };
            trading_prices.push((d, p));
        }
        d = d.succ_opt().unwrap();
    }

    // Build the calendar-daily account holding 100% of this benchmark:
    // 1000 in on Monday (bought at carried Friday price 100), 10000 more on
    // 2026-01-19 (bought at carried Friday close).
    let mut units = dec!(1000) / dec!(100);
    let mut contributed = dec!(1000);
    let mut last_price = dec!(100);
    let mut account_history = Vec::new();
    let mut d = monday_open;
    while d <= sunday_end {
        let prev_price = last_price;
        if let Some(&(_, quoted)) = trading_prices.iter().find(|(qd, _)| *qd == d) {
            last_price = quoted;
        }
        let inflow = if d == monday_deposit {
            dec!(10000)
        } else {
            Decimal::ZERO
        };
        if !inflow.is_zero() {
            units += inflow / prev_price;
            contributed += inflow;
        }
        let mut day = dated(
            &d.to_string(),
            (units * last_price).round_dp(8),
            inflow,
            Decimal::ZERO,
        );
        day.net_contribution_base = contributed;
        day.net_contribution = contributed;
        account_history.push(day);
        d = d.succ_opt().unwrap();
    }

    let account = measured_from(&account_history, MeasureProfile::Full, Baseline::Inception);
    let replay = measure_price_series_replayed(
        "SPY",
        &currency,
        &trading_prices[1..],
        Some(trading_prices[0]),
        &ScopeCashFlows {
            opening_date: monday_open,
            end_date: sunday_end,
            opening_capital: dec!(1000),
            opening_outflow: Decimal::ZERO,
            invested_before_opening: true,
            idle_days: vec![],
            flows: vec![(monday_deposit, dec!(10000), Decimal::ZERO)],
        },
        RiskFreeRate::Zero,
    );

    assert_eq!(
        replay.returns.money_weighted.period,
        account.returns.money_weighted.period
    );
    assert_eq!(
        replay
            .returns
            .money_weighted
            .series
            .first()
            .map(|pt| pt.date),
        account
            .returns
            .money_weighted
            .series
            .first()
            .map(|pt| pt.date)
    );
    assert_eq!(
        replay
            .returns
            .money_weighted
            .series
            .last()
            .map(|pt| pt.date),
        account
            .returns
            .money_weighted
            .series
            .last()
            .map(|pt| pt.date)
    );
}

#[test]
fn a_replay_does_not_carry_a_stale_benchmark_past_a_holiday_gap() {
    let currency = Currency::parse("USD").unwrap();
    let stale_prices = quotes(&[("2025-01-02", dec!(100)), ("2025-01-10", dec!(110))]);
    let flows = cash(
        "2025-01-02",
        "2026-06-01",
        dec!(1000),
        &[("2025-06-01", dec!(5000), Decimal::ZERO)],
    );
    let result = measure_price_series_replayed(
        "DELIST",
        &currency,
        &stale_prices,
        None,
        &flows,
        RiskFreeRate::Zero,
    );
    // Stops at the benchmark's own last quote instead of carrying flat for 17 months.
    assert_eq!(
        result.returns.money_weighted.series.last().map(|p| p.date),
        Some("2025-01-10".parse().unwrap())
    );
    assert_eq!(result.returns.money_weighted.period, Some(dec!(0.1)));
    assert_eq!(result.returns.money_weighted.annualized, None);

    // A later quote beyond `cash.end_date` must not defeat the stale-quote cutoff.
    let prices_with_later_quote = quotes(&[
        ("2025-01-02", dec!(100)),
        ("2025-01-10", dec!(110)),
        ("2026-06-02", dec!(120)),
    ]);
    let bounded = measure_price_series_replayed(
        "DELIST",
        &currency,
        &prices_with_later_quote,
        None,
        &flows,
        RiskFreeRate::Zero,
    );
    assert_eq!(
        bounded.returns.money_weighted.series.last().map(|p| p.date),
        Some("2025-01-10".parse().unwrap())
    );
    assert_eq!(bounded.returns.money_weighted.period, Some(dec!(0.1)));
    assert_eq!(bounded.returns.money_weighted.annualized, None);
}

#[test]
fn a_replay_requires_more_than_one_day() {
    let currency = Currency::parse("USD").unwrap();
    let earlier = ("2026-01-01".parse().unwrap(), dec!(100));
    let prices = quotes(&[("2026-01-02", dec!(110)), ("2026-01-03", dec!(121))]);
    let one_day = ScopeCashFlows {
        opening_date: "2026-01-02".parse().unwrap(),
        end_date: "2026-01-02".parse().unwrap(),
        opening_capital: dec!(1000),
        opening_outflow: Decimal::ZERO,
        invested_before_opening: true,
        idle_days: vec![],
        flows: vec![],
    };
    let result = measure_price_series_replayed(
        "SPY",
        &currency,
        &prices,
        Some(earlier),
        &one_day,
        RiskFreeRate::Zero,
    );
    assert_eq!(result.returns.money_weighted.period, None);
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::TwoQuotePointsRequired)
    );
}

#[test]
fn a_replay_never_opens_short() {
    // The scope took out more before the benchmark's first quote than it
    // had put in: the replay opens with nothing, not a short position,
    // and the later deposit is what it measures.
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[
        ("2026-01-01", dec!(100)),
        ("2026-01-02", dec!(110)),
        ("2026-01-03", dec!(121)),
    ]);
    let flows = cash(
        "2025-12-01",
        "2026-01-03",
        dec!(1000),
        &[
            ("2025-12-15", Decimal::ZERO, dec!(1500)),
            ("2026-01-02", dec!(1000), Decimal::ZERO),
        ],
    );
    let history = replay_history(&prices, &flows).unwrap();
    assert_eq!(history[0].total_value_base, Decimal::ZERO);
    assert!(history
        .iter()
        .all(|day| !day.total_value_base.is_sign_negative()));
    let result =
        measure_price_series_replayed("SPY", &currency, &prices, None, &flows, RiskFreeRate::Zero);
    // 1000 bought at the Jan 1 close (100), worth 1210 on Jan 3.
    assert_eq!(history[2].total_value_base, dec!(1210));
    assert!(result.returns.money_weighted.period.is_some());
}

#[test]
fn a_holdings_window_ending_unvalued_has_no_time_weighted_return() {
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2026-01-02", dec!(1010), z, z),
        dated("2026-01-03", dec!(300), z, z),
    ];
    history[2].value_status = ValueStatus::Unavailable;
    let result = holdings_measured(&history, Some("2026-01-01"));
    let twr = &result.returns.twr;
    assert_eq!(twr.period, None);
    assert!(twr.series.is_empty());
    assert!(matches!(
        twr.unavailable_reason,
        Some(QualityNote::CoverageUnavailable { .. })
    ));
    // A holdings scope has no money-weighted return, valued or not.
    let money_weighted = &result.returns.money_weighted;
    assert_eq!(money_weighted.period, None);
    assert!(money_weighted.series.is_empty());
}

#[test]
fn the_yearly_money_weighted_rate_is_the_period_rate_over_a_year() {
    // From inception the period opens a day before the first close, on the
    // 1000 contributed: 400 days to the last close, at +10%.
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2025-01-02", dec!(1050), z, z),
        dated("2026-02-05", dec!(1100), z, z),
    ];
    for day in &mut history {
        day.net_contribution_base = dec!(1000);
    }
    let result = measured_from(&history, MeasureProfile::Full, Baseline::Inception);
    let view = &result.returns.money_weighted;
    assert_eq!(view.period, Some(dec!(0.1)));
    // 1.1^(365.25/400) - 1: the yearly rate counts from the opening day,
    // not from the first close.
    assert_eq!(view.annualized, Some(dec!(0.09092952)));
    // Under a year there is no yearly rate, for either method.
    let short = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2026-12-30", dec!(1010), z, z),
    ];
    let result = measured(&short, MeasureProfile::Full);
    assert_eq!(result.returns.money_weighted.period, Some(dec!(0.01)));
    assert_eq!(result.returns.money_weighted.annualized, None);
    assert_eq!(result.returns.twr.annualized, None);
    // From a year on there is one.
    let year = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2027-01-01", dec!(1010), z, z),
    ];
    let result = measured(&year, MeasureProfile::Full);
    assert!(result.returns.money_weighted.annualized.is_some());
    assert!(result.returns.twr.annualized.is_some());
}

#[test]
fn a_replay_sells_no_more_than_it_holds() {
    // The scope withdraws 900 when the replay holds only 500 (10 units at
    // 50): it sells those 10 units and never goes short.
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[
        ("2026-01-01", dec!(100)),
        ("2026-01-02", dec!(50)),
        ("2026-01-03", dec!(100)),
    ]);
    let flows = cash(
        "2026-01-01",
        "2026-01-03",
        dec!(1000),
        &[("2026-01-02", Decimal::ZERO, dec!(900))],
    );
    let result =
        measure_price_series_replayed("SPY", &currency, &prices, None, &flows, RiskFreeRate::Zero);
    assert_eq!(result.returns.twr.period, Some(Decimal::ZERO));
    // The replay liquidates 500 of the original 1000. The recovery the next
    // day cannot change the 50% loss once there are no units left.
    let mwr = result.returns.money_weighted;
    assert_eq!(mwr.period, Some(dec!(-0.5)));
    assert_eq!(mwr.series[1].value, dec!(-0.5));
    assert_eq!(mwr.series[2].value, mwr.series[1].value);
    let history = replay_history(&prices, &flows).unwrap();
    assert!(history
        .iter()
        .all(|day| !day.total_value_base.is_sign_negative()));
}

#[test]
fn a_period_opening_on_a_negative_close_starts_at_the_first_funded_one() {
    let z = Decimal::ZERO;
    let history = vec![
        dated("2026-01-01", dec!(-5), z, z),
        dated("2026-01-02", dec!(995), dec!(1000), z),
    ];
    let flows = period_flows(&history);
    assert_eq!(
        opening_index(&history, &flows, Opening::Close),
        Ok((1, Opening::Close))
    );
    assert_eq!(
        opening_index(&history, &flows, Opening::Contribution),
        Ok((0, Opening::Contribution))
    );
    assert_eq!(
        opening_index(&history[..1], &[], Opening::Close),
        Err(QualityNote::MoneyWeightedNoCapital)
    );
}

#[test]
fn a_period_opening_on_a_negative_close_skips_an_unvalued_one() {
    // The second close carries a partial 100: the period opens on the
    // valued 200 and returns 10 %, not 120 % from the partial value.
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-01", dec!(-100), z, z),
        dated("2026-01-02", dec!(100), z, z),
        dated("2026-01-03", dec!(200), z, z),
        dated("2026-01-04", dec!(220), z, z),
    ];
    history[1].value_status = ValueStatus::Unavailable;
    assert_eq!(
        opening_index(&history, &period_flows(&history), Opening::Close),
        Ok((2, Opening::Close))
    );
    let money_weighted = measured(&history, MeasureProfile::Full)
        .returns
        .money_weighted;
    assert_eq!(money_weighted.period, Some(dec!(0.1)));
}

/// A close with nothing contributed yet, or with 1000 contributed.
fn unfunded(date: &str, total: Decimal) -> DailyValuation {
    let mut day = row(date, total);
    day.net_contribution = Decimal::ZERO;
    day.net_contribution_base = Decimal::ZERO;
    day
}

fn funded(date: &str, total: Decimal, inflow: Decimal) -> DailyValuation {
    let mut day = dated(date, total, inflow, Decimal::ZERO);
    day.net_contribution = dec!(1000);
    day.net_contribution_base = dec!(1000);
    day
}

#[test]
fn income_before_funding_does_not_lengthen_the_yearly_rate() {
    // A year of income before the first deposit, then six months funded:
    // neither method has a year of history to give a yearly rate for.
    let z = Decimal::ZERO;
    let history = vec![
        unfunded("2024-06-01", dec!(10)),
        unfunded("2025-06-01", dec!(10)),
        funded("2025-06-02", dec!(1010), dec!(1000)),
        funded("2025-12-01", dec!(1110), z),
    ];
    let returns = measured_from(&history, MeasureProfile::Full, Baseline::Inception).returns;
    assert!(returns.twr.period.is_some());
    assert_eq!(returns.twr.annualized, None);
    assert!(returns.money_weighted.period.is_some());
    assert_eq!(returns.money_weighted.annualized, None);
}

#[test]
fn a_funded_opening_that_could_not_be_valued_withholds_money_weighted() {
    // The close before the first deposit carries a partial zero: what the
    // account held when the money came in is not known.
    let z = Decimal::ZERO;
    let mut history = vec![
        unfunded("2026-01-01", dec!(10)),
        unfunded("2026-01-02", z),
        funded("2026-01-03", dec!(1000), dec!(1000)),
        funded("2026-01-04", dec!(1111), z),
    ];
    history[1].value_status = ValueStatus::Unavailable;
    let unvalued = QualityNote::CoverageUnavailable {
        metric: Metric::MoneyWeighted,
    };
    assert_eq!(
        opening_index(&history, &period_flows(&history), Opening::Contribution),
        Err(unvalued.clone())
    );
    let returns = measured_from(&history, MeasureProfile::Full, Baseline::Inception).returns;
    assert_eq!(returns.money_weighted.period, None);
    assert_eq!(returns.money_weighted.unavailable_reason, Some(unvalued));
    assert_eq!(returns.twr.period, None);
}

#[test]
fn a_mixed_component_with_an_unvalued_endpoint_adds_no_money_weighted_return() {
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2026-02-01", dec!(10), z, z),
    ];
    history[1].value_status = ValueStatus::Unavailable;
    let flows = period_flows(&history);
    assert_eq!(
        component_gain_and_capital(
            &history,
            &flows,
            TrackingMode::Transactions,
            false,
            Opening::Close,
            Some(dec!(-990)),
        ),
        (None, None)
    );
}

fn holdings_measured(history: &[DailyValuation], start: Option<&str>) -> PerformanceResult {
    let currency = Currency::parse("USD").unwrap();
    performance_core(
        history,
        &period_flows(history),
        PerformanceOptions {
            holdings: true,
            window_start: start.map(|d| d.parse().unwrap()),
            baseline: Baseline::PeriodStart,
            opening: Opening::Close,
            include_series: true,
            profile: MeasureProfile::Full,
            account_is_base: true,
            currency: &currency,
            risk_free: RiskFreeRate::Zero,
        },
    )
}

#[test]
fn a_holdings_account_charts_its_return_on_cost_over_its_full_history() {
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2026-02-01", dec!(1100), z, z),
        dated("2026-03-01", dec!(1200), z, z),
    ];
    for day in &mut history {
        day.book_basis_base = dec!(1000);
        day.basis_status = BasisStatus::Complete;
    }
    let result = holdings_measured(&history, None);
    let roi = &result.returns.return_on_cost;
    assert_eq!(roi.period, Some(dec!(0.2)));
    assert_eq!(
        roi.series.iter().map(|p| p.value).collect::<Vec<_>>(),
        vec![dec!(0), dec!(0.1), dec!(0.2)]
    );
}

#[test]
fn an_unvalued_close_in_the_middle_puts_no_dip_in_a_curve() {
    let z = Decimal::ZERO;
    // An unvalued close carries no value (here zero): its point holds the
    // last one, and the return between the valued endpoints stands.
    let mut history = vec![
        dated("2026-01-01", dec!(1000), z, z),
        dated("2026-01-02", dec!(1050), z, z),
        dated("2026-01-03", z, z, z),
        dated("2026-01-04", dec!(1100), z, z),
    ];
    history[2].value_status = ValueStatus::Unavailable;
    let values = |series: &[SeriesPoint]| series.iter().map(|p| p.value).collect::<Vec<_>>();
    let held = vec![dec!(0), dec!(0.05), dec!(0.05), dec!(0.1)];

    let money_weighted = measured(&history, MeasureProfile::Full)
        .returns
        .money_weighted;
    assert_eq!(money_weighted.period, Some(dec!(0.1)));
    assert_eq!(values(&money_weighted.series), held);

    for day in &mut history {
        day.book_basis_base = dec!(1000);
        day.basis_status = BasisStatus::Complete;
    }
    let roi = holdings_measured(&history, None).returns.return_on_cost;
    assert_eq!(roi.period, Some(dec!(0.1)));
    assert_eq!(values(&roi.series), held);
}

#[test]
fn a_return_on_cost_curve_ends_on_its_headline_for_a_small_book_cost() {
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2026-01-01", dec!(0.5), z, z),
        dated("2026-01-02", dec!(0.75), z, z),
    ];
    for day in &mut history {
        day.book_basis_base = dec!(0.5);
        day.basis_status = BasisStatus::Complete;
    }
    let roi = holdings_measured(&history, None).returns.return_on_cost;
    assert_eq!(roi.period, Some(dec!(0.5)));
    assert_eq!(roi.series.last().map(|p| p.value), roi.period);
}

#[test]
fn a_holdings_window_has_no_money_weighted_return() {
    // Its flows are inferred between snapshots, in amount and in date: a
    // dated window has the chained time-weighted return and nothing to
    // weigh by money.
    let z = Decimal::ZERO;
    let history = vec![
        dated("2025-01-01", dec!(1000), z, z),
        dated("2025-07-01", dec!(1050), z, z),
        dated("2026-01-01", dec!(1100), z, z),
    ];
    let result = holdings_measured(&history, Some("2025-01-01"));
    assert_eq!(result.returns.twr.period, Some(dec!(0.1)));
    assert!(result.returns.twr.annualized.is_some());
    let money_weighted = &result.returns.money_weighted;
    assert_eq!(money_weighted.period, None);
    assert_eq!(money_weighted.annualized, None);
    assert_eq!(
        money_weighted.unavailable_reason,
        Some(QualityNote::HoldingsMoneyWeightedNotApplicable)
    );
}

#[test]
fn from_inception_the_time_weighted_return_starts_at_the_first_deposit() {
    // 385 of dividends and nothing contributed, then a 50000 deposit: the
    // income-only closes are too small a base to compound.
    let z = Decimal::ZERO;
    let mut history = vec![
        dated("2023-03-28", dec!(385), z, z),
        dated("2023-03-29", dec!(400), z, z),
        dated("2025-02-03", dec!(50400), dec!(50000), z),
        dated("2025-02-04", dec!(50500), z, z),
    ];
    for day in &mut history[..2] {
        day.net_contribution_base = z;
        day.net_contribution = z;
    }
    let from_inception = measured_from(&history, MeasureProfile::Full, Baseline::Inception);
    // Only the funded step counts: 50500 / 50400 - 1.
    assert_eq!(from_inception.returns.twr.period, Some(dec!(0.00198413)));
    // A window starting later opens already funded and keeps every step.
    let later = measured_from(&history, MeasureProfile::Full, Baseline::PeriodStart);
    assert!(later.returns.twr.period > from_inception.returns.twr.period);
}

#[test]
fn money_weighted_equals_the_time_weighted_return_without_flows() {
    let z = Decimal::ZERO;
    let history = vec![
        dated("2026-01-01", dec!(250), z, z),
        dated("2026-01-02", dec!(240), z, z),
        dated("2026-02-01", dec!(275), z, z),
    ];
    let result = measured(&history, MeasureProfile::Full);
    assert_eq!(
        result.returns.money_weighted.period,
        result.returns.twr.period
    );
    assert_eq!(
        result.returns.money_weighted.series,
        result.returns.twr.series
    );
}

#[test]
fn money_weighted_reports_why_it_is_unavailable() {
    let z = Decimal::ZERO;
    let mut unknown = vec![
        dated("2026-01-01", dec!(100), z, z),
        dated("2026-01-02", dec!(150), dec!(50), z),
    ];
    unknown[1].flow.source = FlowSource::Unknown;
    let result = measured(&unknown, MeasureProfile::Full);
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::MoneyWeightedUnknownFlow)
    );
    assert!(result.returns.money_weighted.series.is_empty());

    let never_funded = vec![dated("2026-01-01", z, z, z), dated("2026-01-02", z, z, z)];
    let result = measured(&never_funded, MeasureProfile::Full);
    assert_eq!(result.returns.money_weighted.period, None);
    assert_eq!(
        result.returns.money_weighted.unavailable_reason,
        Some(QualityNote::MoneyWeightedNoCapital)
    );
    // Transaction accounts have no return on cost, and say so.
    assert_eq!(
        result.returns.return_on_cost.unavailable_reason,
        Some(QualityNote::ReturnOnCostNotApplicable)
    );
}

/// Three days where the second has a 2.50 outflow stamped with `source`
/// and the net contribution drops by 2.50.
fn with_stamped_outflow(source: FlowSource) -> PerformanceResult {
    let mut history = vec![
        row("2026-05-01", dec!(100)),
        row("2026-05-02", dec!(97.5)),
        row("2026-05-03", dec!(99)),
    ];
    history[1].net_contribution_base = dec!(97.5);
    history[2].net_contribution_base = dec!(97.5);
    history[1].flow = DailyFlow {
        inflow_base: Decimal::ZERO,
        outflow_base: if source == FlowSource::NoFlow {
            Decimal::ZERO
        } else {
            dec!(2.5)
        },
        source,
    };
    let currency = Currency::parse("CAD").unwrap();
    performance_core(
        &history,
        &period_flows(&history),
        PerformanceOptions {
            holdings: false,
            window_start: None,
            baseline: Baseline::Inception,
            opening: Opening::Contribution,
            include_series: false,
            profile: MeasureProfile::Full,
            account_is_base: true,
            currency: &currency,
            risk_free: RiskFreeRate::Zero,
        },
    )
}

#[test]
fn a_stamped_inferred_flow_counts_as_stamped_and_reports_the_inference() {
    let inferred = with_stamped_outflow(FlowSource::NetContributionFallback);
    let exact = with_stamped_outflow(FlowSource::CashAmount);
    assert_eq!(inferred.returns, exact.returns);
    assert!(inferred.returns.twr.period.is_some());
    for note in [
        QualityNote::NetContributionFlows,
        QualityNote::DegradedFlowProvenance,
    ] {
        assert!(inferred.data_quality.warnings.contains(&note), "{note:?}");
        assert!(!exact.data_quality.warnings.contains(&note), "{note:?}");
    }
}

#[test]
fn measure_infers_no_flow_the_value_stage_did_not_stamp() {
    // The net contribution drops by 2.50 but no flow was stamped: the
    // drop is a loss, not an outflow measure reconstructs.
    let unstamped = with_stamped_outflow(FlowSource::NoFlow);
    let stamped = with_stamped_outflow(FlowSource::CashAmount);
    assert_ne!(unstamped.returns.twr.period, stamped.returns.twr.period);
    assert!(!unstamped
        .data_quality
        .warnings
        .contains(&QualityNote::NetContributionFlows));
}

fn date(value: &str) -> NaiveDate {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
}

/// Risk over samples whose window opens on `opening_date` and ends on the
/// last sample, with the annualised return such a window reports.
fn risk_of(samples: &[RiskSample], opening_date: NaiveDate) -> Risk {
    risk_against(samples, opening_date, RiskFreeRate::Zero)
}

/// `risk_of`, with Sharpe and Sortino measured against `risk_free`.
fn risk_against(
    samples: &[RiskSample],
    opening_date: NaiveDate,
    risk_free: RiskFreeRate<'_>,
) -> Risk {
    let end = samples.last().map_or(opening_date, |sample| sample.date);
    let growth = samples.iter().fold(Decimal::ONE, |growth, sample| {
        growth * (Decimal::ONE + sample.simple_return)
    }) - Decimal::ONE;
    risk_from_samples(
        samples,
        Some(opening_date),
        (opening_date, end),
        ratio_return(
            annualize(opening_date, end, Some(growth)),
            opening_date,
            end,
            MIN_ANNUALIZATION_DAYS,
        ),
        risk_free,
    )
}

#[test]
fn security_proxy_interpolates_log_returns_and_requires_bracketing_prices() {
    let opening = date("2024-01-01");
    let day = |offset| opening + chrono::Duration::days(offset);
    let samples: Vec<_> = [dec!(0.21), dec!(-0.1), dec!(0.1)]
        .into_iter()
        .enumerate()
        .map(|(index, simple_return)| RiskSample {
            date: day(122 * (index as i64 + 1)),
            period_days: 122,
            simple_return,
        })
        .collect();
    let closes: Vec<_> = (-1..=367)
        .step_by(2)
        .map(|offset| {
            let price = if (1..123).contains(&offset) || offset >= 245 {
                dec!(121)
            } else {
                dec!(100)
            };
            (day(offset), price)
        })
        .collect();
    let measure = |closes| {
        risk_against(
            &samples,
            opening,
            RiskFreeRate::Security(&RiskFreeSecurity {
                asset: RiskFreeAsset {
                    id: "proxy".into(),
                    name: "Cash proxy".into(),
                },
                closes: Ok(closes),
            }),
        )
    };
    let risk = measure(closes.clone());
    // At the four period boundaries the interpolated prices are 110, 110,
    // 110, 121: excess log returns are ln(1.21), ln(0.9), and zero.
    let annual_scale = (365.25_f64 / 122.0).sqrt();
    let (a, b) = (1.21_f64.ln(), 0.9_f64.ln());
    let mean = (a + b) / 3.0;
    let deviation =
        (((a - mean).powi(2) + (b - mean).powi(2) + mean.powi(2)) / 2.0).sqrt() * annual_scale;
    let annual_rate = 1.1_f64.powf(365.25 / 366.0) - 1.0;
    let excess = (1.21_f64 * 0.9 * 1.1).powf(365.25 / 366.0) - 1.0 - annual_rate;
    let close_to = |value: Option<Decimal>, expected: f64| {
        assert!((value.unwrap().to_string().parse::<f64>().unwrap() - expected).abs() < 0.000001);
    };
    close_to(risk.risk_free_rate, annual_rate);
    close_to(risk.sharpe_volatility, deviation);
    close_to(risk.sharpe_ratio, excess / deviation);
    close_to(
        risk.sortino_ratio,
        excess / (-b / 3.0_f64.sqrt() * annual_scale),
    );
    assert_eq!(risk.volatility, risk_of(&samples, opening).volatility);
    assert_eq!(risk.calmar_ratio, risk_of(&samples, opening).calmar_ratio);

    let without = |offsets: std::ops::RangeInclusive<i64>| {
        closes
            .iter()
            .copied()
            .filter(|(date, _)| !offsets.contains(&(*date - opening).num_days()))
            .collect()
    };
    assert_eq!(measure(without(3..=9)).sharpe_ratio, risk.sharpe_ratio); // exactly 10 days
    for incomplete in [without(3..=11), without(-1..=-1), without(367..=367)] {
        let risk = measure(incomplete);
        assert_eq!(risk.risk_free_rate, None);
        assert_eq!(risk.sharpe_ratio, None);
        assert_eq!(risk.sortino_ratio, None);
        assert_eq!(
            risk.sharpe_unavailable_reason,
            Some(RatioNote::RiskFreePricesMissing)
        );
        assert_eq!(
            risk.sortino_unavailable_reason,
            Some(RatioNote::RiskFreePricesMissing)
        );
    }
}

/// Each ratio's reason for being absent: Calmar, Sharpe, Sortino.
fn ratio_reasons(risk: &Risk) -> [Option<RatioNote>; 3] {
    [
        risk.calmar_unavailable_reason,
        risk.sharpe_unavailable_reason,
        risk.sortino_unavailable_reason,
    ]
}

fn risk_samples_from(returns: &[Decimal], opening_date: NaiveDate) -> Vec<RiskSample> {
    returns
        .iter()
        .enumerate()
        .map(|(index, simple_return)| RiskSample {
            date: opening_date + chrono::Days::new(index as u64 + 1),
            simple_return: *simple_return,
            period_days: 1,
        })
        .collect()
}

#[test]
fn period_count_is_the_number_of_returns_in_the_series() {
    let samples = risk_samples_from(&[dec!(-0.01); 19], date("2026-01-01"));

    assert_eq!(risk_of(&samples, date("2026-01-01")).period_count, Some(19));
}

#[test]
fn calmar_divides_annualized_return_by_drawdown_depth() {
    let samples = vec![
        RiskSample {
            date: date("2025-07-01"),
            simple_return: dec!(0.2),
            period_days: 181,
        },
        RiskSample {
            date: date("2026-01-01"),
            simple_return: dec!(-0.1),
            period_days: 184,
        },
    ];

    let risk = risk_of(&samples, date("2025-01-01"));

    // 1.2 x 0.9 compounds to 1.08, which over 365 days annualises to 8.0057%,
    // against a 10% drawdown.
    assert_eq!(risk.max_drawdown, Some(dec!(-0.1)));
    assert_eq!(risk.calmar_ratio.unwrap().round_dp(6), dec!(0.800569));
}

#[test]
fn calmar_is_absent_without_a_drawdown_to_divide_by() {
    // A year of flat days: long enough to annualise, with nothing lost.
    let samples = risk_samples_from(&[Decimal::ZERO; 365], date("2026-01-01"));

    let risk = risk_of(&samples, date("2026-01-01"));

    assert_eq!(risk.max_drawdown, Some(Decimal::ZERO));
    assert_eq!(risk.calmar_ratio, None);
    // Nor any volatility or loss for Sharpe and Sortino to divide by.
    assert_eq!(risk.sharpe_ratio, None);
    assert_eq!(risk.sortino_ratio, None);
    assert_eq!(
        ratio_reasons(&risk),
        [
            Some(RatioNote::NoDrawdown),
            Some(RatioNote::NoVolatility),
            Some(RatioNote::NoLosses),
        ]
    );
}

#[test]
fn calmar_needs_a_window_long_enough_to_annualize() {
    let samples = vec![
        RiskSample {
            date: date("2026-05-02"),
            simple_return: dec!(0.1),
            period_days: 1,
        },
        RiskSample {
            date: date("2026-05-20"),
            simple_return: dec!(-0.2),
            period_days: 18,
        },
    ];

    let risk = risk_of(&samples, date("2026-05-01"));

    assert!(risk.max_drawdown.is_some());
    assert_eq!(risk.calmar_ratio, None);
    assert_eq!(risk.sharpe_ratio, None);
    assert_eq!(risk.sortino_ratio, None);
    assert_eq!(ratio_reasons(&risk), [Some(RatioNote::UnderAYear); 3]);
}

#[test]
fn sharpe_and_sortino_divide_annualized_return_by_volatility_and_downside_deviation() {
    let samples = vec![
        RiskSample {
            date: date("2025-07-01"),
            simple_return: dec!(0.2),
            period_days: 181,
        },
        RiskSample {
            date: date("2026-01-01"),
            simple_return: dec!(-0.1),
            period_days: 184,
        },
    ];

    let risk = risk_of(&samples, date("2025-01-01"));

    // The 8.0057% a year of the Calmar case, over log returns ln 1.2 and ln 0.9
    // taken twice a year: their sample deviation annualises to 28.78%, and the
    // loss alone, averaged over both observations, to 10.54%.
    assert_eq!(risk.volatility.unwrap().round_dp(6), dec!(0.287781));
    assert_eq!(risk.sharpe_ratio.unwrap().round_dp(6), dec!(0.278187));
    assert_eq!(risk.sortino_ratio.unwrap().round_dp(6), dec!(0.759578));
    assert_eq!(ratio_reasons(&risk), [None; 3]);
}

#[test]
fn sortino_needs_a_loss_to_divide_by() {
    // A year of small gains that vary: a volatility, but no downside.
    let returns: Vec<Decimal> = (0..365)
        .map(|day| {
            if day % 2 == 0 {
                dec!(0.001)
            } else {
                dec!(0.002)
            }
        })
        .collect();
    let samples = risk_samples_from(&returns, date("2025-01-01"));

    let risk = risk_of(&samples, date("2025-01-01"));

    assert!(risk.sharpe_ratio.is_some());
    assert_eq!(risk.sortino_ratio, None);
    assert_eq!(risk.sharpe_unavailable_reason, None);
    assert_eq!(risk.sortino_unavailable_reason, Some(RatioNote::NoLosses));
}

/// Two returns half a year apart over a year: 1.2 then 0.9, as in the
/// Calmar case.
fn half_years() -> Vec<RiskSample> {
    vec![
        RiskSample {
            date: date("2025-07-01"),
            simple_return: dec!(0.2),
            period_days: 181,
        },
        RiskSample {
            date: date("2026-01-01"),
            simple_return: dec!(-0.1),
            period_days: 184,
        },
    ]
}

#[test]
fn sharpe_and_sortino_measure_the_return_above_a_yearly_risk_free_rate() {
    let none = risk_of(&half_years(), date("2025-01-01"));
    let risk = risk_against(
        &half_years(),
        date("2025-01-01"),
        RiskFreeRate::Yearly(dec!(0.05)),
    );

    assert_eq!(none.risk_free_rate, None);
    assert_eq!(risk.risk_free_rate, Some(dec!(0.05)));
    // The volatility and Calmar have no rate in them.
    assert_eq!(risk.volatility, none.volatility);
    assert_eq!(risk.calmar_ratio, none.calmar_ratio);
    // Sharpe: (8.005693% - 5%) / 28.778058%.
    assert_eq!(risk.sharpe_ratio.unwrap().round_dp(6), dec!(0.104444));
    // Sortino's target is each period's share of ln 1.05, by its days: the
    // fall to 0.9 is measured from 0.0246 rather than from zero, a downside
    // deviation of 12.998376% a year rather than 10.539659%.
    assert_eq!(risk.sortino_ratio.unwrap().round_dp(6), dec!(0.231236));
    assert_eq!(ratio_reasons(&risk), [None; 3]);
}

#[test]
fn a_zero_rate_set_measures_as_none_does() {
    let none = risk_of(&half_years(), date("2025-01-01"));
    let zero = risk_against(
        &half_years(),
        date("2025-01-01"),
        RiskFreeRate::Yearly(Decimal::ZERO),
    );

    assert_eq!(zero.risk_free_rate, Some(Decimal::ZERO));
    assert_eq!(zero.sharpe_ratio, none.sharpe_ratio);
    assert_eq!(zero.sortino_ratio, none.sortino_ratio);
}

#[test]
fn a_rate_for_another_currency_withholds_sharpe_and_sortino() {
    let risk = risk_against(
        &half_years(),
        date("2025-01-01"),
        RiskFreeRate::OtherCurrency(dec!(0.05)),
    );

    assert_eq!(risk.risk_free_rate, Some(dec!(0.05)));
    assert!(risk.calmar_ratio.is_some());
    assert_eq!(risk.sharpe_ratio, None);
    assert_eq!(risk.sortino_ratio, None);
    assert_eq!(
        ratio_reasons(&risk),
        [
            None,
            Some(RatioNote::OtherCurrency),
            Some(RatioNote::OtherCurrency),
        ]
    );
}

#[test]
fn a_window_under_a_year_says_so_before_the_rate_is_read() {
    let samples = risk_samples_from(&[dec!(0.01), dec!(-0.01)], date("2026-01-01"));

    let risk = risk_against(
        &samples,
        date("2026-01-01"),
        RiskFreeRate::OtherCurrency(dec!(0.05)),
    );

    assert_eq!(ratio_reasons(&risk), [Some(RatioNote::UnderAYear); 3]);
}

#[test]
fn a_single_return_says_so_before_the_rate_is_read() {
    // One return over a year: Calmar has a drop to divide, but neither
    // deviation can be taken.
    let samples = vec![RiskSample {
        date: date("2026-01-02"),
        simple_return: dec!(-0.1),
        period_days: 366,
    }];

    let risk = risk_against(
        &samples,
        date("2025-01-01"),
        RiskFreeRate::OtherCurrency(dec!(0.05)),
    );

    assert!(risk.calmar_ratio.is_some());
    assert_eq!(
        ratio_reasons(&risk),
        [
            None,
            Some(RatioNote::IncompleteHistory),
            Some(RatioNote::IncompleteHistory),
        ]
    );
}

#[test]
fn sortino_against_a_rate_counts_returns_below_their_share_of_it() {
    // A year of gains of 0.1% and 0.2% a day: no loss, so no Sortino at 0%.
    let returns: Vec<Decimal> = (0..365)
        .map(|day| {
            if day % 2 == 0 {
                dec!(0.001)
            } else {
                dec!(0.002)
            }
        })
        .collect();
    let samples = risk_samples_from(&returns, date("2025-01-01"));
    let at = |rate| risk_against(&samples, date("2025-01-01"), RiskFreeRate::Yearly(rate));

    // 5% a year is 0.0134% a day: every day beat it.
    let low = at(dec!(0.05));
    assert_eq!(low.sortino_ratio, None);
    assert_eq!(
        low.sortino_unavailable_reason,
        Some(RatioNote::NoneBelowRiskFree)
    );
    assert!(low.sharpe_ratio.is_some());
    // 50% a year is 0.111% a day: the 0.1% days fall short of it.
    let high = at(dec!(0.5));
    assert!(high.sortino_ratio.is_some());
    assert_eq!(high.sortino_unavailable_reason, None);
}

#[test]
fn a_longer_period_owes_more_of_the_rate() {
    // Gains of 0.07% and 0.08% beat a day's share of 20% a year (0.05%),
    // but not a three-day weekend's (0.15%).
    let opening = date("2025-01-01");
    let returns = [dec!(0.0007), dec!(0.0008)];
    let series = |weekend: i64| -> Vec<RiskSample> {
        (0..400u64)
            .map(|index| {
                let days = if index % 5 == 4 { weekend } else { 1 };
                RiskSample {
                    date: opening + chrono::Days::new(index + 1),
                    simple_return: returns[(index % 2) as usize],
                    period_days: days,
                }
            })
            .collect()
    };
    let at = |weekend| {
        let samples = series(weekend);
        risk_against(&samples, opening, RiskFreeRate::Yearly(dec!(0.2)))
    };

    assert_eq!(
        at(1).sortino_unavailable_reason,
        Some(RatioNote::NoneBelowRiskFree)
    );
    assert!(at(3).sortino_ratio.is_some());
}

#[test]
fn a_flat_year_falls_short_of_even_the_smallest_rate() {
    // 0.01% a year, the smallest step the setting takes: every flat day
    // falls short of its share, and the shortfalls are measured, not lost to
    // rounding.
    let samples = risk_samples_from(&[Decimal::ZERO; 366], date("2025-01-01"));

    let risk = risk_against(
        &samples,
        date("2025-01-01"),
        RiskFreeRate::Yearly(dec!(0.0001)),
    );

    let sortino = risk.sortino_ratio.expect("a shortfall every day");
    assert!(sortino < Decimal::ZERO, "{sortino}");
    assert_eq!(risk.sortino_unavailable_reason, None);
    // Nothing moved, so Sharpe still has no volatility to divide.
    assert_eq!(
        risk.sharpe_unavailable_reason,
        Some(RatioNote::NoVolatility)
    );
}

#[test]
fn a_yearly_rate_keeps_its_log_at_either_end_of_its_range() {
    // A rate too small for `1 + rate` to tell apart from 1 as a float.
    let tiny = yearly_log_rate(dec!(0.000000000000000001)).unwrap();
    assert!(tiny > Decimal::ZERO, "{tiny}");
    // Rates just above -100%: the first rounds to -1 as a float, the second
    // to a float that is 1e-16 further from it.
    let steep = yearly_log_rate(dec!(-0.999999999999999999)).unwrap();
    assert!(steep < dec!(-40) && steep > dec!(-42), "{steep}");
    let near = yearly_log_rate(dec!(-0.9999999999999997)).unwrap();
    let expected = Decimal::from_f64(3e-16_f64.ln()).unwrap();
    assert!(
        (near - expected).abs() < dec!(0.000001),
        "{near} vs {expected}"
    );
    // -100% itself has none.
    assert_eq!(yearly_log_rate(dec!(-1)), None);
    assert_eq!(yearly_log_rate(Decimal::ZERO), Some(Decimal::ZERO));
}

/// Calmar and Sharpe are the reported annualised return over the drawdown
/// depth and the volatility, so they can only disagree with it if they
/// annualise over different days.
fn assert_ratios_divide_the_reported_annualized_return(result: &PerformanceResult) {
    let annualized = result
        .returns
        .twr
        .annualized
        .expect("a year of returns annualises");
    let depth = result
        .risk
        .max_drawdown
        .expect("returns have a drawdown")
        .abs();
    let calmar = result
        .risk
        .calmar_ratio
        .expect("a year of returns has a Calmar ratio");
    assert!(
        (calmar * depth - annualized).abs() < dec!(0.000001),
        "calmar {calmar} x depth {depth} != annualized {annualized}"
    );
    let volatility = result.risk.volatility.expect("returns have a volatility");
    let sharpe = result
        .risk
        .sharpe_ratio
        .expect("a year of returns has a Sharpe ratio");
    let excess = annualized - result.risk.risk_free_rate.unwrap_or_default();
    assert!(
        (sharpe * volatility - excess).abs() < dec!(0.000001),
        "sharpe {sharpe} x volatility {volatility} != excess return {excess}"
    );
}

#[test]
fn drawdown_ratios_annualize_from_where_a_late_funded_return_chain_starts() {
    let z = Decimal::ZERO;
    // Seven empty months before the first deposit: the annualised TWR counts
    // from the deposit, and so must the ratios.
    let history = vec![
        unfunded("2024-06-01", z),
        unfunded("2025-01-01", z),
        funded("2025-01-02", dec!(1000), dec!(1000)),
        funded("2025-07-02", dec!(1200), z),
        funded("2026-01-03", dec!(1080), z),
    ];

    let result = measured_from(&history, MeasureProfile::Full, Baseline::Inception);

    assert_ratios_divide_the_reported_annualized_return(&result);
}

#[test]
fn drawdown_ratios_annualize_to_the_end_of_the_window_like_its_return() {
    let z = Decimal::ZERO;
    // Withdrawn in full two days short of a year of returns, then dormant
    // into the next: the annualised TWR runs to the end of the window, and
    // so must the ratios.
    let history = vec![
        unfunded("2025-01-01", z),
        funded("2025-01-02", dec!(1000), dec!(1000)),
        funded("2025-07-02", dec!(1200), z),
        funded("2025-12-30", dec!(1080), z),
        dated("2025-12-31", z, z, dec!(1080)),
        dated("2026-01-04", z, z, z),
    ];

    let result = measured_from(&history, MeasureProfile::Full, Baseline::Inception);

    assert_ratios_divide_the_reported_annualized_return(&result);
}

#[test]
fn ratios_are_withheld_with_the_return_they_divide() {
    let z = Decimal::ZERO;
    // A flow of unknown amount withholds the TWR, though the returns around it
    // still give a drawdown and a volatility.
    let mut unknown_flow = funded("2025-10-01", dec!(1150), z);
    unknown_flow.flow = DailyFlow {
        inflow_base: dec!(50),
        outflow_base: z,
        source: FlowSource::Unknown,
    };
    let history = vec![
        unfunded("2025-01-01", z),
        funded("2025-01-02", dec!(1000), dec!(1000)),
        funded("2025-07-02", dec!(1200), z),
        unknown_flow,
        funded("2026-01-03", dec!(1080), z),
    ];

    let result = measured_from(&history, MeasureProfile::Full, Baseline::Inception);

    assert_eq!(result.returns.twr.annualized, None);
    assert!(result.risk.volatility.is_some());
    assert_eq!(result.risk.calmar_ratio, None);
    assert_eq!(result.risk.sharpe_ratio, None);
    assert_eq!(result.risk.sortino_ratio, None);
    // A year long, but the return over it is unknown.
    assert_eq!(
        ratio_reasons(&result.risk),
        [Some(RatioNote::IncompleteHistory); 3]
    );
}

#[test]
fn price_series_ratios_divide_the_return_it_reports() {
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[
        ("2025-01-01", dec!(100)),
        ("2025-04-01", dec!(120)),
        ("2025-07-01", dec!(90)),
        ("2026-01-02", dec!(108)),
    ]);

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);

    assert_ratios_divide_the_reported_annualized_return(&result);
    assert!(result.risk.sortino_ratio.is_some());
}

#[test]
fn price_series_with_one_date_reports_why_security_ratios_are_unavailable() {
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[("2025-01-01", dec!(100))]);
    let security = RiskFreeSecurity {
        asset: RiskFreeAsset {
            id: "proxy".into(),
            name: "Cash proxy".into(),
        },
        closes: Ok(prices.clone()),
    };

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Security(&security));

    assert_eq!(result.risk.risk_free_asset, Some(security.asset.clone()));
    assert_eq!(result.risk.risk_free_rate, None);
    assert_eq!(result.risk.sharpe_ratio, None);
    assert_eq!(result.risk.sortino_ratio, None);
    assert_eq!(
        ratio_reasons(&result.risk),
        [
            None,
            Some(RatioNote::IncompleteHistory),
            Some(RatioNote::IncompleteHistory),
        ]
    );

    let other_currency = RiskFreeSecurity {
        closes: Err(RatioNote::OtherCurrency),
        ..security
    };
    let result = measure_price_series(
        "X",
        &Currency::parse("CAD").unwrap(),
        &prices,
        RiskFreeRate::Security(&other_currency),
    );
    assert_eq!(
        ratio_reasons(&result.risk),
        [
            None,
            Some(RatioNote::OtherCurrency),
            Some(RatioNote::OtherCurrency),
        ]
    );
}

#[test]
fn price_series_ratios_measure_the_return_above_the_rate() {
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[
        ("2025-01-01", dec!(100)),
        ("2025-04-01", dec!(120)),
        ("2025-07-01", dec!(90)),
        ("2026-01-02", dec!(108)),
    ]);
    let rate = RiskFreeRate::Yearly(dec!(0.04));

    let plain = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);
    let result = measure_price_series("X", &currency, &prices, rate);

    assert_eq!(result.risk.risk_free_rate, Some(dec!(0.04)));
    assert_ratios_divide_the_reported_annualized_return(&result);
    assert!(result.risk.sharpe_ratio < plain.risk.sharpe_ratio);
    assert!(result.risk.sortino_ratio < plain.risk.sortino_ratio);
    // A benchmark replaying a scope's money keeps the same ratios.
    let replayed = measure_price_series_replayed(
        "X",
        &currency,
        &prices,
        None,
        &cash("2025-01-01", "2026-01-02", dec!(1000), &[]),
        rate,
    );
    assert_eq!(replayed.risk, result.risk);
    let unreplayed = measure_price_series_unreplayed(
        "X",
        &currency,
        &prices,
        RiskFreeRate::OtherCurrency(dec!(0.04)),
    );
    assert_eq!(unreplayed.risk.sharpe_ratio, None);
    assert_eq!(
        unreplayed.risk.sharpe_unavailable_reason,
        Some(RatioNote::OtherCurrency)
    );
}

#[test]
fn a_benchmark_in_another_currency_with_two_closes_lacks_history_first() {
    let currency = Currency::parse("USD").unwrap();
    let prices = quotes(&[("2025-01-01", dec!(100)), ("2026-01-02", dec!(90))]);

    let result = measure_price_series(
        "X",
        &currency,
        &prices,
        RiskFreeRate::OtherCurrency(dec!(0.04)),
    );

    assert!(result.returns.twr.annualized.is_some());
    assert_eq!(
        ratio_reasons(&result.risk),
        [
            None,
            Some(RatioNote::IncompleteHistory),
            Some(RatioNote::IncompleteHistory),
        ]
    );
}

#[test]
fn a_price_series_annualizes_a_year_asked_from_a_weekend() {
    let currency = Currency::parse("USD").unwrap();
    // A year asked from Sunday 2025-11-30 to Monday 2026-11-30 opens on
    // Monday's close: 364 days of closes for a 365-day window.
    let year = quotes(&[
        ("2025-12-01", dec!(100)),
        ("2026-04-01", dec!(120)),
        ("2026-07-01", dec!(90)),
        ("2026-11-30", dec!(108)),
    ]);

    let result = measure_price_series("X", &currency, &year, RiskFreeRate::Zero);

    assert_ratios_divide_the_reported_annualized_return(&result);
    assert!(result.risk.sortino_ratio.is_some());

    // A week short of a year, 358 days, still is.
    let week_short = quotes(&[
        ("2025-12-07", dec!(100)),
        ("2026-04-01", dec!(120)),
        ("2026-07-01", dec!(90)),
        ("2026-11-30", dec!(108)),
    ]);

    let result = measure_price_series("X", &currency, &week_short, RiskFreeRate::Zero);

    assert_ratios_divide_the_reported_annualized_return(&result);

    // More than a week short of a year, 357 days, is not one.
    let short = quotes(&[
        ("2025-12-08", dec!(100)),
        ("2026-04-01", dec!(120)),
        ("2026-07-01", dec!(90)),
        ("2026-11-30", dec!(108)),
    ]);

    let result = measure_price_series("X", &currency, &short, RiskFreeRate::Zero);

    assert_eq!(result.returns.twr.annualized, None);
    assert_eq!(result.risk.sharpe_ratio, None);
    assert_eq!(
        ratio_reasons(&result.risk),
        [Some(RatioNote::UnderAYear); 3]
    );
}

#[test]
fn price_series_ratios_are_withheld_when_a_bad_close_breaks_the_samples() {
    let currency = Currency::parse("USD").unwrap();
    // A zero close drops the returns on both sides of it, while the reported
    // return still runs from the first close to the last: a 55% loss, though
    // the samples left compound to a gain. No ratio can pair the two.
    let prices = quotes(&[
        ("2025-01-01", dec!(100)),
        ("2025-04-01", dec!(120)),
        ("2025-07-01", Decimal::ZERO),
        ("2025-10-01", dec!(50)),
        ("2026-01-02", dec!(45)),
    ]);

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);

    assert!(result.returns.twr.annualized.is_some());
    assert!(result.risk.volatility.is_some());
    assert_eq!(result.risk.calmar_ratio, None);
    assert_eq!(result.risk.sharpe_ratio, None);
    assert_eq!(result.risk.sortino_ratio, None);
    assert_eq!(
        ratio_reasons(&result.risk),
        [Some(RatioNote::IncompleteHistory); 3]
    );
}

#[test]
fn sortino_divides_a_downside_deviation_too_small_to_report() {
    let currency = Currency::parse("USD").unwrap();
    // The one loss is a millionth of a unit: its deviation rounds to zero at
    // the stored precision, but it is still a deviation to divide by.
    let prices = quotes(&[
        ("2025-01-01", dec!(1000)),
        ("2025-07-01", dec!(1500)),
        ("2026-01-02", dec!(1499.999999)),
    ]);

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);

    assert!(result.risk.sortino_ratio.is_some());
}

#[test]
fn sharpe_and_sortino_are_withheld_when_a_total_loss_has_no_log_return() {
    let z = Decimal::ZERO;
    // Wiped out on the last close. The yearly return counts that loss, but it
    // has no log return, so the volatility and the downside deviation are
    // taken over the two returns before it and cannot divide it.
    let history = vec![
        unfunded("2025-01-01", z),
        funded("2025-01-02", dec!(1000), dec!(1000)),
        funded("2025-05-01", dec!(1010), z),
        funded("2025-09-01", dec!(1009.899), z),
        funded("2026-01-03", z, z),
    ];

    let result = measured_from(&history, MeasureProfile::Full, Baseline::Inception);

    assert_eq!(result.returns.twr.annualized, Some(dec!(-1)));
    assert!(result.risk.volatility.is_some());
    assert_eq!(result.risk.calmar_ratio, Some(dec!(-1)));
    assert_eq!(result.risk.sharpe_ratio, None);
    assert_eq!(result.risk.sortino_ratio, None);
    assert_eq!(
        ratio_reasons(&result.risk),
        [None, Some(RatioNote::TotalLoss), Some(RatioNote::TotalLoss),]
    );
}

#[test]
fn calmar_divides_the_drawdown_depth_it_reports() {
    let currency = Currency::parse("USD").unwrap();
    // The one drop is a millionth of a unit: the drawdown reported beside
    // Calmar rounds to zero, which is no depth to divide by.
    let prices = quotes(&[
        ("2025-01-01", dec!(1000)),
        ("2025-07-01", dec!(1500)),
        ("2026-01-02", dec!(1499.999999)),
    ]);

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);

    assert_eq!(result.risk.max_drawdown, Some(Decimal::ZERO));
    assert_eq!(result.risk.calmar_ratio, None);
    assert_eq!(
        result.risk.calmar_unavailable_reason,
        Some(RatioNote::NoDrawdown)
    );
}

#[test]
fn drawdown_ratios_annualize_over_a_holdings_window_like_its_return() {
    let z = Decimal::ZERO;
    // The window opens six months before the account holds anything; the
    // holdings TWR still annualises over the whole window.
    let history = vec![
        dated("2025-01-01", z, z, z),
        dated("2025-07-01", dec!(1000), z, z),
        dated("2025-12-01", dec!(1200), z, z),
        dated("2026-01-02", dec!(1080), z, z),
    ];

    let result = holdings_measured(&history, Some("2025-01-01"));

    assert_ratios_divide_the_reported_annualized_return(&result);
}

#[test]
fn sharpe_and_sortino_say_values_are_missing_with_a_single_return() {
    let currency = Currency::parse("USD").unwrap();
    // Two closes a year apart: one return, a 10% fall. Neither deviation can
    // be taken from it, yet the value moved and lost.
    let prices = quotes(&[("2025-01-01", dec!(100)), ("2026-01-02", dec!(90))]);

    let result = measure_price_series("X", &currency, &prices, RiskFreeRate::Zero);

    assert!(result.risk.calmar_ratio.is_some());
    assert_eq!(
        ratio_reasons(&result.risk),
        [
            None,
            Some(RatioNote::IncompleteHistory),
            Some(RatioNote::IncompleteHistory),
        ]
    );
}
