//! Unit tests for the income service.

use super::*;
use crate::accounts::{Account, TrackingMode};
use crate::activities::{
    Activity, ActivityBulkMutationResult, ActivityRepositoryTrait, ActivitySearchResponse,
    ActivityUpdate, ActivityUpsert, BulkUpsertResult, ImportMapping, ImportTemplate, IncomeData,
    NewActivity, Sort,
};
use crate::constants::DISPLAY_DECIMAL_PRECISION;
use crate::fx::{ExchangeRate, FxService, FxServiceTrait};
use crate::limits::ContributionActivity;
use crate::lots::AssetLotView;
use crate::portfolio::holdings::{
    Holding, HoldingsScope, HoldingsServiceTrait, IncompleteHoldingsAccount,
};
use crate::portfolio::snapshot::{
    AccountStateSnapshot, Position, SnapshotRepositoryTrait, SnapshotService, SnapshotSource,
};
use crate::quotes::{AssetDividend, AssetDividends};
use crate::test_support::in_memory::{
    InMemoryAccountRepository, InMemoryActivityRepository, InMemoryFxRepository,
    InMemorySnapshotRepository,
};
use crate::utils::clock;
use crate::Result;
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

struct MockActivityRepository {
    // `IncomeData` isn't `Clone`; the service reads it once per summary.
    income: Mutex<Vec<IncomeData>>,
    first_activity_date: DateTime<Utc>,
    splits: Vec<Activity>,
}

#[async_trait::async_trait]
impl ActivityRepositoryTrait for MockActivityRepository {
    fn get_activity(&self, _activity_id: &str) -> Result<Activity> {
        unimplemented!("unused in income service tests")
    }

    fn get_activities(&self) -> Result<Vec<Activity>> {
        unimplemented!("unused in income service tests")
    }

    fn get_activities_by_account_id(&self, _account_id: &str) -> Result<Vec<Activity>> {
        unimplemented!("unused in income service tests")
    }

    fn get_activities_by_account_ids(&self, _account_ids: &[String]) -> Result<Vec<Activity>> {
        unimplemented!("unused in income service tests")
    }

    fn get_trading_activities(&self) -> Result<Vec<Activity>> {
        unimplemented!("unused in income service tests")
    }

    fn get_income_activities(&self) -> Result<Vec<Activity>> {
        unimplemented!("unused in income service tests")
    }

    fn get_contribution_activities(
        &self,
        _account_ids: &[String],
        _start_utc: DateTime<Utc>,
        _end_exclusive_utc: DateTime<Utc>,
    ) -> Result<Vec<ContributionActivity>> {
        unimplemented!("unused in income service tests")
    }

    fn search_activities(
        &self,
        _page: i64,
        _page_size: i64,
        _account_id_filter: Option<Vec<String>>,
        _activity_type_filter: Option<Vec<String>>,
        _asset_id_keyword: Option<String>,
        _sort: Option<Sort>,
        _needs_review_filter: Option<bool>,
        _date_from: Option<NaiveDate>,
        _date_to: Option<NaiveDate>,
        _instrument_type_filter: Option<Vec<String>>,
        _activity_id_filter: Option<Vec<String>>,
        _asset_id_filter: Option<Vec<String>>,
    ) -> Result<ActivitySearchResponse> {
        unimplemented!("unused in income service tests")
    }

    async fn create_activity(&self, _new_activity: NewActivity) -> Result<Activity> {
        unimplemented!("unused in income service tests")
    }

    async fn update_activity(&self, _activity_update: ActivityUpdate) -> Result<Activity> {
        unimplemented!("unused in income service tests")
    }

    async fn delete_activity(&self, _activity_id: String) -> Result<Activity> {
        unimplemented!("unused in income service tests")
    }

    async fn link_transfer_activities(
        &self,
        _activity_a_id: String,
        _activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        unimplemented!("unused in income service tests")
    }

    async fn unlink_transfer_activities(
        &self,
        _activity_a_id: String,
        _activity_b_id: String,
    ) -> Result<(Activity, Activity)> {
        unimplemented!("unused in income service tests")
    }

    async fn bulk_mutate_activities(
        &self,
        _creates: Vec<NewActivity>,
        _updates: Vec<ActivityUpdate>,
        _delete_ids: Vec<String>,
    ) -> Result<ActivityBulkMutationResult> {
        unimplemented!("unused in income service tests")
    }

    async fn create_activities(&self, _activities: Vec<NewActivity>) -> Result<usize> {
        unimplemented!("unused in income service tests")
    }

    fn get_first_activity_date(
        &self,
        _account_ids: Option<&[String]>,
    ) -> Result<Option<DateTime<Utc>>> {
        Ok(Some(self.first_activity_date))
    }

    fn get_import_mapping(
        &self,
        _account_id: &str,
        _context_kind: &str,
    ) -> Result<Option<ImportMapping>> {
        unimplemented!("unused in income service tests")
    }

    async fn save_import_mapping(&self, _mapping: &ImportMapping) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    async fn link_account_template(
        &self,
        _account_id: &str,
        _template_id: &str,
        _context_kind: &str,
    ) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    fn list_import_templates(&self) -> Result<Vec<ImportTemplate>> {
        unimplemented!("unused in income service tests")
    }

    fn get_import_template(&self, _template_id: &str) -> Result<Option<ImportTemplate>> {
        unimplemented!("unused in income service tests")
    }

    async fn save_import_template(&self, _template: &ImportTemplate) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    async fn delete_import_template(&self, _template_id: &str) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    fn get_broker_sync_profile(
        &self,
        _account_id: &str,
        _source_system: &str,
    ) -> Result<Option<ImportTemplate>> {
        unimplemented!("unused in income service tests")
    }

    async fn save_broker_sync_profile(&self, _template: &ImportTemplate) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    async fn link_broker_sync_profile(
        &self,
        _account_id: &str,
        _template_id: &str,
        _source_system: &str,
    ) -> Result<()> {
        unimplemented!("unused in income service tests")
    }

    fn get_income_activities_data(
        &self,
        _account_ids: Option<&[String]>,
    ) -> Result<Vec<IncomeData>> {
        Ok(std::mem::take(&mut *self.income.lock().unwrap()))
    }

    fn get_split_activities_by_asset_ids(&self, _asset_ids: &[String]) -> Result<Vec<Activity>> {
        Ok(self.splits.clone())
    }

    fn get_first_activity_date_overall(&self) -> Result<DateTime<Utc>> {
        Ok(self.first_activity_date)
    }

    fn get_activity_bounds_for_assets(
        &self,
        _asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        unimplemented!("unused in income service tests")
    }

    fn get_holdings_snapshot_bounds_for_assets(
        &self,
        _asset_ids: &[String],
    ) -> Result<HashMap<String, (Option<NaiveDate>, Option<NaiveDate>)>> {
        unimplemented!("unused in income service tests")
    }

    fn check_existing_duplicates(
        &self,
        _idempotency_keys: &[String],
    ) -> Result<HashMap<String, String>> {
        unimplemented!("unused in income service tests")
    }

    async fn bulk_upsert(&self, _activities: Vec<ActivityUpsert>) -> Result<BulkUpsertResult> {
        unimplemented!("unused in income service tests")
    }

    async fn reassign_asset(&self, _old_asset_id: &str, _new_asset_id: &str) -> Result<u32> {
        unimplemented!("unused in income service tests")
    }

    async fn get_activity_accounts_and_currencies_by_asset_id(
        &self,
        _asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>)> {
        unimplemented!("unused in income service tests")
    }
}

/// Income received at UTC midnight on `date` (YYYY-MM-DD).
fn income(
    date: &str,
    income_type: &str,
    asset_id: &str,
    currency: &str,
    amount: Decimal,
    account_id: &str,
) -> IncomeData {
    let day = NaiveDate::parse_from_str(date, "%Y-%m-%d").expect("a YYYY-MM-DD date");
    IncomeData {
        activity_date: day.and_time(NaiveTime::MIN).and_utc(),
        income_type: income_type.to_string(),
        asset_id: asset_id.to_string(),
        asset_kind: "INVESTMENT".to_string(),
        symbol: asset_id.to_string(),
        symbol_name: asset_id.to_string(),
        currency: currency.to_string(),
        amount,
        account_id: account_id.to_string(),
        account_name: account_id.to_string(),
    }
}

fn summary<'a>(summaries: &'a [IncomeSummary], period: &str) -> &'a IncomeSummary {
    summaries
        .iter()
        .find(|summary| summary.period == period)
        .expect("every period has a summary")
}

#[test]
fn income_growth_preserves_hundredth_percent_precision() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());
    let fx = Arc::new(FxService::new(Arc::new(InMemoryFxRepository::new(vec![]))));
    fx.initialize().unwrap();
    for (previous, current, percent) in [
        (dec!(100), dec!(112.34), dec!(12.34)),
        (dec!(100), dec!(87.66), dec!(-12.34)),
        (dec!(110), dec!(2500), dec!(2172.73)),
    ] {
        let service = IncomeService::new(
            fx.clone(),
            Arc::new(MockActivityRepository {
                income: Mutex::new(vec![
                    income("2025-03-15", "INTEREST", "CASH:USD", "USD", previous, "a"),
                    income("2026-03-15", "INTEREST", "CASH:USD", "USD", current, "a"),
                ]),
                first_activity_date: Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap(),
                splits: Vec::new(),
            }),
            Arc::new(RwLock::new("USD".into())),
        );
        let summaries = service.get_income_summary(None).unwrap();
        let ytd = summary(&summaries, "YTD");
        assert_eq!(ytd.total_income, current);
        assert_eq!(summary(&summaries, "LAST_YEAR").total_income, previous);
        assert_eq!(summary(&summaries, "ALL").total_income, previous + current);
        assert_eq!(
            (ytd.yoy_growth.expect("positive comparison") * dec!(100)).round_dp(2),
            percent
        );
    }
}

#[test]
fn growth_is_left_out_when_the_year_before_has_no_income() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());

    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx_service.initialize().unwrap();

    let service = IncomeService::new(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                income("2025-05-15", "DIVIDEND", "SAP", "USD", dec!(110), "acc"),
                income(
                    "2026-03-15",
                    "INTEREST",
                    "CASH:USD",
                    "USD",
                    dec!(2500),
                    "acc",
                ),
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2025, 5, 2, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
    );

    let summaries = service.get_income_summary(None).unwrap();

    // 2,500 this year against 110 last year.
    assert_eq!(
        summary(&summaries, "YTD").yoy_growth,
        Some((dec!(2500) - dec!(110)) / dec!(110))
    );
    // No income in 2024, so last year's growth would read as 0%.
    assert_eq!(summary(&summaries, "LAST_YEAR").yoy_growth, None);
    assert_eq!(summary(&summaries, "TWO_YEARS_AGO").yoy_growth, None);
    assert_eq!(summary(&summaries, "ALL").yoy_growth, None);
}

#[test]
fn income_without_an_exchange_rate_is_left_out_of_converted_totals() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());

    // EUR has a rate to the base currency; GBP, INR and JPY have none.
    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(vec![ExchangeRate {
        id: "EURUSD".to_string(),
        from_currency: "EUR".to_string(),
        to_currency: "USD".to_string(),
        rate: dec!(1.1),
        source: "MANUAL".to_string(),
        timestamp: Utc.with_ymd_and_hms(2026, 1, 2, 0, 0, 0).unwrap(),
    }])));
    fx_service.initialize().unwrap();

    let service = IncomeService::new(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                income("2024-09-15", "DIVIDEND", "VOD", "GBP", dec!(40), "acc-gbp"),
                income("2025-05-15", "DIVIDEND", "SAP", "EUR", dec!(100), "acc-eur"),
                income(
                    "2025-07-15",
                    "INTEREST",
                    "CASH:JPY",
                    "JPY",
                    dec!(50000),
                    "acc-jpy",
                ),
                income(
                    "2026-03-15",
                    "INTEREST",
                    "CASH:USD",
                    "USD",
                    dec!(2500),
                    "acc-usd",
                ),
                income(
                    "2026-04-15",
                    "INTEREST",
                    "CASH:INR",
                    "INR",
                    dec!(1234567.89),
                    "acc-inr",
                ),
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2024, 1, 15, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
    );

    let summaries = service.get_income_summary(None).unwrap();
    let currencies = |codes: &[&str]| -> BTreeSet<String> {
        codes.iter().map(|code| code.to_string()).collect()
    };

    let all = summary(&summaries, "ALL");
    assert_eq!(all.total_income, dec!(2610));
    // 30 months from January 2024 through June 2026.
    assert_eq!(
        all.monthly_average,
        (dec!(2610) / dec!(30)).round_dp(DISPLAY_DECIMAL_PRECISION)
    );
    assert_eq!(all.by_type.get("INTEREST"), Some(&dec!(2500)));
    assert_eq!(all.by_type.get("DIVIDEND"), Some(&dec!(110)));
    assert!(!all.by_month.contains_key("2026-04"));
    assert!(!all.by_asset.contains_key("CASH:INR"));
    assert!(!all.by_account.contains_key("acc-inr"));
    // Each currency's own total still includes it.
    assert_eq!(all.by_currency.get("GBP"), Some(&dec!(40)));
    assert_eq!(all.by_currency.get("INR"), Some(&dec!(1234567.89)));
    assert_eq!(all.by_currency.get("JPY"), Some(&dec!(50000)));
    assert_eq!(all.by_currency.get("USD"), Some(&dec!(2500)));
    assert_eq!(all.by_currency.get("EUR"), Some(&dec!(100)));
    // The converted per-currency totals leave it out too.
    assert_eq!(
        all.by_currency_base,
        HashMap::from([
            ("EUR".to_string(), dec!(110)),
            ("USD".to_string(), dec!(2500)),
        ])
    );
    assert_eq!(
        all.unconverted_currencies,
        currencies(&["GBP", "INR", "JPY"])
    );

    // Each period is compared with the year before, so it also names the
    // currencies left out anywhere in that year, and no earlier.
    let ytd = summary(&summaries, "YTD");
    assert_eq!(ytd.total_income, dec!(2500));
    assert_eq!(ytd.unconverted_currencies, currencies(&["INR", "JPY"]));

    let last_year = summary(&summaries, "LAST_YEAR");
    assert_eq!(last_year.total_income, dec!(110));
    assert_eq!(
        last_year.unconverted_currencies,
        currencies(&["GBP", "JPY"])
    );
    // 2024's only income, in GBP, was left out: nothing to compare with.
    assert_eq!(last_year.yoy_growth, None);

    let two_years_ago = summary(&summaries, "TWO_YEARS_AGO");
    assert_eq!(two_years_ago.total_income, dec!(0));
    assert_eq!(two_years_ago.unconverted_currencies, currencies(&["GBP"]));
}

#[test]
fn income_converts_at_the_rate_on_the_day_it_was_received() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());

    let eur_usd = |year: i32, month: u32, day: u32, rate: Decimal| ExchangeRate {
        id: format!("EURUSD-{year}-{month}-{day}"),
        from_currency: "EUR".to_string(),
        to_currency: "USD".to_string(),
        rate,
        source: "MANUAL".to_string(),
        timestamp: Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).unwrap(),
    };
    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(vec![
        eur_usd(2025, 5, 2, dec!(1.05)),
        eur_usd(2025, 5, 3, dec!(1.06)),
        eur_usd(2025, 5, 4, dec!(1.08)),
        eur_usd(2026, 6, 1, dec!(1.17)),
    ])));
    fx_service.initialize().unwrap();

    let service = IncomeService::new_with_timezone(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                income("2025-05-02", "DIVIDEND", "SAP", "EUR", dec!(100), "acc-eur"),
                // 20:00 UTC on 3 May is already 4 May in Tokyo.
                IncomeData {
                    activity_date: Utc.with_ymd_and_hms(2025, 5, 3, 20, 0, 0).unwrap(),
                    ..income(
                        "2025-05-03",
                        "DIVIDEND",
                        "ASML",
                        "EUR",
                        dec!(100),
                        "acc-eur",
                    )
                },
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2025, 5, 2, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
        Arc::new(RwLock::new("Asia/Tokyo".to_string())),
    );

    let summaries = service.get_income_summary(None).unwrap();

    // Today's rate (1.17) would make each $117. The holdings income column
    // converts on the activity's day in the user's timezone; so does this.
    for period in ["ALL", "LAST_YEAR"] {
        let summary = summary(&summaries, period);
        assert_eq!(summary.by_asset["SAP"].income, dec!(105));
        assert_eq!(summary.by_asset["ASML"].income, dec!(108));
        assert_eq!(summary.total_income, dec!(213));
        assert_eq!(summary.by_month.get("2025-05"), Some(&dec!(213)));
    }
}

#[test]
fn income_counts_toward_its_month_in_the_users_timezone() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());

    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx_service.initialize().unwrap();

    let service = IncomeService::new_with_timezone(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                // 08:30 on 1 January 2026 in Tokyo is still 2025 in UTC.
                IncomeData {
                    activity_date: Utc.with_ymd_and_hms(2025, 12, 31, 23, 30, 0).unwrap(),
                    ..income("2025-12-31", "DIVIDEND", "SAP", "USD", dec!(100), "acc-usd")
                },
                // 08:30 on 1 March 2026 in Tokyo.
                IncomeData {
                    activity_date: Utc.with_ymd_and_hms(2026, 2, 28, 23, 30, 0).unwrap(),
                    ..income(
                        "2026-02-28",
                        "DIVIDEND",
                        "ASML",
                        "USD",
                        dec!(100),
                        "acc-usd",
                    )
                },
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2025, 12, 31, 23, 30, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
        Arc::new(RwLock::new("Asia/Tokyo".to_string())),
    );

    let summaries = service.get_income_summary(None).unwrap();

    // The activity list shows these on 1 January and 1 March, so the income
    // page counts them there too.
    let months = |by_month: &HashMap<String, Decimal>| {
        let mut months: Vec<_> = by_month
            .iter()
            .map(|(month, income)| (month.clone(), *income))
            .collect();
        months.sort();
        months
    };
    let expected = vec![
        ("2026-01".to_string(), dec!(100)),
        ("2026-03".to_string(), dec!(100)),
    ];
    for period in ["ALL", "YTD"] {
        let summary = summary(&summaries, period);
        assert_eq!(summary.total_income, dec!(200));
        assert_eq!(months(&summary.by_month), expected);
        assert_eq!(months(&summary.by_account["acc-usd"].by_month), expected);
    }
    // Six months from January through June 2026, not seven from December 2025.
    assert_eq!(
        summary(&summaries, "ALL").monthly_average,
        (dec!(200) / dec!(6)).round_dp(DISPLAY_DECIMAL_PRECISION)
    );

    let last_year = summary(&summaries, "LAST_YEAR");
    assert_eq!(last_year.total_income, dec!(0));
    assert!(last_year.by_month.is_empty());
}

#[test]
fn every_period_averages_over_its_months_since_the_first_activity() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 10, 17, 12, 0, 0).unwrap());
    let fx_service = Arc::new(FxService::new(Arc::new(InMemoryFxRepository::new(
        Vec::new(),
    ))));
    fx_service.initialize().unwrap();
    let averages = |first_activity: &str, income_dates: &[&str]| {
        let first_activity = NaiveDate::parse_from_str(first_activity, "%Y-%m-%d")
            .expect("a YYYY-MM-DD date")
            .and_time(NaiveTime::MIN)
            .and_utc();
        let service = IncomeService::new(
            fx_service.clone(),
            Arc::new(MockActivityRepository {
                income: Mutex::new(
                    income_dates
                        .iter()
                        .map(|date| income(date, "INTEREST", "CASH:USD", "USD", dec!(120), "acc"))
                        .collect(),
                ),
                first_activity_date: first_activity,
                splits: Vec::new(),
            }),
            Arc::new(RwLock::new("USD".to_string())),
        );
        let summaries = service.get_income_summary(None).unwrap();
        ["ALL", "YTD", "LAST_YEAR", "TWO_YEARS_AGO"]
            .map(|period| summary(&summaries, period).monthly_average)
    };
    let average =
        |total: Decimal, months: Decimal| (total / months).round_dp(DISPLAY_DECIMAL_PRECISION);

    // First activity on 1 March 2026: All Time and Year to Date both count
    // the eight months from March through October.
    assert_eq!(
        averages("2026-03-01", &["2026-06-15"]),
        [dec!(15), dec!(15), dec!(0), dec!(0)]
    );
    // First activity this month: one month, not none.
    assert_eq!(
        averages("2026-10-01", &["2026-10-15"]),
        [dec!(120), dec!(120), dec!(0), dec!(0)]
    );
    // Income dated after today counts nowhere yet, later this month included.
    for first_activity in ["2026-10-25", "2026-11-01", "2027-01-01"] {
        assert_eq!(
            averages(first_activity, &[first_activity]),
            [dec!(0), dec!(0), dec!(0), dec!(0)]
        );
    }
    // First activity in May 2025: last year counts May through December and
    // this year the ten months so far.
    assert_eq!(
        averages("2025-05-02", &["2025-06-15", "2026-06-15"]),
        [average(dec!(240), dec!(18)), dec!(12), dec!(15), dec!(0)]
    );
    // First activity in March 2024: the year before last counts March through
    // December, last year all twelve months.
    assert_eq!(
        averages("2024-03-01", &["2024-06-15", "2025-06-15", "2026-06-15"]),
        [average(dec!(360), dec!(32)), dec!(12), dec!(10), dec!(12)]
    );
}

#[test]
fn asset_income_keeps_a_dividend_subtotal() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());

    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx_service.initialize().unwrap();

    let service = IncomeService::new(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                income("2026-02-15", "DIVIDEND", "SAP", "USD", dec!(100), "acc"),
                income("2026-03-15", "OTHER_INCOME", "SAP", "USD", dec!(5), "acc"),
                income("2026-04-15", "DIVIDEND", "SAP", "USD", dec!(20), "acc"),
                income(
                    "2026-03-15",
                    "INTEREST",
                    "CASH:USD",
                    "USD",
                    dec!(2500),
                    "acc",
                ),
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2026, 1, 2, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
    );

    let summaries = service.get_income_summary(None).unwrap();
    let all = summary(&summaries, "ALL");

    let sap = all.by_asset.get("SAP").expect("SAP paid income");
    assert_eq!(sap.income, dec!(125));
    assert_eq!(sap.dividend_income, dec!(120));
    let cash = all.by_asset.get("CASH:USD").expect("cash paid interest");
    assert_eq!(cash.income, dec!(2500));
    assert_eq!(cash.dividend_income, Decimal::ZERO);
}

/// Summaries at `now` in `timezone` for USD income received at each instant.
fn summaries_at(now: &str, timezone: &str, payments: &[(&str, Decimal)]) -> Vec<IncomeSummary> {
    let instant = |value: &str| value.parse::<DateTime<Utc>>().expect("an RFC 3339 instant");
    let _clock = clock::freeze(instant(now));
    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx_service.initialize().unwrap();

    IncomeService::new_with_timezone(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(
                payments
                    .iter()
                    .map(|(received, amount)| IncomeData {
                        activity_date: instant(received),
                        ..income("2024-01-01", "DIVIDEND", "SAP", "USD", *amount, "acc")
                    })
                    .collect(),
            ),
            first_activity_date: Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
        Arc::new(RwLock::new(timezone.to_string())),
    )
    .get_income_summary(None)
    .unwrap()
}

fn ytd_growth(now: &str, timezone: &str, payments: &[(&str, Decimal)]) -> Option<Decimal> {
    summary(&summaries_at(now, timezone, payments), "YTD").yoy_growth
}

#[test]
fn steady_income_shows_no_year_to_date_growth_at_any_time_of_year() {
    // 50 a month in 2024, then 100 a month.
    let monthly = |year: i32, months: u32, amount: Decimal| {
        (1..=months).map(move |month| (format!("{year}-{month:02}-10T00:00:00Z"), amount))
    };
    for (now, months) in [
        ("2026-01-15T12:00:00Z", 1),
        ("2026-06-15T12:00:00Z", 6),
        ("2026-12-31T12:00:00Z", 12),
    ] {
        let payments: Vec<_> = monthly(2024, 12, dec!(50))
            .chain(monthly(2025, 12, dec!(100)))
            .chain(monthly(2026, months, dec!(100)))
            .collect();
        let payments: Vec<_> = payments
            .iter()
            .map(|(received, amount)| (received.as_str(), *amount))
            .collect();
        let summaries = summaries_at(now, "", &payments);

        assert_eq!(
            summary(&summaries, "YTD").yoy_growth,
            Some(dec!(0)),
            "{now}"
        );
        // Last Year still covers its whole year: 1,200 against 600.
        let last_year = summary(&summaries, "LAST_YEAR");
        assert_eq!(last_year.total_income, dec!(1200));
        assert_eq!(last_year.monthly_average, dec!(100));
        assert_eq!(last_year.yoy_growth, Some(dec!(1)));
    }
}

#[test]
fn year_to_date_growth_counts_last_year_through_the_same_day() {
    // 300 this year against 100 in March last year, plus 100 more if that
    // was received by 15 June.
    for (received, growth) in [
        ("2025-06-14T00:00:00Z", dec!(0.5)),
        ("2025-06-15T00:00:00Z", dec!(0.5)),
        ("2025-06-16T00:00:00Z", dec!(2)),
        ("2025-07-01T00:00:00Z", dec!(2)),
    ] {
        let payments = [
            ("2025-03-20T00:00:00Z", dec!(100)),
            (received, dec!(100)),
            ("2026-03-20T00:00:00Z", dec!(300)),
        ];
        assert_eq!(
            ytd_growth("2026-06-15T12:00:00Z", "", &payments),
            Some(growth),
            "{received}"
        );
    }
}

#[test]
fn year_to_date_growth_handles_29_february() {
    // On 29 February 2028, last year counts through 28 February.
    let from_leap_year = [
        ("2027-02-28T00:00:00Z", dec!(100)),
        ("2027-03-01T00:00:00Z", dec!(100)),
        ("2028-02-29T00:00:00Z", dec!(200)),
    ];
    assert_eq!(
        ytd_growth("2028-02-29T12:00:00Z", "", &from_leap_year),
        Some(dec!(1))
    );

    // In 2029, income from 29 February 2028 counts from 1 March.
    let after_leap_year = [
        ("2028-02-28T00:00:00Z", dec!(100)),
        ("2028-02-29T00:00:00Z", dec!(100)),
        ("2029-02-28T00:00:00Z", dec!(200)),
    ];
    assert_eq!(
        ytd_growth("2029-02-28T12:00:00Z", "", &after_leap_year),
        Some(dec!(1))
    );
    assert_eq!(
        ytd_growth("2029-03-01T12:00:00Z", "", &after_leap_year),
        Some(dec!(0))
    );
}

#[test]
fn year_to_date_growth_is_left_out_until_last_years_first_income() {
    // A yearly dividend paid on 20 November, and a one-off this March.
    let payments = [
        ("2025-11-20T00:00:00Z", dec!(1000)),
        ("2026-03-20T00:00:00Z", dec!(100)),
    ];
    assert_eq!(ytd_growth("2026-06-15T12:00:00Z", "", &payments), None);
    assert_eq!(
        ytd_growth("2026-11-20T12:00:00Z", "", &payments),
        Some(dec!(-0.9))
    );
}

#[test]
fn year_to_date_growth_uses_the_users_day() {
    // 05:00 on 16 June 2026 in Tokyo is still 15 June in UTC.
    let mid_year = [
        // 16 and 17 June 2025 in Tokyo.
        ("2025-06-15T20:00:00Z", dec!(100)),
        ("2025-06-16T20:00:00Z", dec!(100)),
        ("2026-03-20T00:00:00Z", dec!(200)),
    ];
    assert_eq!(
        ytd_growth("2026-06-15T20:00:00Z", "Asia/Tokyo", &mid_year),
        Some(dec!(1))
    );

    // 08:30 on 1 January 2026 in Tokyo is still 2025 in UTC.
    let new_year = [
        // 1 and 2 January 2025 in Tokyo.
        ("2024-12-31T23:30:00Z", dec!(100)),
        ("2025-01-01T23:30:00Z", dec!(100)),
        ("2025-12-31T23:30:00Z", dec!(200)),
    ];
    assert_eq!(
        ytd_growth("2025-12-31T23:30:00Z", "Asia/Tokyo", &new_year),
        Some(dec!(1))
    );
}

#[test]
fn income_dated_after_today_is_left_out_of_every_period() {
    // 100 in March of both years, with December's income and next year's
    // already entered in June.
    let payments = [
        ("2025-03-20T00:00:00Z", dec!(100)),
        ("2025-12-20T00:00:00Z", dec!(100)),
        ("2026-03-20T00:00:00Z", dec!(100)),
        ("2026-12-20T00:00:00Z", dec!(300)),
        ("2027-01-10T00:00:00Z", dec!(500)),
    ];
    let summaries = summaries_at("2026-06-15T12:00:00Z", "", &payments);

    let ytd = summary(&summaries, "YTD");
    assert_eq!(ytd.total_income, dec!(100));
    assert_eq!(ytd.monthly_average, dec!(16.67));
    assert_eq!(ytd.yoy_growth, Some(dec!(0)));
    assert_eq!(
        ytd.by_month,
        HashMap::from([("2026-03".to_string(), dec!(100))])
    );

    let all = summary(&summaries, "ALL");
    assert_eq!(all.total_income, dec!(300));
    assert_eq!(all.monthly_average, dec!(10));
    assert_eq!(all.by_month.len(), 3);
    assert_eq!(all.by_type["DIVIDEND"], dec!(300));
    assert_eq!(all.by_asset["SAP"].income, dec!(300));
    assert_eq!(all.by_currency["USD"], dec!(300));
    assert_eq!(all.by_account["acc"].total, dec!(300));

    // Last year's own December income is in the past, so it still counts.
    assert_eq!(summary(&summaries, "LAST_YEAR").total_income, dec!(200));
}

#[test]
fn income_counts_from_its_day_in_the_users_timezone() {
    // 20:00 UTC on 15 June 2026 is 16 June in Tokyo.
    let payment = [("2026-06-15T20:00:00Z", dec!(100))];
    let total = |now: &str| {
        let summaries = summaries_at(now, "Asia/Tokyo", &payment);
        ["ALL", "YTD"].map(|period| summary(&summaries, period).total_income)
    };
    // 23:59 on 15 June in Tokyo, then midnight.
    assert_eq!(total("2026-06-15T14:59:00Z"), [dec!(0), dec!(0)]);
    // From midnight it counts for the whole day, even before its time of day.
    assert_eq!(total("2026-06-15T15:00:00Z"), [dec!(100), dec!(100)]);
}

#[test]
fn income_dated_after_today_does_not_report_a_missing_exchange_rate() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 6, 15, 12, 0, 0).unwrap());
    let fx_service = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx_service.initialize().unwrap();
    let summaries = IncomeService::new(
        Arc::new(fx_service),
        Arc::new(MockActivityRepository {
            income: Mutex::new(vec![
                income("2026-03-15", "DIVIDEND", "SAP", "USD", dec!(100), "acc"),
                income("2026-12-15", "DIVIDEND", "VOD", "GBP", dec!(40), "acc"),
            ]),
            first_activity_date: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
            splits: Vec::new(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
    )
    .get_income_summary(None)
    .unwrap();

    for period in ["ALL", "YTD"] {
        let summary = summary(&summaries, period);
        assert!(summary.unconverted_currencies.is_empty(), "{period}");
        assert!(!summary.by_currency.contains_key("GBP"), "{period}");
    }
}

/// Holds 100 units of `X` worth 1,000 in each account but the `sold` ones, and
/// has none of the `withheld` ones yet.
struct HoldsX;

#[async_trait::async_trait]
impl HoldingsServiceTrait for HoldsX {
    async fn get_holdings_scope(
        &self,
        account_ids: &[String],
        _base_currency: &str,
        _scope_id: &str,
        _include_closed: bool,
    ) -> Result<HoldingsScope> {
        let accounts = Decimal::from(
            account_ids
                .iter()
                .filter(|id| !["sold", "withheld"].contains(&id.as_str()))
                .count(),
        );
        let holding = serde_json::from_value(serde_json::json!({
            "id": "X",
            "accountId": "",
            "holdingType": "security",
            "instrument": {
                "id": "X", "symbol": "X", "currency": "USD", "pricingMode": "MANUAL"
            },
            "quantity": dec!(100) * accounts,
            "contractMultiplier": 1,
            "localCurrency": "USD",
            "baseCurrency": "USD",
            "marketValue": { "local": dec!(1000) * accounts, "base": dec!(1000) * accounts },
            "weight": 1,
            "asOfDate": "2026-12-15",
        }))
        .expect("a holding");
        Ok(HoldingsScope {
            holdings: vec![holding],
            incomplete_accounts: account_ids
                .iter()
                .filter(|id| *id == "withheld")
                .map(|id| IncompleteHoldingsAccount {
                    account_id: id.clone(),
                    status: "unavailable",
                    reason_code: "",
                })
                .collect(),
        })
    }

    async fn get_holdings(&self, _: &str, _: &str) -> Result<Vec<Holding>> {
        unimplemented!("unused in income service tests")
    }

    async fn get_asset_lot_view(&self, _: &str, _: bool) -> Result<Vec<AssetLotView>> {
        unimplemented!("unused in income service tests")
    }

    async fn get_holdings_for_accounts(
        &self,
        _: &[String],
        _: &str,
        _: &str,
    ) -> Result<Vec<Holding>> {
        unimplemented!("unused in income service tests")
    }

    async fn get_holding(&self, _: &str, _: &str, _: &str) -> Result<Option<Holding>> {
        unimplemented!("unused in income service tests")
    }

    async fn holdings_from_snapshot(
        &self,
        _: &AccountStateSnapshot,
        _: &str,
    ) -> Result<Vec<Holding>> {
        unimplemented!("unused in income service tests")
    }
}

/// The report on 2026-12-15 for `accounts`, each paid a dividend of 40 in
/// March 2026 and holding 100 units of `X` after a 10:1 split in June, except
/// `sold`, whose 10 units left in May.
async fn report_after_splits(accounts: &[&str], splits: &[(&str, &str)]) -> IncomeReport {
    report_with_dividends(accounts, splits, Vec::new()).await
}

/// The same, with what a provider knows of the dividends of `X`.
async fn report_with_dividends(
    accounts: &[&str],
    splits: &[(&str, &str)],
    dividends: Vec<AssetDividend>,
) -> IncomeReport {
    let snapshot = |account: &str, date: &str, units: Decimal, source: SnapshotSource| {
        let position = Position {
            asset_id: "X".to_string(),
            quantity: units,
            ..Default::default()
        };
        AccountStateSnapshot {
            account_id: account.to_string(),
            snapshot_date: date.parse().unwrap(),
            positions: HashMap::from([("X".to_string(), position)]),
            source,
            ..Default::default()
        }
    };
    let (calculated, manual) = (SnapshotSource::Calculated, SnapshotSource::ManualEntry);
    let snapshots = InMemorySnapshotRepository::new(HashSet::new());
    snapshots
        .save_snapshots(&[
            snapshot("a", "2025-01-02", dec!(10), calculated),
            snapshot("a", "2026-06-10", dec!(100), calculated),
            snapshot("b", "2025-01-02", dec!(10), calculated),
            snapshot("b", "2026-06-13", dec!(100), calculated),
            snapshot("sold", "2025-01-02", dec!(10), calculated),
            snapshot("sold", "2026-05-01", dec!(0), calculated),
            snapshot("already-split", "2025-01-02", dec!(100), calculated),
            snapshot("withheld", "2025-01-02", dec!(100), calculated),
            snapshot("holdings", "2025-01-02", dec!(10), manual),
            snapshot("holdings", "2026-06-20", dec!(100), manual),
        ])
        .await
        .unwrap();
    let account = |id: &str, tracking_mode: TrackingMode| Account {
        id: id.to_string(),
        tracking_mode,
        ..Default::default()
    };
    let timezone = Arc::new(RwLock::new("UTC".to_string()));
    let snapshot_service = SnapshotService::new(
        timezone.clone(),
        Arc::new(InMemoryAccountRepository::new(vec![
            account("a", TrackingMode::Transactions),
            account("b", TrackingMode::Transactions),
            account("sold", TrackingMode::Transactions),
            account("already-split", TrackingMode::Transactions),
            account("withheld", TrackingMode::Transactions),
            account("holdings", TrackingMode::Holdings),
        ])),
        Arc::new(snapshots),
        Arc::new(InMemoryActivityRepository::new(Vec::new(), HashSet::new())),
    );
    let split = |(account, date): &(&str, &str)| -> Activity {
        serde_json::from_value(serde_json::json!({
            "id": format!("split-{account}"),
            "accountId": account,
            "assetId": "X",
            "activityType": "SPLIT",
            "status": "POSTED",
            "activityDate": format!("{date}T12:00:00Z"),
            "amount": "10",
            "currency": "USD",
            "createdAt": "2026-06-20T12:00:00Z",
            "updatedAt": "2026-06-20T12:00:00Z",
        }))
        .expect("an activity")
    };
    let fx = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx.initialize().unwrap();
    let mut quotes = crate::test_support::in_memory::InMemoryQuoteService::new(vec![], vec![]);
    quotes.dividends.push(AssetDividends {
        asset_id: "X".to_string(),
        dividends,
        fetched_at: Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap(),
        refresh_at: Utc.with_ymd_and_hms(2026, 12, 21, 0, 0, 0).unwrap(),
    });
    let ids: Vec<String> = accounts.iter().map(|id| id.to_string()).collect();

    IncomeService::new_with_timezone(
        Arc::new(fx),
        Arc::new(MockActivityRepository {
            income: Mutex::new(
                accounts
                    .iter()
                    .map(|id| income("2026-03-16", "DIVIDEND", "X", "USD", dec!(40), id))
                    .collect(),
            ),
            first_activity_date: Utc.with_ymd_and_hms(2025, 1, 1, 0, 0, 0).unwrap(),
            splits: splits.iter().map(split).collect(),
        }),
        Arc::new(RwLock::new("USD".to_string())),
        timezone,
    )
    .with_portfolio_services(
        Arc::new(HoldsX),
        Arc::new(snapshot_service),
        Arc::new(quotes),
    )
    .get_income_report(&ids, None, None)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_split_counts_only_in_the_accounts_it_applies_to() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap());
    let both = [("a", "2026-06-10"), ("b", "2026-06-13")];
    for (accounts, splits, expected) in [
        // Each records the split itself, not on the same day.
        (&["a"][..], &both[..], dec!(40)),
        (&["a", "b"], &both, dec!(80)),
        // Entered after the split, so it records none.
        (&["already-split"], &both, dec!(40)),
        // Follows the split another account records.
        (&["holdings"], &both[..1], dec!(40)),
        (&["a", "already-split", "holdings"], &both[..1], dec!(120)),
    ] {
        let report = report_after_splits(accounts, splits).await;
        assert_eq!(report.received, expected, "{accounts:?}");
        assert_eq!(report.next_year, Some(expected), "{accounts:?}");
        assert_eq!(report.yield_on_value, Some(dec!(0.04)), "{accounts:?}");
    }

    // Its units left before the split, so it has none to record. Both were paid
    // 80 on what are 200 units now, of which 100 are left.
    let report = report_after_splits(&["a", "sold"], &both[..1]).await;
    assert_eq!(report.received, dec!(80));
    assert_eq!(report.next_year, Some(dec!(40)));
}

#[tokio::test]
async fn an_account_left_out_of_the_holdings_is_left_out_of_the_estimate() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap());
    let dividend = AssetDividend {
        ex_date: "2026-03-02".parse().unwrap(),
        payment_date: None,
        amount: Some(dec!(0.4)),
        currency: "USD".to_string(),
    };
    for dividends in [vec![dividend], Vec::new()] {
        let accounts = ["already-split", "withheld"];
        let report = report_with_dividends(&accounts, &[], dividends).await;
        // What it was paid still counts.
        assert_eq!(report.received, dec!(80));
        assert_eq!(report.next_year, Some(dec!(40)));
        assert_eq!(report.yield_on_value, Some(dec!(0.04)));
    }
}

#[tokio::test]
async fn interest_paid_once_a_year_is_compared_with_the_cash_of_that_year() {
    let _clock = clock::freeze(Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap());
    let snapshot = |date: &str, cash: Decimal| AccountStateSnapshot {
        account_id: "a".to_string(),
        snapshot_date: date.parse().unwrap(),
        cash_balances: HashMap::from([("USD".to_string(), cash)]),
        ..Default::default()
    };
    let snapshots = InMemorySnapshotRepository::new(HashSet::new());
    snapshots
        .save_snapshots(&[
            snapshot("2024-01-02", dec!(10000)),
            snapshot("2025-07-01", dec!(50000)),
        ])
        .await
        .unwrap();
    let snapshots = SnapshotService::new(
        Arc::new(RwLock::new("UTC".to_string())),
        Arc::new(InMemoryAccountRepository::new(vec![Account {
            id: "a".to_string(),
            tracking_mode: TrackingMode::Transactions,
            ..Default::default()
        }])),
        Arc::new(snapshots),
        Arc::new(InMemoryActivityRepository::new(Vec::new(), HashSet::new())),
    );
    let interest = |date: &str, amount: Decimal| IncomeData {
        asset_kind: "CASH".to_string(),
        ..income(date, "INTEREST", "CASH:USD", "USD", amount, "a")
    };
    let activities = MockActivityRepository {
        income: Mutex::new(vec![
            interest("2025-01-01", dec!(400)),
            // 4% on 10000 for the first half of the year, then on 50000.
            interest("2026-01-01", dec!(1206.58)),
        ]),
        first_activity_date: Utc.with_ymd_and_hms(2024, 1, 2, 0, 0, 0).unwrap(),
        splits: Vec::new(),
    };
    let fx = FxService::new(Arc::new(InMemoryFxRepository::new(Vec::new())));
    fx.initialize().unwrap();
    let quotes = crate::test_support::in_memory::InMemoryQuoteService::new(vec![], vec![]);
    let report = IncomeService::new(
        Arc::new(fx),
        Arc::new(activities),
        Arc::new(RwLock::new("USD".to_string())),
    )
    .with_portfolio_services(Arc::new(HoldsX), Arc::new(snapshots), Arc::new(quotes))
    .get_income_report(&["a".to_string()], None, None)
    .await
    .unwrap();
    assert_eq!(report.next_year.unwrap().round(), dec!(2000));
}
