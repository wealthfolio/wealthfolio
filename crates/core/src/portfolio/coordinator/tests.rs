//! Coordinator over the in-memory doubles: marker-driven refolds and
//! revalues, windowed persistence, and parity with the kernel goldens.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, RwLock};

use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::Deserialize;

use super::*;
use crate::accounts::AccountRepositoryTrait;
use crate::activities::{Activity, ActivityRepositoryTrait};
use crate::assets::AssetRepositoryTrait;
use crate::fx::{FxRepositoryTrait, FxService};
use crate::lots::LotRepositoryTrait;
use crate::portfolio::projection::{ActivityIssueKind, GENESIS};
use crate::portfolio::snapshot::{
    AccountStateSnapshot, SnapshotRepositoryTrait, SnapshotService, SnapshotServiceTrait,
    SnapshotSource,
};
use crate::portfolio::valuation::ValuationRepositoryTrait;
use crate::quotes::{Quote, QuoteServiceTrait};
use crate::test_support::in_memory::*;
use crate::test_support::scenario::{as_of_instant, load_all_scenarios, Scenario, ScenarioFacts};

mod currency_transition;
mod health;

struct Harness {
    coordinator: PortfolioCoordinator,
    account_repo: Arc<InMemoryAccountRepository>,
    activity_repo: Arc<InMemoryActivityRepository>,
    quote_service: Arc<InMemoryQuoteService>,
    fx_repo: Arc<InMemoryFxRepository>,
    valuation_repo: Arc<dyn ValuationRepositoryTrait>,
    snapshot_repo: Arc<dyn SnapshotRepositoryTrait>,
    lot_repo: Arc<dyn LotRepositoryTrait>,
    projections: Arc<dyn ProjectionStoreTrait>,
    store: Arc<InMemoryProjectionStore>,
    sources: FactSources,
    base_currency: Arc<RwLock<String>>,
    timezone: Arc<RwLock<String>>,
    _clock: crate::utils::clock::FrozenClock,
}

fn scenario(id: &str) -> Scenario {
    load_all_scenarios()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("scenario {id} not found"))
}

/// Short fixtures: two-day windows exercise every window boundary.
async fn harness(facts: ScenarioFacts) -> Harness {
    harness_with(facts, WindowCadence::Days(2)).await
}

async fn harness_with(facts: ScenarioFacts, cadence: WindowCadence) -> Harness {
    let clock = crate::utils::clock::freeze(as_of_instant(facts.as_of, &facts.timezone));
    let base_currency = Arc::new(RwLock::new(facts.base_currency.clone()));
    let timezone = Arc::new(RwLock::new(facts.timezone.clone()));
    let archived: HashSet<String> = facts
        .accounts
        .iter()
        .filter(|a| a.is_archived)
        .map(|a| a.id.clone())
        .collect();
    let activity_ids: HashSet<String> = facts.activities.iter().map(|a| a.id.clone()).collect();
    let asset_ids: HashSet<String> = facts.assets.iter().map(|a| a.id.clone()).collect();

    let account_repo = Arc::new(InMemoryAccountRepository::new(facts.accounts.clone()));
    let account_repo_dyn: Arc<dyn AccountRepositoryTrait> = account_repo.clone();
    let asset_repo: Arc<dyn AssetRepositoryTrait> =
        Arc::new(InMemoryAssetRepository::new(facts.assets.clone()));
    let activity_repo = Arc::new(InMemoryActivityRepository::new(
        facts.activities.clone(),
        archived.clone(),
    ));
    let activity_repo_dyn: Arc<dyn ActivityRepositoryTrait> = activity_repo.clone();
    let snapshot_repo: Arc<dyn SnapshotRepositoryTrait> =
        Arc::new(InMemorySnapshotRepository::new(archived));
    let valuation_repo: Arc<dyn ValuationRepositoryTrait> =
        Arc::new(InMemoryValuationRepository::default());
    let lot_repo: Arc<dyn LotRepositoryTrait> =
        Arc::new(InMemoryLotRepository::new(activity_ids, asset_ids));
    let quote_service = Arc::new(InMemoryQuoteService::new(
        facts.quotes.clone(),
        facts.assets.clone(),
    ));
    let quote_service_dyn: Arc<dyn QuoteServiceTrait> = quote_service.clone();
    let fx_repo = Arc::new(InMemoryFxRepository::new(facts.fx_rates.clone()));
    let fx_repo_dyn: Arc<dyn FxRepositoryTrait> = fx_repo.clone();
    let fx_service = Arc::new(FxService::new(fx_repo.clone()));
    fx_service.initialize().expect("fx converter initializes");
    let snapshot_service = Arc::new(SnapshotService::new(
        timezone.clone(),
        account_repo_dyn.clone(),
        snapshot_repo.clone(),
        activity_repo_dyn.clone(),
    ));
    let store = Arc::new(InMemoryProjectionStore::new(
        snapshot_repo.clone(),
        lot_repo.clone(),
        valuation_repo.clone(),
    ));
    let projections: Arc<dyn ProjectionStoreTrait> = store.clone();
    let sources = FactSources {
        accounts: account_repo_dyn,
        activities: activity_repo_dyn,
        assets: asset_repo,
        quotes: quote_service_dyn,
        fx_rates: fx_repo_dyn,
        snapshots: snapshot_repo.clone(),
        projections: projections.clone(),
    };
    let coordinator = PortfolioCoordinator::new(CoordinatorDeps {
        base_currency: base_currency.clone(),
        timezone: timezone.clone(),
        sources: sources.clone(),
        fx_service,
        snapshot_service,
        projections: projections.clone(),
        lots: lot_repo.clone(),
        window_cadence: cadence,
    });
    snapshot_repo
        .save_snapshots(&facts.observed_snapshots)
        .await
        .expect("observed snapshots seeded");
    Harness {
        coordinator,
        account_repo,
        activity_repo,
        quote_service,
        fx_repo,
        valuation_repo,
        snapshot_repo,
        lot_repo,
        projections,
        store,
        sources,
        base_currency,
        timezone,
        _clock: clock,
    }
}

impl Harness {
    /// Applies activity changes to the doubles and records what the SQLite
    /// triggers would: each changed row's account from the day before its
    /// UTC date, its transfer partners from theirs, and a split's asset.
    /// `before` holds the rows as they were (updates and deletions mark their
    /// old date too).
    fn change_activities(
        &self,
        added: Vec<Activity>,
        updated: Vec<Activity>,
        removed: &[String],
        before: &[Activity],
    ) {
        let mut changed: Vec<Activity> = added.iter().chain(&updated).cloned().collect();
        changed.extend(
            before
                .iter()
                .filter(|a| removed.contains(&a.id) || updated.iter().any(|u| u.id == a.id))
                .cloned(),
        );
        self.activity_repo.apply(added, updated, removed);
        let mut all = before.to_vec();
        all.extend(changed.iter().cloned());
        for activity in &changed {
            self.mark_activity(activity);
            if let (Some(asset), "SPLIT") = (&activity.asset_id, activity.effective_type()) {
                self.store.mark(MarkerScope::Asset(asset.clone()), GENESIS);
            }
            if let Some(group) = &activity.source_group_id {
                for partner in all.iter().filter(|a| {
                    a.source_group_id.as_ref() == Some(group) && a.account_id != activity.account_id
                }) {
                    self.mark_activity(partner);
                }
            }
        }
    }

    fn mark_activity(&self, activity: &Activity) {
        let day = activity.activity_date.date_naive().pred_opt().unwrap();
        self.store
            .mark(MarkerScope::Account(activity.account_id.clone()), day);
    }

    fn add_quotes(&self, quotes: Vec<Quote>) {
        for quote in &quotes {
            self.store.mark(
                MarkerScope::Prices(quote.asset_id.clone()),
                quote.timestamp.date_naive(),
            );
        }
        self.quote_service.add_quotes(quotes);
    }

    fn rows(&self, account: &str) -> Vec<crate::portfolio::valuation::DailyAccountValuation> {
        self.valuation_repo
            .get_historical_valuations(account, None, None)
            .unwrap()
    }
}

fn request() -> PortfolioJobRequest {
    PortfolioJobRequest {
        account_ids: None,
        market_sync: MarketSyncMode::None,
        ..PortfolioJobRequest::default()
    }
}

// The in-memory repositories have no triggers: these tests set the marker the
// SQL trigger writes (rules §5, pinned by the storage tests) and check the job
// does what the marker asks.

#[tokio::test]
async fn an_account_arriving_after_its_snapshot_is_projected() {
    let mut facts = scenario("EDGE-MIX-02").facts();
    let all_accounts = facts.accounts.clone();
    facts.accounts.retain(|a| a.id != "acc-h");
    let mut h = harness(facts).await;
    // Its snapshot's marker: a job cannot project an account it does not
    // know, and consumes the marker.
    h.store.mark(MarkerScope::Account("acc-h".into()), GENESIS);
    let first = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(first.failures.is_empty());
    assert!(h.rows("acc-h").is_empty());
    // The account arrives; its insert marks it from the beginning.
    h.coordinator.deps.sources.accounts = Arc::new(InMemoryAccountRepository::new(all_accounts));
    h.store.mark(MarkerScope::Account("acc-h".into()), GENESIS);
    let second = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(second.failures.is_empty());
    assert!(!h.rows("acc-h").is_empty());
}

#[tokio::test]
async fn a_lot_selection_change_is_validated() {
    let h = harness(scenario("NOM-TRADE-01").facts()).await;
    let first = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(first.failures.is_empty());
    let account = first.account_ids[0].clone();
    h.account_repo.set_meta(
        &account,
        r#"{"accounting":{"lotSelectionStrategy":"HIGHEST_COST"}}"#,
    );
    h.store.mark(MarkerScope::Account(account.clone()), GENESIS);
    let second = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(second
        .failures
        .iter()
        .any(|f| f.account_id == account && f.code == "UNSUPPORTED_COST_BASIS"));
}

/// Rules R1.5: every read of a holdings snapshot on a later day (holdings,
/// account values, net worth) carries its quantities across the splits
/// recorded since, as valuation does, so it agrees with the stored rows.
#[tokio::test]
async fn a_holdings_snapshot_read_after_its_splits_agrees_with_its_valuation() {
    // EDGE-SPLIT-03 without its second snapshot: acc-h holds 10 x and 10 y
    // from 01-01; both split 2:1 on 01-03, x recorded on acc-h, y on acc-t.
    let mut facts = scenario("EDGE-SPLIT-03").facts();
    let first = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
    facts
        .observed_snapshots
        .retain(|s| s.snapshot_date == first);
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let snapshots = SnapshotService::new(
        h.timezone.clone(),
        h.account_repo.clone(),
        h.snapshot_repo.clone(),
        h.activity_repo.clone(),
    );
    let held = |snapshot: &AccountStateSnapshot| -> BTreeMap<String, (Decimal, Decimal)> {
        snapshot
            .positions
            .iter()
            .map(|(asset, p)| (asset.clone(), (p.quantity, p.average_cost)))
            .collect()
    };
    let expected = |quantity: Decimal, average_cost: Decimal| {
        BTreeMap::from([
            ("x".to_string(), (quantity, average_cost)),
            ("y".to_string(), (quantity, average_cost)),
        ])
    };
    let read = |day: u32| {
        snapshots
            .get_latest_snapshots_as_of(
                &["acc-h".to_string()],
                NaiveDate::from_ymd_opt(2025, 1, day).unwrap(),
            )
            .unwrap()
            .remove("acc-h")
            .unwrap()
    };
    assert_eq!(held(&read(2)), expected(dec!(10), dec!(5)), "as entered");
    assert_eq!(held(&read(3)), expected(dec!(20), dec!(2.5)), "split");

    // Read today (01-04), as the holdings page does: 20 x at 10 and 20 y at
    // 5 is the 300 the stored row for today holds.
    let today = snapshots
        .get_latest_holdings_snapshot("acc-h")
        .unwrap()
        .unwrap();
    assert_eq!(held(&today), expected(dec!(20), dec!(2.5)));
    let row = h.rows("acc-h").pop().unwrap();
    assert_eq!(
        (row.valuation_date, row.total_value),
        (NaiveDate::from_ymd_opt(2025, 1, 4).unwrap(), dec!(300))
    );
    // The snapshot itself stays as entered.
    let stored = h
        .snapshot_repo
        .get_latest_snapshot_before_date("acc-h", NaiveDate::from_ymd_opt(2025, 1, 4).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(held(&stored), expected(dec!(10), dec!(5)));
}

/// Rules R1.1: a transactions account's holdings are the projection's. A
/// snapshot it kept from holdings mode (imported or entered, newer than its
/// last projected one) stays stored but is not read.
#[tokio::test]
async fn a_snapshot_kept_from_holdings_mode_is_not_read_on_a_transactions_account() {
    let facts = scenario("EDGE-SPLIT-03").facts();
    let as_of = facts.as_of;
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let projected = h
        .snapshot_repo
        .get_latest_snapshot_before_date("acc-t", as_of)
        .unwrap()
        .unwrap();
    assert_eq!(projected.source, SnapshotSource::Calculated);
    assert!(projected.snapshot_date < as_of);
    // What broker sync saved while the account tracked holdings.
    let kept = AccountStateSnapshot {
        id: AccountStateSnapshot::stable_id("acc-t", as_of),
        snapshot_date: as_of,
        positions: Default::default(),
        cash_balances: [(projected.currency.clone(), dec!(25000))].into(),
        base_currency: None,
        source: SnapshotSource::BrokerImported,
        ..projected.clone()
    };
    h.snapshot_repo.save_snapshots(&[kept]).await.unwrap();

    let snapshots = SnapshotService::new(
        h.timezone.clone(),
        h.account_repo.clone(),
        h.snapshot_repo.clone(),
        h.activity_repo.clone(),
    );
    let read = |snapshot: Option<AccountStateSnapshot>| {
        snapshot.map(|s| (s.snapshot_date, s.source, s.cash_balances))
    };
    let expected = read(Some(projected.clone()));
    assert_eq!(
        read(
            snapshots
                .get_latest_snapshots_as_of(&["acc-t".to_string()], as_of)
                .unwrap()
                .remove("acc-t")
        ),
        expected,
        "latest as of today"
    );
    assert_eq!(
        read(snapshots.get_latest_holdings_snapshot("acc-t").unwrap()),
        expected,
        "latest holdings"
    );
    assert!(snapshots
        .get_holdings_keyframes("acc-t", None, None)
        .unwrap()
        .iter()
        .all(|s| s.source == SnapshotSource::Calculated));
    assert_eq!(
        read(
            snapshots
                .get_holdings_timeline("acc-t", None, None)
                .unwrap()
                .snapshot_at(as_of)
                .cloned()
        ),
        expected,
        "timeline today"
    );
    // The kept snapshot stays stored, for a switch back to holdings mode.
    assert_eq!(
        h.snapshot_repo
            .get_latest_snapshot_before_date("acc-t", as_of)
            .unwrap()
            .unwrap()
            .source,
        SnapshotSource::BrokerImported
    );
}

/// A transactions account's snapshots are projections: its lots split only
/// on its own split rows (rules R1.5), so a split recorded on another
/// account after its latest snapshot leaves it as projected.
#[tokio::test]
async fn a_transactions_snapshot_is_not_carried_across_another_accounts_split() {
    // EDGE-SPLIT-03 with y's split recorded on acc-h, and acc-t holding 10 y
    // bought on 01-01.
    let mut facts = scenario("EDGE-SPLIT-03").facts();
    let split = facts
        .activities
        .iter_mut()
        .find(|a| a.id == "split-y")
        .unwrap();
    split.account_id = "acc-h".to_string();
    let mut buy = split.clone();
    buy.id = "buy-y".to_string();
    buy.account_id = "acc-t".to_string();
    buy.activity_type = "BUY".to_string();
    buy.activity_date = as_of_instant(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(), "UTC");
    buy.quantity = Some(dec!(10));
    buy.unit_price = Some(dec!(10));
    buy.amount = Some(dec!(100));
    facts.activities.push(buy);
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let snapshots = SnapshotService::new(
        h.timezone.clone(),
        h.account_repo.clone(),
        h.snapshot_repo.clone(),
        h.activity_repo.clone(),
    );
    let read = snapshots
        .get_latest_snapshots_as_of(
            &["acc-t".to_string()],
            NaiveDate::from_ymd_opt(2025, 1, 4).unwrap(),
        )
        .unwrap()
        .remove("acc-t")
        .unwrap();
    assert_eq!(read.positions["y"].quantity, dec!(10));
}

#[tokio::test]
async fn an_asset_arriving_after_its_snapshot_reprices_it() {
    let mut facts = scenario("PERF-HOLD-02").facts();
    facts.quotes.clear();
    let mut arriving = facts.assets.clone();
    for asset in &mut arriving {
        asset.kind = crate::assets::AssetKind::Property;
    }
    facts.assets.clear();
    let mut h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    // The assets arrive; each insert marks its holders, snapshot holders
    // included.
    h.coordinator.deps.sources.assets = Arc::new(InMemoryAssetRepository::new(arriving.clone()));
    for asset in &arriving {
        h.store.mark(MarkerScope::Asset(asset.id.clone()), GENESIS);
    }
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    // Everything a rebuild from scratch gives, but when it was calculated.
    let rows = |h: &Harness| {
        let mut rows = h.rows("acc-h");
        for row in &mut rows {
            row.calculated_at = chrono::DateTime::<chrono::Utc>::MIN_UTC;
        }
        rows
    };
    let projected = rows(&h);
    h.coordinator
        .run_job(
            PortfolioJobRequest {
                force_full: true,
                ..request()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert_eq!(projected, rows(&h));
}

#[tokio::test]
async fn an_fx_asset_arriving_after_its_rates_revalues_conversions() {
    use chrono::TimeZone;
    use rust_decimal::Decimal;
    use std::collections::HashMap;
    // A holdings account of 100 EUR in a USD portfolio, EUR/USD at 1.
    let mut facts = scenario("EDGE-MIX-04").facts();
    facts.activities.clear();
    facts.accounts[0].currency = "EUR".into();
    facts.observed_snapshots.truncate(1);
    facts.observed_snapshots[0].currency = "EUR".into();
    facts.observed_snapshots[0].cash_balances = HashMap::from([("EUR".into(), Decimal::from(100))]);
    facts.fx_rates = vec![crate::fx::ExchangeRate {
        id: "old-fx".into(),
        from_currency: "EUR".into(),
        to_currency: "USD".into(),
        rate: Decimal::ONE,
        source: "MANUAL".into(),
        timestamp: chrono::Utc.with_ymd_and_hms(2025, 1, 1, 12, 0, 0).unwrap(),
    }];
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    // A sync batch delivers a rate of 2 before its FX asset: the rate's own
    // trigger marks it as a price, the asset's insert as a holder change and
    // as conversions from the rate's day.
    let day = NaiveDate::from_ymd_opt(2025, 1, 3).unwrap();
    h.fx_repo.add_rates(vec![crate::fx::ExchangeRate {
        id: "batch-fx".into(),
        from_currency: "EUR".into(),
        to_currency: "USD".into(),
        rate: Decimal::from(2),
        source: "MANUAL".into(),
        timestamp: chrono::Utc.with_ymd_and_hms(2025, 1, 3, 12, 0, 0).unwrap(),
    }]);
    h.store.mark(MarkerScope::Prices("batch-fx".into()), day);
    h.store.mark(MarkerScope::Asset("batch-fx".into()), GENESIS);
    h.store.mark(MarkerScope::Fx("batch-fx".into()), day);
    let report = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty());
    let value = h
        .rows("acc-h")
        .into_iter()
        .find(|row| row.valuation_date == day)
        .unwrap()
        .total_value_base;
    assert_eq!(value, Decimal::from(200));
}

fn plan_of(report: &PortfolioJobReport, account: &str) -> Option<RebuildPlan> {
    report
        .plans
        .iter()
        .find(|p| p.account_id == account)
        .map(|p| p.plan)
}

#[tokio::test]
async fn a_run_persists_rows_and_consumes_its_markers() {
    let scenario = scenario("NOM-TRADE-01");
    let harness = harness(scenario.facts()).await;
    assert!(!harness.projections.pending_markers().unwrap().is_empty());
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);

    let account = &report.account_ids[0];
    assert_eq!(
        plan_of(&report, account),
        Some(RebuildPlan::Refold { from: GENESIS })
    );
    let valuations = harness.rows(account);
    assert!(!valuations.is_empty(), "valuation rows persisted");
    assert!(valuations.iter().all(|v| v.account_id == *account));
    assert!(!harness
        .snapshot_repo
        .get_snapshots_by_account(account, None, None)
        .unwrap()
        .is_empty());
    assert!(!harness
        .lot_repo
        .get_all_lots_for_account(account)
        .await
        .unwrap()
        .is_empty());
    assert!(harness.projections.pending_markers().unwrap().is_empty());
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());

    // Nothing stale: nothing planned.
    let again = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(again.plans.is_empty(), "{:?}", again.plans);
}

/// The kernel golden of a scenario (the insta header stripped).
fn kernel_golden(id: &str) -> Option<serde_yaml::Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../portfolio-engine/tests/fixtures/goldens/kernel")
        .join(format!("{id}.snap"));
    let text = std::fs::read_to_string(path).ok()?;
    parse_kernel_golden(&text)
}

fn parse_kernel_golden(text: &str) -> Option<serde_yaml::Value> {
    // Insta stores YAML metadata in the first document and the snapshot in the second.
    let snapshot = serde_yaml::Deserializer::from_str(text).nth(1)?;
    serde_yaml::Value::deserialize(snapshot).ok()
}

#[test]
fn kernel_golden_parses_lf_and_crlf() {
    let body = "baseline:\n  total_value_base: \"100\"\n";
    let snapshot = format!("---\nsource: tests/goldens.rs\n---\n{body}");
    let expected: serde_yaml::Value = serde_yaml::from_str(body).unwrap();

    assert_eq!(parse_kernel_golden(&snapshot), Some(expected.clone()));
    assert_eq!(
        parse_kernel_golden(&snapshot.replace('\n', "\r\n")),
        Some(expected)
    );
    assert!(parse_kernel_golden(body).is_none());
}

fn golden_str(value: &serde_yaml::Value, key: &str) -> String {
    match value.get(key) {
        Some(serde_yaml::Value::String(s)) => s.clone(),
        Some(other) => serde_yaml::to_string(other)
            .unwrap_or_default()
            .trim()
            .to_string(),
        None => String::new(),
    }
}

fn golden_decimal(value: &serde_yaml::Value, key: &str) -> rust_decimal::Decimal {
    golden_str(value, key).parse().unwrap_or_default()
}

fn same_status(row: &str, golden: &str) -> bool {
    row.to_ascii_lowercase().replace('_', "") == golden.to_ascii_lowercase().replace('_', "")
}

/// Every parity scenario through the real fact loading, row mapping and
/// persistence, one two-day window at a time and in yearly windows: the
/// stored valuations, lots and keyframes must equal the kernel golden
/// (architecture §3.3). Nothing here asserts mere non-emptiness.
#[tokio::test]
async fn every_parity_scenario_persists_the_kernel_golden() {
    for cadence in [WindowCadence::Days(2), WindowCadence::Year] {
        assert_parity(cadence).await;
    }
}

async fn assert_parity(cadence: WindowCadence) {
    let mut compared = 0;
    for scenario in load_all_scenarios()
        .into_iter()
        .filter(|s| s.is_parity_eligible())
    {
        let Some(golden) = kernel_golden(&scenario.id) else {
            panic!("{}: no kernel golden", scenario.id);
        };
        let facts = scenario.facts();
        let harness = harness_with(facts.clone(), cadence).await;
        let report = harness
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(
            report.failures.is_empty(),
            "{}: {:?}",
            scenario.id,
            report.failures
        );
        assert!(
            harness.coordinator.stale_accounts().unwrap().is_empty(),
            "{}: stale after rebuild",
            scenario.id
        );
        let accounts = golden["baseline"]["accounts"]
            .as_mapping()
            .expect("golden accounts");
        for (account_id, expected) in accounts {
            let account_id = account_id.as_str().unwrap();
            let Some(account) = facts.accounts.iter().find(|a| a.id == account_id) else {
                continue;
            };
            if account.is_archived {
                continue;
            }
            let label = format!("{}: {account_id}", scenario.id);
            let rows = harness
                .valuation_repo
                .get_historical_valuations(account_id, None, None)
                .unwrap();
            let expected_rows = expected["valuations"]
                .as_sequence()
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                rows.len(),
                expected_rows.len(),
                "{label}: valuation row count"
            );
            for (row, want) in rows.iter().zip(&expected_rows) {
                assert_eq!(
                    row.valuation_date.to_string(),
                    golden_str(want, "date"),
                    "{label}"
                );
                let day = format!("{label} {}", row.valuation_date);
                for (name, actual, key) in [
                    ("total_value_base", row.total_value_base, "total_value_base"),
                    (
                        "cash_balance_base",
                        row.cash_balance_base,
                        "cash_balance_base",
                    ),
                    ("cost_basis_base", row.cost_basis_base, "cost_basis_base"),
                    (
                        "net_contribution_base",
                        row.net_contribution_base,
                        "net_contribution_base",
                    ),
                    (
                        "external_inflow_base",
                        row.external_inflow_base,
                        "external_inflow_base",
                    ),
                    (
                        "external_outflow_base",
                        row.external_outflow_base,
                        "external_outflow_base",
                    ),
                ] {
                    assert_eq!(
                        actual.round_dp(8).normalize(),
                        golden_decimal(want, key).normalize(),
                        "{day}: {name}"
                    );
                }
                assert!(
                    same_status(row.value_status.as_str(), &golden_str(want, "value_status")),
                    "{day}: value_status {:?} != {}",
                    row.value_status,
                    golden_str(want, "value_status")
                );
            }
            if account.tracking_mode == crate::accounts::TrackingMode::Holdings {
                continue;
            }
            let lots = harness
                .lot_repo
                .get_all_lots_for_account(account_id)
                .await
                .unwrap();
            let expected_lots = expected["lots"].as_sequence().cloned().unwrap_or_default();
            assert_eq!(lots.len(), expected_lots.len(), "{label}: lot count");
            for want in &expected_lots {
                let id = golden_str(want, "id");
                let lot = lots
                    .iter()
                    .find(|l| l.id == id)
                    .unwrap_or_else(|| panic!("{label}: lot {id} not persisted"));
                // Goldens print decimals at 8 places; rows keep full precision.
                let stored = |raw: &str| {
                    raw.parse::<rust_decimal::Decimal>()
                        .unwrap()
                        .round_dp(8)
                        .normalize()
                };
                assert_eq!(
                    stored(&lot.remaining_quantity),
                    golden_decimal(want, "remaining_quantity").normalize(),
                    "{label}: lot {id} remaining quantity"
                );
                assert_eq!(
                    stored(&lot.remaining_cost_basis),
                    golden_decimal(want, "remaining_cost_basis").normalize(),
                    "{label}: lot {id} remaining cost basis"
                );
            }
            let keyframes = harness
                .snapshot_repo
                .get_snapshots_by_account(account_id, None, None)
                .unwrap();
            let expected_keyframes = expected["keyframes"]
                .as_sequence()
                .map(|k| k.len())
                .unwrap_or(0);
            assert_eq!(
                keyframes.len(),
                expected_keyframes,
                "{label}: keyframe count"
            );
            let disposals = harness
                .lot_repo
                .get_lot_disposals_for_account(account_id)
                .await
                .unwrap();
            let expected_disposals = expected["disposals"]
                .as_sequence()
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                disposals.len(),
                expected_disposals.len(),
                "{label}: disposal count"
            );
            for want in &expected_disposals {
                let activity = golden_str(want, "activity_id");
                let realized = golden_decimal(want, "realized_pnl_base").normalize();
                assert!(
                    disposals.iter().any(|d| {
                        activity.starts_with(&d.disposal_activity_id)
                            && d.realized_pnl_base
                                .parse::<rust_decimal::Decimal>()
                                .is_ok_and(|v| v.round_dp(8).normalize() == realized)
                    }),
                    "{label}: disposal of {activity} (realized {realized}) not persisted"
                );
            }
        }
        compared += 1;
    }
    assert!(compared >= 81, "only {compared} scenarios compared");
}

fn normalized_valuations(
    mut rows: Vec<crate::portfolio::valuation::DailyAccountValuation>,
) -> Vec<crate::portfolio::valuation::DailyAccountValuation> {
    for row in &mut rows {
        row.calculated_at = chrono::DateTime::<chrono::Utc>::MIN_UTC;
    }
    rows.sort_by(|a, b| {
        (a.account_id.clone(), a.valuation_date).cmp(&(b.account_id.clone(), b.valuation_date))
    });
    rows
}

fn normalized_lots(mut rows: Vec<crate::lots::LotRecord>) -> Vec<crate::lots::LotRecord> {
    for row in &mut rows {
        row.created_at.clear();
        row.updated_at.clear();
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

/// A calculated snapshot's day, its positions (asset, quantity, average
/// cost, cost basis) and its cash.
type SnapshotRow = (
    chrono::NaiveDate,
    Vec<(String, Decimal, Decimal, Decimal)>,
    String,
);

/// An account's calculated snapshots as the readers see them: each day's
/// positions (closed ones included) and cash, without write stamps.
fn normalized_snapshots(h: &Harness, account: &str) -> Vec<SnapshotRow> {
    let mut rows: Vec<_> = h
        .snapshot_repo
        .get_snapshots_by_account(account, None, None)
        .unwrap()
        .into_iter()
        .filter(|s| s.source == SnapshotSource::Calculated)
        .map(|s| {
            let mut positions: Vec<_> = s
                .positions
                .values()
                .map(|p| {
                    (
                        p.asset_id.clone(),
                        p.quantity,
                        p.average_cost,
                        p.total_cost_basis,
                    )
                })
                .collect();
            positions.sort_by(|a, b| a.0.cmp(&b.0));
            let cash: BTreeMap<_, _> = s.cash_balances.into_iter().collect();
            (s.snapshot_date, positions, format!("{cash:?}"))
        })
        .collect();
    rows.sort_by_key(|row| row.0);
    rows
}

/// The assets an account's calculated snapshots hold at quantity zero, by
/// day: only the latest snapshot keeps the positions the account closed.
fn closed_positions_by_day(h: &Harness, account: &str) -> Vec<(chrono::NaiveDate, Vec<String>)> {
    normalized_snapshots(h, account)
        .into_iter()
        .map(|(day, positions, _)| {
            (
                day,
                positions
                    .into_iter()
                    .filter(|p| p.1.is_zero())
                    .map(|p| p.0)
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, closed)| !closed.is_empty())
        .collect()
}

fn day(text: &str) -> chrono::NaiveDate {
    text.parse().unwrap()
}

/// Issue #3049: a closed position stays in the account's state at quantity
/// zero, and every later snapshot used to carry it. Only the latest snapshot
/// keeps it now, through a full run, a later activity appended after that
/// snapshot, its deletion, and a price revalue that reads the stored
/// snapshots, and every step still equals a fresh run that values from the
/// kernel's own keyframes.
#[tokio::test]
async fn only_the_latest_snapshot_keeps_closed_positions() {
    // NOM-TRADE-01 buys MSFT on 01-03 and 01-06 and sells all of it by 01-13.
    let mut facts = scenario("NOM-TRADE-01").facts();
    let account = facts.accounts[0].id.clone();
    let deposit = facts
        .activities
        .iter()
        .find(|a| a.activity_type == "DEPOSIT")
        .expect("deposit")
        .clone();
    let mut later_deposit = deposit.clone();
    later_deposit.id = "dep-later".to_string();
    later_deposit.amount = Some(dec!(100));
    later_deposit.activity_date = "2025-01-14T10:00:00Z".parse().unwrap();
    facts.activities.push(later_deposit);
    let mut reopen = facts
        .activities
        .iter()
        .find(|a| a.id == "buy-1")
        .expect("buy")
        .clone();
    reopen.id = "buy-reopen".to_string();
    reopen.quantity = Some(dec!(2));
    reopen.unit_price = Some(dec!(130));
    reopen.amount = Some(dec!(265));
    reopen.activity_date = "2025-01-16T10:00:00Z".parse().unwrap();
    // The lot double only links lots to the activities it was built with:
    // build it with the reopening, which arrives later.
    let mut known = facts.clone();
    known.activities.push(reopen.clone());
    let live = harness(known).await;
    live.activity_repo
        .apply(Vec::new(), Vec::new(), std::slice::from_ref(&reopen.id));
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        closed_positions_by_day(&live, &account),
        vec![(day("2025-01-14"), vec!["msft".to_string()])],
        "full run: only the latest snapshot lists the closed position"
    );
    assert_matches_a_fresh_rebuild(&live, &facts, "full run").await;

    // A price of the closed position's last days revalues from stored rows,
    // which no longer list it on 01-13: the values match a fresh fold.
    let first_run = crate::utils::clock::now();
    crate::utils::clock::set_frozen(first_run + chrono::Duration::hours(1));
    let template = facts.quotes[0].clone();
    let quote = Quote {
        id: "msft-0110".to_string(),
        timestamp: "2025-01-10T00:00:00Z".parse().unwrap(),
        close: dec!(121),
        ..template
    };
    live.add_quotes(vec![quote.clone()]);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Revalue {
            from: day("2025-01-10")
        })
    );
    facts.quotes.push(quote);
    assert_matches_a_fresh_rebuild(&live, &facts, "revalue").await;

    // Reopening two days after the latest snapshot writes from 01-15: the
    // 01-14 snapshot is no longer the latest and drops the closed position.
    let before = facts.activities.clone();
    facts.activities.push(reopen.clone());
    live.change_activities(vec![reopen.clone()], Vec::new(), &[], &before);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Refold {
            from: day("2025-01-15")
        })
    );
    assert_eq!(closed_positions_by_day(&live, &account), Vec::new());
    let latest = normalized_snapshots(&live, &account).pop().unwrap();
    assert_eq!(latest.0, day("2025-01-16"));
    assert_eq!(latest.1[0].0, "msft");
    assert_eq!(latest.1[0].1, dec!(2), "reopened");
    assert_matches_a_fresh_rebuild(&live, &facts, "reopened").await;

    // Deleting the reopening leaves 01-14 the latest snapshot again: it gets
    // the closed position back.
    let before = facts.activities.clone();
    facts.activities.retain(|a| a.id != reopen.id);
    live.change_activities(Vec::new(), Vec::new(), &[reopen.id.clone()], &before);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(
        closed_positions_by_day(&live, &account),
        vec![(day("2025-01-14"), vec!["msft".to_string()])],
        "reopening deleted"
    );
    assert_matches_a_fresh_rebuild(&live, &facts, "reopening deleted").await;
}

/// LIFE fixtures: after every lifecycle step (appends, backdated edits,
/// deletions, quote backfills, a new day) the incrementally maintained
/// projection must equal a fresh run over the same facts.
#[tokio::test]
async fn lifecycle_steps_match_a_fresh_rebuild() {
    let mut steps_checked = 0;
    let mut plans_seen: HashSet<&str> = HashSet::new();
    for scenario in load_all_scenarios()
        .into_iter()
        .filter(|s| !s.lifecycle.is_empty())
    {
        let baseline = scenario.facts();
        let live = harness(baseline.clone()).await;
        live.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        for (index, step) in scenario.lifecycle.iter().enumerate() {
            let label = format!("{} step {} ({})", scenario.id, index + 1, step.label);
            let before = scenario.facts_after(index);
            let after = scenario.facts_after(index + 1);
            crate::utils::clock::set_frozen(as_of_instant(after.as_of, &after.timezone));
            let by_id = |ids: &[String]| -> Vec<Activity> {
                after
                    .activities
                    .iter()
                    .filter(|a| ids.contains(&a.id))
                    .cloned()
                    .collect()
            };
            let added: Vec<String> = step.add_activities.iter().map(|a| a.id.clone()).collect();
            let updated: Vec<String> = step
                .update_activities
                .iter()
                .map(|a| a.id.clone())
                .collect();
            live.change_activities(
                by_id(&added),
                by_id(&updated),
                &step.remove_activities,
                &before.activities,
            );
            live.add_quotes(
                after
                    .quotes
                    .iter()
                    .filter(|q| {
                        step.add_quotes.iter().any(|spec| {
                            spec.asset == q.asset_id && spec.day == q.timestamp.date_naive()
                        })
                    })
                    .cloned()
                    .collect(),
            );
            for spec in &step.add_fx_rates {
                let rate = crate::test_support::scenario::fx_rate_from_spec(spec);
                live.store.mark(MarkerScope::Fx(rate.id), spec.day);
            }
            live.fx_repo.add_rates(
                step.add_fx_rates
                    .iter()
                    .map(crate::test_support::scenario::fx_rate_from_spec)
                    .collect(),
            );

            let report = live
                .coordinator
                .try_update_all(MarketSyncMode::None, &SilentObserver)
                .await
                .unwrap();
            assert!(report.failures.is_empty(), "{label}: {:?}", report.failures);
            for plan in &report.plans {
                plans_seen.insert(match plan.plan {
                    RebuildPlan::Refold { from } if from == GENESIS => "full",
                    RebuildPlan::Refold { .. } => "refold",
                    RebuildPlan::Revalue { .. } => "revalue",
                });
            }
            assert!(
                live.coordinator.stale_accounts().unwrap().is_empty(),
                "{label}: stale after the run"
            );

            let fresh = harness(after.clone()).await;
            fresh
                .coordinator
                .run_job(request(), &SilentObserver)
                .await
                .unwrap();
            for account in after.accounts.iter().filter(|a| !a.is_archived) {
                assert_eq!(
                    normalized_valuations(live.rows(&account.id)),
                    normalized_valuations(fresh.rows(&account.id)),
                    "{label}: valuations of {}",
                    account.id
                );
                assert_eq!(
                    normalized_snapshots(&live, &account.id),
                    normalized_snapshots(&fresh, &account.id),
                    "{label}: snapshots of {}",
                    account.id
                );
                let incremental = live
                    .lot_repo
                    .get_all_lots_for_account(&account.id)
                    .await
                    .unwrap();
                let rebuilt = fresh
                    .lot_repo
                    .get_all_lots_for_account(&account.id)
                    .await
                    .unwrap();
                assert_eq!(
                    format!("{:#?}", normalized_lots(incremental)),
                    format!("{:#?}", normalized_lots(rebuilt)),
                    "{label}: lots of {}",
                    account.id
                );
            }
            steps_checked += 1;
        }
    }
    assert!(steps_checked > 0, "no lifecycle steps found");
    // The equivalence above only proves the incremental paths if they ran.
    for path in ["refold", "revalue"] {
        assert!(
            plans_seen.contains(path),
            "no lifecycle step took the {path} path"
        );
    }
}

/// Rows dated before `day` are the first run's rows (same stamp); rows from
/// `day` were rewritten by the later run.
fn untouched_before(
    before: &[crate::portfolio::valuation::DailyAccountValuation],
    after: &[crate::portfolio::valuation::DailyAccountValuation],
    day: chrono::NaiveDate,
) {
    for row in after {
        let first = before
            .iter()
            .find(|b| b.valuation_date == row.valuation_date);
        let stamp = first.map(|b| b.calculated_at);
        if row.valuation_date < day {
            assert_eq!(
                Some(row.calculated_at),
                stamp,
                "{} rewritten",
                row.valuation_date
            );
        } else {
            assert_ne!(
                Some(row.calculated_at),
                stamp,
                "{} not rewritten",
                row.valuation_date
            );
        }
    }
}

#[tokio::test]
async fn a_price_change_revalues_from_its_day_only() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let live = harness(facts.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let first_run = crate::utils::clock::now();
    let rows_before = live.rows(&account);
    let lots_before = format!(
        "{:#?}",
        live.lot_repo
            .get_all_lots_for_account(&account)
            .await
            .unwrap()
    );

    let template = facts.quotes[0].clone();
    let late = Quote {
        id: "late-quote".to_string(),
        timestamp: template.timestamp + chrono::Duration::days(1),
        close: template.close * rust_decimal_macros::dec!(1.1),
        ..template
    };
    let changed_day = late.timestamp.date_naive();
    crate::utils::clock::set_frozen(first_run + chrono::Duration::hours(1));
    live.add_quotes(vec![late.clone()]);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Revalue { from: changed_day })
    );
    untouched_before(&rows_before, &live.rows(&account), changed_day);
    assert_eq!(
        lots_before,
        format!(
            "{:#?}",
            live.lot_repo
                .get_all_lots_for_account(&account)
                .await
                .unwrap()
        ),
        "a revalue never rewrites lots"
    );

    let mut fresh_facts = facts.clone();
    fresh_facts.quotes.push(late);
    let fresh = harness(fresh_facts).await;
    fresh
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        normalized_valuations(live.rows(&account)),
        normalized_valuations(fresh.rows(&account))
    );
}

/// The accounts of a scenario: all the current valuation asks of the service.
struct ScenarioAccounts(Vec<crate::accounts::Account>);

#[async_trait::async_trait]
impl crate::accounts::AccountServiceTrait for ScenarioAccounts {
    async fn create_account(
        &self,
        _: crate::accounts::NewAccount,
    ) -> Result<crate::accounts::Account> {
        unimplemented!()
    }
    async fn update_account(
        &self,
        _: crate::accounts::AccountUpdate,
    ) -> Result<crate::accounts::Account> {
        unimplemented!()
    }
    async fn delete_account(&self, _: &str) -> Result<()> {
        unimplemented!()
    }
    fn get_account(&self, _: &str) -> Result<crate::accounts::Account> {
        unimplemented!()
    }
    fn list_accounts(
        &self,
        _: Option<bool>,
        _: Option<bool>,
        _: Option<&[String]>,
    ) -> Result<Vec<crate::accounts::Account>> {
        unimplemented!()
    }
    fn get_all_accounts(&self) -> Result<Vec<crate::accounts::Account>> {
        unimplemented!()
    }
    fn get_active_accounts(&self) -> Result<Vec<crate::accounts::Account>> {
        unimplemented!()
    }
    fn get_accounts_by_ids(&self, ids: &[String]) -> Result<Vec<crate::accounts::Account>> {
        Ok(self
            .0
            .iter()
            .filter(|account| ids.contains(&account.id))
            .cloned()
            .collect())
    }
    fn get_non_archived_accounts(&self) -> Result<Vec<crate::accounts::Account>> {
        unimplemented!()
    }
    fn get_active_non_archived_accounts(&self) -> Result<Vec<crate::accounts::Account>> {
        unimplemented!()
    }
    fn get_base_currency(&self) -> Option<String> {
        unimplemented!()
    }
}

/// Makes the only asset the first listing (type and exchange), and adds a copy
/// of it, with its trades and quotes, for each other listing.
fn hold_one_asset_per_listing(
    facts: &mut ScenarioFacts,
    listings: &[(crate::assets::InstrumentType, Option<&str>)],
) {
    let asset = facts.assets[0].clone();
    let (activities, quotes) = (facts.activities.clone(), facts.quotes.clone());
    let set_listing = |asset: &mut crate::assets::Asset, n: usize| {
        let (instrument_type, mic) = &listings[n];
        asset.instrument_type = Some(instrument_type.clone());
        asset.instrument_exchange_mic = mic.map(str::to_string);
    };
    set_listing(&mut facts.assets[0], 0);
    for n in 1..listings.len() {
        let copy_id = |id: &str| format!("{id}-{n}");
        let mut copy = asset.clone();
        copy.id = copy_id(&asset.id);
        set_listing(&mut copy, n);
        facts.assets.push(copy);
        for activity in &activities {
            if activity.asset_id.as_deref() == Some(asset.id.as_str()) {
                let mut activity = activity.clone();
                activity.id = copy_id(&activity.id);
                activity.asset_id = Some(copy_id(&asset.id));
                facts.activities.push(activity);
            }
        }
        for quote in &quotes {
            if quote.asset_id == asset.id {
                let mut quote = quote.clone();
                quote.id = copy_id(&quote.id);
                quote.asset_id = copy_id(&asset.id);
                facts.quotes.push(quote);
            }
        }
    }
}

/// A quote carries the day of its exchange, or the UTC day without one. When
/// that day starts before the user's next one, the current total uses its quote.
#[tokio::test]
async fn the_current_total_follows_quotes_of_the_market_day() {
    use crate::assets::{AssetService, InstrumentType};
    use crate::portfolio::valuation::CurrentAccountValuationService;
    use chrono::TimeZone;

    use InstrumentType::{Crypto, Equity, Metal};

    let crypto = (Crypto, None);
    let new_york = (Equity, Some("XNYS"));
    // Twenty units of each asset, quoted 130 on the last day and 125 before. The
    // user's day is the last day or the one before it, and the hours count from
    // its start in UTC.
    let cases = [
        (vec![crypto.clone()], 1, 23, dec!(2500)),
        (vec![crypto.clone()], 1, 25, dec!(2600)),
        (vec![(Metal, None)], 1, 25, dec!(2600)),
        // Priced by hand: a trade dates its quote in UTC.
        (vec![(Equity, None)], 1, 25, dec!(2600)),
        // Still the user's day in New York, already the next in Tokyo and Sydney.
        (vec![new_york.clone()], 1, 25, dec!(2500)),
        (vec![(Equity, Some("XTKS"))], 1, 25, dec!(2600)),
        (vec![(Equity, Some("XASX"))], 1, 23, dec!(2600)),
        // Each asset keeps its own limit.
        (vec![crypto.clone(), new_york], 1, 25, dec!(5100)),
        // Ahead of UTC, the user's day is the later one.
        (vec![crypto], 0, -1, dec!(2600)),
    ];
    for (listings, days_before, hours, value) in cases {
        let mut facts = scenario("NOM-TRADE-01").facts();
        facts.base_currency = "USD".to_string();
        facts.accounts[0].currency = "USD".to_string();
        facts.activities.retain(|a| !a.id.starts_with("sell"));
        facts.quotes.sort_by_key(|quote| quote.timestamp);
        let last_quote_day = facts.quotes.last().unwrap().timestamp.date_naive();
        let today = last_quote_day - chrono::Duration::days(days_before);
        if today < last_quote_day {
            // Holdings keep the user's day: a trade of the next one doesn't count.
            let mut buy = facts
                .activities
                .iter()
                .find(|a| a.id.starts_with("buy"))
                .unwrap()
                .clone();
            buy.id = "next-day-buy".to_string();
            buy.activity_date = facts.quotes.last().unwrap().timestamp;
            facts.activities.push(buy);
        }
        hold_one_asset_per_listing(&mut facts, &listings);
        let account = facts.accounts[0].clone();
        let ids = [account.id.clone()];
        let h = harness(facts).await;
        h.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();

        let fx = Arc::new(FxService::new(h.fx_repo.clone()));
        fx.initialize().unwrap();
        let accounts = ScenarioAccounts(vec![account]);
        let snapshots = SnapshotService::new(
            h.timezone.clone(),
            h.account_repo.clone(),
            h.snapshot_repo.clone(),
            h.activity_repo.clone(),
        );
        let assets = AssetService::new(h.sources.assets.clone(), h.quote_service.clone()).unwrap();
        let midnight = chrono::Utc.from_utc_datetime(&today.and_hms_opt(0, 0, 0).unwrap());
        let now = midnight + chrono::Duration::hours(hours);
        let current = CurrentAccountValuationService::new(
            &accounts,
            &snapshots,
            &assets,
            h.quote_service.clone(),
            fx.as_ref(),
        )
        .get_current_valuation_for_scope_at("all", &ids, "USD", today, true, now)
        .await
        .unwrap();
        assert_eq!(
            current.summary.investment_market_value_base, value,
            "{listings:?} at {now}, user's day {today}"
        );
    }
}

/// The engine takes a close of zero or less for a broken row, not a price. The
/// current total and the holdings list read the same stored quotes, so they
/// value the position as the latest day does.
#[tokio::test]
async fn a_zero_close_is_not_a_price_for_the_total_or_the_holdings_list() {
    use crate::assets::AssetService;
    use crate::portfolio::holdings::{
        Holding, HoldingType, HoldingsValuationService, HoldingsValuationServiceTrait, Instrument,
        MonetaryValue,
    };
    use crate::portfolio::valuation::{CurrentAccountValuationService, ValuationStatus};

    // Twenty shares that cost 2110, quoted 100, 110, 120, 125, 130: which
    // closes become zero, the value and the day change.
    let cases = [
        ("valid closes", vec![], dec!(2600), Some(dec!(100))),
        // A zero reads as a day without a quote, its day change included.
        ("latest missing", vec![], dec!(2500), Some(dec!(100))),
        ("latest zero", vec![4], dec!(2500), Some(dec!(100))),
        ("previous zero", vec![3], dec!(2600), Some(dec!(200))),
        ("every close zero", vec![0, 1, 2, 3, 4], dec!(2110), None),
    ];
    for (case, zeros, value, day_change) in cases {
        // Only a position without any usable close says it is at cost.
        let notices = if zeros.len() == 5 {
            vec!["Some holdings have no market price yet and are valued at their cost."]
        } else {
            vec![]
        };
        // One currency, so no exchange rate can explain a difference.
        let mut facts = scenario("NOM-TRADE-01").facts();
        facts.base_currency = "USD".to_string();
        facts.accounts[0].currency = "USD".to_string();
        facts.activities.retain(|a| !a.id.starts_with("sell"));
        facts.quotes.sort_by_key(|quote| quote.timestamp);
        if case == "latest missing" {
            facts.quotes.pop();
        }
        for index in zeros {
            facts.quotes[index].close = Decimal::ZERO;
        }
        let account = facts.accounts[0].clone();
        let ids = [account.id.clone()];
        let as_of = facts.as_of;
        let h = harness(facts).await;
        h.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        let day = h.rows(&account.id).pop().unwrap();
        assert_eq!(day.value_status, ValuationStatus::Complete, "{case}");
        assert_eq!(day.investment_market_value_base, value, "{case}: history");

        let fx = Arc::new(FxService::new(h.fx_repo.clone()));
        fx.initialize().unwrap();
        let accounts = ScenarioAccounts(vec![account.clone()]);
        let snapshots = SnapshotService::new(
            h.timezone.clone(),
            h.account_repo.clone(),
            h.snapshot_repo.clone(),
            h.activity_repo.clone(),
        );
        let assets = AssetService::new(h.sources.assets.clone(), h.quote_service.clone()).unwrap();
        let current = CurrentAccountValuationService::new(
            &accounts,
            &snapshots,
            &assets,
            h.quote_service.clone(),
            fx.as_ref(),
        )
        .get_current_valuation_for_scope("all", &ids, "USD", as_of, true)
        .await
        .unwrap();
        let summary = &current.summary;
        assert_eq!(summary.value_status, ValuationStatus::Complete, "{case}");
        assert_eq!(
            summary.investment_market_value_base, value,
            "{case}: current total"
        );
        assert_eq!(summary.total_value_base, day.total_value_base, "{case}");
        assert_eq!(summary.warnings, notices, "{case}");

        let snapshot = snapshots
            .get_latest_snapshots_as_of(&ids, as_of)
            .unwrap()
            .remove(&account.id)
            .unwrap();
        let position = snapshot.positions.values().next().unwrap();
        let mut holdings = vec![Holding {
            id: "held".to_string(),
            account_id: account.id.clone(),
            holding_type: HoldingType::Security,
            is_closed: false,
            quantity: position.quantity,
            local_currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            cost_basis: Some(MonetaryValue::new(
                position.total_cost_basis,
                position.total_cost_basis,
            )),
            instrument: Some(Instrument {
                id: position.asset_id.clone(),
                symbol: position.asset_id.clone(),
                name: None,
                currency: "USD".to_string(),
                notes: None,
                pricing_mode: "MARKET".to_string(),
                preferred_provider: None,
                exchange_mic: None,
                instrument_type: None,
                classifications: None,
            }),
            asset_kind: None,
            open_date: None,
            lots: None,
            contract_multiplier: Decimal::ONE,
            weight: None,
            as_of_date: as_of,
            market_value: MonetaryValue::unavailable(),
            price: None,
            purchase_price: None,
            translate_observed_basis: false,
            fx_rate: None,
            unrealized_gain: None,
            unrealized_gain_pct: None,
            day_change: None,
            day_change_pct: None,
            prev_close_value: None,
            realized_gain: None,
            realized_gain_pct: None,
            total_gain: None,
            total_gain_pct: None,
            income: None,
            total_return: None,
            total_return_pct: None,
            return_basis: None,
            gross_cost_basis: None,
            gross_return_basis: None,
            source_account_ids: vec![],
            metadata: None,
        }];
        HoldingsValuationService::new(fx, h.quote_service.clone())
            .calculate_holdings_live_valuation(&mut holdings)
            .await
            .unwrap();
        let held = &holdings[0];
        assert_eq!(held.market_value.base, Some(value), "{case}: holdings list");
        assert_eq!(
            held.unrealized_gain.as_ref().and_then(|gain| gain.base),
            Some(value - dec!(2110)),
            "{case}"
        );
        assert_eq!(
            held.day_change.as_ref().and_then(|change| change.base),
            day_change,
            "{case}"
        );
    }
}

#[tokio::test]
async fn unusable_quotes_give_way_to_the_last_usable_ones() {
    use crate::quotes::LatestQuotePair;
    use std::collections::HashMap;

    let template = scenario("NOM-TRADE-01").facts().quotes[0].clone();
    let first = template.timestamp;
    let quote = |asset: &str, day: i64, close: Decimal| Quote {
        id: format!("{asset}-{day}"),
        asset_id: asset.to_string(),
        timestamp: first + chrono::Duration::days(day),
        close,
        ..template.clone()
    };
    let no_currency = Quote {
        currency: String::new(),
        ..quote("no-currency", 1, dec!(12))
    };
    let stored = vec![
        quote("cutoff", 0, dec!(10)),
        quote("cutoff", 1, dec!(-1)),
        quote("cutoff", 2, dec!(99)),
        quote("no-currency", 0, dec!(11)),
        no_currency,
        quote("loan", 0, dec!(500)),
        quote("loan", 1, Decimal::ZERO),
        quote("worthless", 1, Decimal::ZERO),
    ];
    let quotes: Arc<dyn QuoteServiceTrait> = Arc::new(InMemoryQuoteService::new(stored, vec![]));
    let today = (first + chrono::Duration::days(1)).date_naive();
    let ids = ["cutoff", "no-currency", "loan", "worthless", "never-quoted"].map(String::from);
    let mut pairs: HashMap<String, LatestQuotePair> = quotes
        .get_latest_quotes_as_of(&ids, today)
        .unwrap()
        .into_iter()
        .map(|(id, latest)| {
            let pair = LatestQuotePair {
                latest,
                previous: None,
            };
            (id, pair)
        })
        .collect();
    // Every asset but the loan, whose zero is its value.
    let securities: Vec<String> = ids.iter().filter(|id| *id != "loan").cloned().collect();
    replace_unusable_quotes(&quotes, &securities, Some(today), &mut pairs)
        .await
        .unwrap();

    let latest: BTreeMap<&str, Decimal> = pairs
        .iter()
        .map(|(id, pair)| (id.as_str(), pair.latest.close))
        .collect();
    assert_eq!(
        latest,
        BTreeMap::from([
            // Not the 99 quoted after the cutoff.
            ("cutoff", dec!(10)),
            // The kernel reads a missing currency from the asset.
            ("no-currency", dec!(12)),
            ("loan", Decimal::ZERO),
        ])
    );
}

#[tokio::test]
async fn a_running_job_is_not_reported_as_stale_history() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let harness = harness(facts.clone()).await;
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let tomorrow = facts.as_of + chrono::Duration::days(1);
    crate::utils::clock::set_frozen(as_of_instant(tomorrow, &facts.timezone));
    assert!(!harness.coordinator.stale_accounts().unwrap().is_empty());

    // A job in progress owns those accounts: nothing for the user to rebuild.
    let running = harness.coordinator.job.lock().await;
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());
    drop(running);
    assert!(!harness.coordinator.stale_accounts().unwrap().is_empty());
}

/// #1367: a normal day advance and a forced recalculation must both convert
/// 22,125 pence to GBP 221.25 before translating to the EUR reporting currency.
#[tokio::test]
async fn issue_1367_london_etf_day_advance_matches_full_recalculation() {
    let scenario: Scenario = serde_yaml::from_str(
        r#"
id: GBP-DAY-ADVANCE
title: CUKX is quoted in pence
policy: { base_currency: EUR, timezone: UTC, as_of: 2026-07-27 }
accounts:
  - { id: broker, currency: GBP }
assets:
  - { id: cukx, quote_ccy: GBp }
activities:
  - { id: dep, account: broker, type: DEPOSIT, date: 2026-07-27T09:00:00Z, amount: 220 }
  - { id: buy, account: broker, type: BUY, date: 2026-07-27T10:00:00Z, asset: cukx, quantity: 1, unit_price: 220, amount: 220 }
quotes:
  - { asset: cukx, day: 2026-07-27, close: 22000, currency: GBp, source: YAHOO }
fx_rates:
  - { from: GBP, to: EUR, day: 2026-07-27, rate: 1.2 }
"#,
    )
    .unwrap();
    scenario.validate().unwrap();
    let facts = scenario.facts();
    let tomorrow = facts.as_of + chrono::Duration::days(1);
    let previous = facts.quotes[0].clone();
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(h.rows("broker")[0].investment_market_value, dec!(220));
    crate::utils::clock::set_frozen(as_of_instant(tomorrow, "UTC"));
    h.add_quotes(vec![Quote {
        id: "overnight".into(),
        timestamp: previous.timestamp + chrono::Duration::days(1),
        close: dec!(22125),
        ..previous
    }]);
    let update = h
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&update, "broker"),
        Some(RebuildPlan::Revalue { from: tomorrow })
    );
    let incremental = h.rows("broker").pop().unwrap();
    let full = h
        .coordinator
        .run_job(
            PortfolioJobRequest {
                force_full: true,
                ..request()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert!(full.failures.is_empty(), "{:?}", full.failures);
    let rebuilt = h.rows("broker").pop().unwrap();
    for row in [incremental, rebuilt] {
        assert_eq!(row.valuation_date, tomorrow);
        assert_eq!(row.investment_market_value, dec!(221.25));
        assert_eq!(row.investment_market_value_base, dec!(265.50));
        assert_eq!(row.total_value_base, dec!(265.50));
    }
}

#[tokio::test]
async fn a_new_day_revalues_only_the_new_day() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let harness = harness(facts.clone()).await;
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let rows_before = harness.rows(&account);
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());

    let tomorrow = facts.as_of + chrono::Duration::days(1);
    crate::utils::clock::set_frozen(as_of_instant(tomorrow, &facts.timezone));
    let stale = harness.coordinator.stale_accounts().unwrap();
    assert!(!stale.is_empty());
    assert!(stale.iter().all(|s| s.reason == StaleReason::DayAdvanced));

    let report = harness
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Revalue { from: tomorrow })
    );
    let rows = harness.rows(&account);
    assert_eq!(rows.last().unwrap().valuation_date, tomorrow);
    untouched_before(&rows_before, &rows, tomorrow);
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());
}

/// Every account's rows and lots equal those of a fresh run over `facts`.
async fn assert_matches_a_fresh_rebuild(live: &Harness, facts: &ScenarioFacts, label: &str) {
    let fresh = harness(facts.clone()).await;
    fresh
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    for account in facts.accounts.iter().filter(|a| !a.is_archived) {
        assert_eq!(
            normalized_valuations(live.rows(&account.id)),
            normalized_valuations(fresh.rows(&account.id)),
            "{label}: valuations of {}",
            account.id
        );
        assert_eq!(
            normalized_snapshots(live, &account.id),
            normalized_snapshots(&fresh, &account.id),
            "{label}: snapshots of {}",
            account.id
        );
        let incremental = live
            .lot_repo
            .get_all_lots_for_account(&account.id)
            .await
            .unwrap();
        let rebuilt = fresh
            .lot_repo
            .get_all_lots_for_account(&account.id)
            .await
            .unwrap();
        assert_eq!(
            format!("{:#?}", normalized_lots(incremental)),
            format!("{:#?}", normalized_lots(rebuilt)),
            "{label}: lots of {}",
            account.id
        );
    }
}

/// A split decides how every earlier close of its asset reads: editing one
/// revalues its holders from the beginning, not from the split's day.
#[tokio::test]
async fn a_split_edit_revalues_its_holders_from_the_beginning() {
    let scenario = scenario("EDGE-QT-04");
    let facts = scenario.facts();
    let live = harness(facts.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    let mut after = facts.clone();
    let split = after
        .activities
        .iter_mut()
        .find(|a| a.activity_type == "SPLIT")
        .expect("split");
    split.amount = Some(rust_decimal_macros::dec!(4));
    let split = split.clone();
    live.change_activities(Vec::new(), vec![split], &[], &facts.activities);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_matches_a_fresh_rebuild(&live, &after, "split edited").await;
}

/// An activity dated after today is left out of the fold; the day it comes
/// due, the account folds it rather than only valuing the new day.
#[tokio::test]
async fn a_future_activity_is_folded_when_its_day_comes() {
    let scenario = scenario("NOM-TRADE-01");
    let mut facts = scenario.facts();
    let mut deposit = facts
        .activities
        .iter()
        .find(|a| a.activity_type == "DEPOSIT")
        .expect("deposit")
        .clone();
    deposit.id = "scheduled-deposit".to_string();
    deposit.activity_date = as_of_instant(facts.as_of, &facts.timezone) + chrono::Duration::days(2);
    facts.activities.push(deposit);
    let live = harness(facts.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    let mut later = facts.clone();
    later.as_of = facts.as_of + chrono::Duration::days(3);
    crate::utils::clock::set_frozen(as_of_instant(later.as_of, &later.timezone));
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let account = &facts.accounts[0].id;
    assert!(
        matches!(plan_of(&report, account), Some(RebuildPlan::Refold { .. })),
        "{:?}",
        plan_of(&report, account)
    );
    assert_matches_a_fresh_rebuild(&live, &later, "scheduled deposit due").await;
}

#[tokio::test]
async fn a_backdated_edit_rewrites_from_its_day_only() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let live = harness(facts.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let first_run = crate::utils::clock::now();
    let rows_before = live.rows(&account);

    let mut edited = facts
        .activities
        .iter()
        .filter(|a| a.account_id == account)
        .max_by_key(|a| a.activity_date)
        .unwrap()
        .clone();
    edited.quantity = edited.quantity.map(|q| q * rust_decimal_macros::dec!(2));
    edited.amount = edited.amount.map(|a| a * rust_decimal_macros::dec!(2));
    let dirty_from = edited.activity_date.date_naive().pred_opt().unwrap();
    crate::utils::clock::set_frozen(first_run + chrono::Duration::hours(1));
    live.change_activities(Vec::new(), vec![edited.clone()], &[], &facts.activities);
    let report = live
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Refold { from: dirty_from })
    );
    untouched_before(&rows_before, &live.rows(&account), dirty_from);

    let mut after = facts.clone();
    if let Some(slot) = after.activities.iter_mut().find(|a| a.id == edited.id) {
        *slot = edited;
    }
    let fresh = harness(after).await;
    fresh
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        normalized_valuations(live.rows(&account)),
        normalized_valuations(fresh.rows(&account))
    );
    assert_eq!(
        format!(
            "{:#?}",
            normalized_lots(
                live.lot_repo
                    .get_all_lots_for_account(&account)
                    .await
                    .unwrap()
            )
        ),
        format!(
            "{:#?}",
            normalized_lots(
                fresh
                    .lot_repo
                    .get_all_lots_for_account(&account)
                    .await
                    .unwrap()
            )
        )
    );
}

#[tokio::test]
async fn a_deletion_refolds_from_the_deleted_day() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let harness = harness(facts.clone()).await;
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let removed = facts
        .activities
        .iter()
        .filter(|a| a.account_id == account)
        .max_by_key(|a| a.activity_date)
        .unwrap()
        .clone();
    harness.change_activities(
        Vec::new(),
        Vec::new(),
        std::slice::from_ref(&removed.id),
        &facts.activities,
    );
    let report = harness
        .coordinator
        .try_update_all(MarketSyncMode::None, &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        plan_of(&report, &account),
        Some(RebuildPlan::Refold {
            from: removed.activity_date.date_naive().pred_opt().unwrap()
        })
    );
}

#[tokio::test]
async fn failures_keep_the_markers_and_are_retried() {
    let scenario = scenario("NOM-TRADE-01");
    let harness = harness(scenario.facts()).await;
    harness.store.fail_next_persists(1);
    let report = harness
        .coordinator
        .run_job_with_retry(request(), &SilentObserver, RetryPolicy::immediate(3))
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());

    harness.store.fail_next_persists(5);
    let report = harness
        .coordinator
        .run_job_with_retry(
            PortfolioJobRequest {
                force_full: true,
                ..request()
            },
            &SilentObserver,
            RetryPolicy::immediate(2),
        )
        .await
        .unwrap();
    assert!(!report.failures.is_empty());
    assert!(report
        .failures
        .iter()
        .all(|f| f.code == "PROJECTION_FAILED"));
    assert!(
        !harness.projections.pending_markers().unwrap().is_empty(),
        "a failed run leaves its markers for the next one"
    );
}

#[tokio::test]
async fn a_new_profile_without_a_base_currency_has_nothing_to_run() {
    let mut facts = scenario("NOM-TRADE-01").facts();
    facts.accounts.clear();
    facts.activities.clear();
    facts.base_currency = String::new();
    let h = harness(facts).await;
    h.store.mark(MarkerScope::All, GENESIS);

    let report = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(
        !h.projections.pending_markers().unwrap().is_empty(),
        "the markers wait for the first run with accounts"
    );
}

#[tokio::test]
async fn accounts_without_a_base_currency_still_fail() {
    let mut facts = scenario("NOM-TRADE-01").facts();
    facts.base_currency = String::new();
    let h = harness(facts).await;
    h.store.mark(MarkerScope::All, GENESIS);

    let report = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    assert!(report.failures.iter().any(|f| f.code == "JOB_FAILED"));
}

#[tokio::test]
async fn concurrent_requests_run_one_after_another() {
    let scenario = scenario("NOM-TRADE-01");
    let harness = harness(scenario.facts()).await;
    let first = harness.coordinator.run_job(request(), &SilentObserver);
    let second = harness.coordinator.run_job(request(), &SilentObserver);
    let (first, second) = tokio::join!(first, second);
    let (first, second) = (first.unwrap(), second.unwrap());
    assert!(first.failures.is_empty() && second.failures.is_empty());
    // One of them did the work; the other found nothing stale.
    assert_eq!(
        [first.plans.is_empty(), second.plans.is_empty()]
            .iter()
            .filter(|empty| **empty)
            .count(),
        1
    );
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());
}

#[tokio::test]
async fn a_future_dated_only_account_projects_without_failing() {
    let scenario = scenario("NOM-TRADE-01");
    let mut facts = scenario.facts();
    let mut account = facts.accounts[0].clone();
    account.id = "acc-future".to_string();
    account.name = "Future".to_string();
    facts.accounts.push(account);
    let mut deposit = facts.activities[0].clone();
    deposit.id = "future-deposit".to_string();
    deposit.account_id = "acc-future".to_string();
    deposit.activity_type = "DEPOSIT".to_string();
    deposit.asset_id = None;
    deposit.quantity = None;
    deposit.unit_price = None;
    deposit.amount = Some(rust_decimal_macros::dec!(100));
    deposit.activity_date = as_of_instant(facts.as_of, &facts.timezone) + chrono::Duration::days(1);
    facts.activities.push(deposit);
    let harness = harness(facts).await;
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(harness.coordinator.stale_accounts().unwrap().is_empty());
}

#[tokio::test]
async fn an_out_of_policy_observed_snapshot_fails_only_its_account() {
    let scenario = scenario("NOM-OBS-01");
    let facts = scenario.facts();
    let holdings_account = facts
        .accounts
        .iter()
        .find(|a| a.tracking_mode == crate::accounts::TrackingMode::Holdings)
        .expect("holdings account")
        .id
        .clone();
    let harness = harness(facts).await;
    let bad_date = chrono::NaiveDate::from_ymd_opt(224, 7, 20).unwrap();
    harness
        .snapshot_repo
        .save_snapshots(&[manual_snapshot(&holdings_account, bad_date)])
        .await
        .unwrap();
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert_eq!(report.failures[0].account_id, holdings_account);
    assert_eq!(report.failures[0].code, "INVALID_SNAPSHOT_DATE");
    assert!(harness.rows(&holdings_account).is_empty());
    assert!(
        !harness.projections.pending_markers().unwrap().is_empty(),
        "the markers stay until the account can be projected"
    );
}

/// The scoped history the dashboard reads and the performance of `scope`.
async fn scope_reads(
    h: &Harness,
    scope: &[String],
) -> (
    Result<Vec<crate::portfolio::valuation::DailyAccountValuation>>,
    crate::portfolio::performance::PerformanceResult,
) {
    use crate::portfolio::performance::{
        PerformanceService, PerformanceServiceTrait, PerformanceSummaryProfile,
    };
    use crate::portfolio::valuation::{ValuationService, ValuationServiceTrait};
    let base_currency = h.base_currency.read().unwrap().clone();
    let history = ValuationService::new(
        h.valuation_repo.clone(),
        h.sources.clone(),
        h.lot_repo.clone(),
        h.timezone.clone(),
    )
    .get_historical_valuations_for_accounts("portfolio", scope, &base_currency, None, None)
    .await;
    let performance = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    )
    .calculate_performance_summary_for_accounts(
        "portfolio",
        scope,
        "",
        &Default::default(),
        &Default::default(),
        None,
        None,
        PerformanceSummaryProfile::Full,
    )
    .await
    .unwrap();
    (history, performance)
}

/// A benchmark asked to replay an account's money withholds its
/// money-weighted view, with its reason, when the account has none to
/// replay (here an unmatched transfer, or a scope that resolved to no
/// account): it is not the price return presented as what the account's
/// money would have earned.
#[tokio::test]
async fn a_benchmark_says_why_it_could_not_replay_the_accounts_money() {
    use crate::portfolio::performance::{
        PerformanceResult, PerformanceService, PerformanceServiceTrait,
    };
    use chrono::TimeZone;
    let replay = |facts: ScenarioFacts, accounts: Vec<String>| async move {
        let h = harness(facts).await;
        h.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        let day = |d| chrono::NaiveDate::from_ymd_opt(2025, 1, d);
        PerformanceService::new(
            h.base_currency.clone(),
            h.timezone.clone(),
            h.sources.clone(),
            h.valuation_repo.clone(),
            h.lot_repo.clone(),
            Arc::new(InMemorySettings::default()),
        )
        .calculate_symbol_performance_replayed("msft", day(2), day(16), &accounts)
        .await
        .unwrap()
    };
    let account = || vec!["acc-1".to_string()];
    let withheld_code = |result: &PerformanceResult| {
        result
            .returns
            .money_weighted
            .unavailable_reason_code
            .clone()
    };
    let facts = scenario("NOM-TRADE-01").facts();
    let replayed = replay(facts.clone(), account()).await;
    assert!(replayed.returns.money_weighted.period.is_some());

    // The account's first deposit is invested from the benchmark's close
    // before it, read from before the asked window; the price return and the
    // replay curve open on the account's first day.
    let mut earlier = facts.clone();
    let mut quote = earlier.quotes[0].clone();
    quote.id = "msft-before-the-window".to_string();
    quote.timestamp = chrono::Utc
        .with_ymd_and_hms(2024, 12, 31, 0, 0, 0)
        .single()
        .expect("valid date");
    earlier.quotes.push(quote);
    // A zero quote closer to the window must not shadow the positive close before it.
    let mut zero_quote = earlier.quotes[0].clone();
    zero_quote.id = "msft-zero-before-the-window".to_string();
    zero_quote.close = rust_decimal::Decimal::ZERO;
    zero_quote.open = rust_decimal::Decimal::ZERO;
    zero_quote.high = rust_decimal::Decimal::ZERO;
    zero_quote.low = rust_decimal::Decimal::ZERO;
    zero_quote.adjclose = rust_decimal::Decimal::ZERO;
    zero_quote.timestamp = chrono::Utc
        .with_ymd_and_hms(2025, 1, 1, 0, 0, 0)
        .single()
        .expect("valid date");
    earlier.quotes.push(zero_quote);
    let from_the_close_before = replay(earlier, account()).await;
    let opens = |result: &PerformanceResult, view: &str| {
        let series = match view {
            "twr" => &result.returns.twr.series,
            _ => &result.returns.money_weighted.series,
        };
        series.first().map(|point| point.date.to_string())
    };
    assert_eq!(
        opens(&from_the_close_before, "moneyWeighted").as_deref(),
        Some("2025-01-02")
    );
    // The asked start has no close, so the price return opens there on the
    // close before it, or on the first close when there is none.
    assert_eq!(
        opens(&from_the_close_before, "twr").as_deref(),
        Some("2025-01-02")
    );
    assert_eq!(opens(&replayed, "twr").as_deref(), Some("2025-01-03"));
    assert_eq!(
        opens(&replayed, "moneyWeighted").as_deref(),
        Some("2025-01-03")
    );

    // A scope that resolved to no account has nothing to replay either.
    let unresolved = replay(facts.clone(), Vec::new()).await;
    assert!(unresolved.returns.twr.period.is_some());
    assert_eq!(unresolved.returns.money_weighted.period, None);
    assert_eq!(
        withheld_code(&unresolved).as_deref(),
        Some("BENCHMARK_REPLAY_UNAVAILABLE")
    );

    let mut unmatched = facts;
    let mut transfer = unmatched
        .activities
        .iter()
        .find(|a| a.activity_type == "DEPOSIT")
        .expect("deposit")
        .clone();
    transfer.id = "unmatched-transfer".to_string();
    transfer.activity_type = "TRANSFER_IN".to_string();
    transfer.activity_date += chrono::Duration::days(5);
    unmatched.activities.push(transfer);
    let withheld = replay(unmatched, account()).await;
    assert!(
        withheld.returns.twr.period.is_some(),
        "the price return stays"
    );
    assert_eq!(withheld.returns.money_weighted.period, None);
    assert_eq!(
        withheld
            .returns
            .money_weighted
            .unavailable_reason_code
            .as_deref(),
        Some("BENCHMARK_REPLAY_UNAVAILABLE")
    );
}

/// Sharpe and Sortino measure the return above the risk-free rate set for the
/// base currency, read at each measurement: an account's, and a benchmark's
/// quoted in the base currency. A benchmark quoted in another has none, and
/// says why.
#[tokio::test]
async fn sharpe_and_sortino_measure_against_the_base_currencys_risk_free_rate() {
    use crate::portfolio::performance::{
        PerformanceResult, PerformanceService, PerformanceServiceTrait, RiskRatioNote,
    };
    use crate::settings::{SettingsServiceTrait, RISK_FREE_RATE_PERCENT_KEY};
    use chrono::TimeZone;

    let mut facts = scenario("NOM-TRADE-01").facts();
    // A year of weekly msft closes before the scenario's, rising and falling,
    // so the benchmark has a yearly return and ratios.
    let template = facts.quotes[0].clone();
    let first_week = chrono::Utc
        .with_ymd_and_hms(2024, 1, 5, 0, 0, 0)
        .single()
        .expect("valid date");
    for week in 0..52u32 {
        let mut quote = template.clone();
        quote.id = format!("msft-2024-week-{week}");
        quote.timestamp = first_week + chrono::Duration::weeks(week.into());
        quote.close = Decimal::from(80 + (week % 4) * 5 + week / 4);
        facts.quotes.push(quote);
    }
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let settings = Arc::new(InMemorySettings::default());
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        settings.clone(),
    );
    let day = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d);
    let end = day(2025, 1, 16);
    let msft = || {
        service.calculate_performance_history("symbol", "msft", day(2024, 1, 5), end, None, None)
    };
    let account = || {
        service.calculate_performance_history("account", "acc-1", day(2025, 1, 2), end, None, None)
    };
    let excess_over_volatility = |result: &PerformanceResult| {
        let annualized = result.returns.twr.annualized.expect("a year of closes");
        let rate = result.risk.risk_free_rate.unwrap_or_default();
        (annualized - rate) / result.risk.volatility.expect("closes that move")
    };

    // No rate: 0%, as before.
    let plain = msft().await.unwrap();
    assert_eq!(plain.risk.risk_free_rate, None);
    let sharpe = plain.risk.sharpe_ratio.expect("a year of closes");
    assert!((sharpe - excess_over_volatility(&plain)).abs() < dec!(0.000001));

    settings
        .set_setting_value(RISK_FREE_RATE_PERCENT_KEY, "4")
        .await
        .unwrap();

    // The base is CAD and msft is quoted in USD: the CAD rate says nothing
    // about what USD cash earns.
    let other = msft().await.unwrap();
    assert_eq!(other.risk.risk_free_rate, Some(dec!(0.04)));
    assert_eq!(other.risk.sharpe_ratio, None);
    assert_eq!(other.risk.sortino_ratio, None);
    assert_eq!(
        other.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::OtherCurrency)
    );
    assert_eq!(
        other.risk.sortino_unavailable_reason,
        Some(RiskRatioNote::OtherCurrency)
    );
    assert!(other.risk.calmar_ratio.is_some());
    // The account is measured in CAD, so it is asked to use the rate; two
    // weeks are too short for the ratios themselves.
    let held = account().await.unwrap();
    assert_eq!(held.risk.risk_free_rate, Some(dec!(0.04)));
    assert_eq!(
        held.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::UnderAYear)
    );

    // With a USD base, the rate is for msft's currency.
    *h.base_currency.write().unwrap() = "USD".to_string();
    let same = msft().await.unwrap();
    assert_eq!(same.risk.risk_free_rate, Some(dec!(0.04)));
    let sharpe = same.risk.sharpe_ratio.expect("a rate for msft's currency");
    assert!((sharpe - excess_over_volatility(&same)).abs() < dec!(0.000001));
    assert!(sharpe < plain.risk.sharpe_ratio.unwrap());
    assert!(same.risk.sortino_ratio < plain.risk.sortino_ratio);
}

#[tokio::test]
async fn risk_free_security_reads_only_stored_closes() {
    use crate::portfolio::performance::{
        PerformanceService, PerformanceServiceTrait, RiskRatioNote,
    };
    use crate::settings::{SettingsServiceTrait, RISK_FREE_ASSET_ID_KEY};
    use chrono::TimeZone;

    let mut facts = scenario("NOM-TRADE-01").facts();
    facts.base_currency = "USD".into();
    let foreign_account = facts.accounts[0].clone();
    let mut proxy = facts.assets[0].clone();
    proxy.id = "proxy".into();
    proxy.name = Some("Synthetic cash fund".into());
    proxy.quote_ccy = "USX".into();
    let mut benchmark = proxy.clone();
    benchmark.id = "benchmark".into();
    benchmark.quote_ccy = "USD".into();
    facts.assets.push(proxy);
    facts.assets.push(benchmark);
    let template = facts.quotes[0].clone();
    let first = chrono::Utc.with_ymd_and_hms(2024, 1, 3, 0, 0, 0).unwrap();
    for week in 0..56 {
        let timestamp = first + chrono::Duration::weeks(week);
        // A major-unit close among cent-denominated closes must keep its stored unit.
        let proxy_currency = if week == 1 { "USD" } else { "USX" };
        let proxy_close = if week == 1 { 1001 } else { (1000 + week) * 100 };
        for (asset_id, currency, close) in [
            ("proxy", proxy_currency, proxy_close),
            ("benchmark", "USD", 100 + week % 4 * 3 + week / 4),
        ] {
            let mut quote = template.clone();
            quote.id = format!("{asset_id}-{week}");
            quote.asset_id = asset_id.into();
            quote.currency = currency.into();
            quote.timestamp = timestamp;
            quote.close = Decimal::from(close);
            facts.quotes.push(quote);
        }
    }
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let settings = Arc::new(InMemorySettings::default());
    settings
        .set_setting_value(RISK_FREE_ASSET_ID_KEY, "proxy")
        .await
        .unwrap();
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        settings,
    );
    let end = chrono::NaiveDate::from_ymd_opt(2025, 1, 16);
    let account = service
        .calculate_performance_history("account", "acc-1", None, end, None, None)
        .await
        .unwrap();
    assert_eq!(
        account.risk.risk_free_asset.unwrap().name,
        "Synthetic cash fund"
    );
    // Both endpoints of the account's window are between stored closes.
    assert!(account.risk.risk_free_rate.unwrap() > Decimal::ZERO);
    // The account page measures this account in CAD. Its USD risk-free
    // security remains identified, but its return does not apply.
    let native = service
        .account_performance(&foreign_account, None, end, None)
        .await
        .unwrap();
    assert_eq!(native.scope.currency, "CAD");
    assert_eq!(native.risk.risk_free_asset.unwrap().id, "proxy");
    assert_eq!(native.risk.risk_free_rate, None);
    assert!(h.quote_service.take_symbol_fetches().is_empty());

    // An ordinary benchmark still uses its existing path, but the proxy is
    // never fetched for it, even when it opens on a carried close.
    let benchmark_start = first.date_naive().succ_opt();
    let benchmark = || {
        service.calculate_performance_history(
            "symbol",
            "benchmark",
            benchmark_start,
            end,
            None,
            None,
        )
    };
    let measured = benchmark().await.unwrap();
    assert_eq!(measured.period.start_date, benchmark_start);
    assert!(measured.risk.risk_free_rate.unwrap() > Decimal::ZERO);
    assert!(measured.risk.sharpe_volatility.unwrap() < dec!(0.5));
    assert!(measured.risk.sharpe_ratio.is_some());
    assert!(measured.risk.sortino_ratio.is_some());
    assert_eq!(h.quote_service.take_symbol_fetches(), ["benchmark"]);

    h.quote_service.fail_next_stored_daily_quotes();
    let failed = benchmark().await.unwrap();
    assert_eq!(failed.returns, measured.returns);
    assert_eq!(failed.risk.volatility, measured.risk.volatility);
    assert_eq!(failed.risk.max_drawdown, measured.risk.max_drawdown);
    assert_eq!(failed.risk.risk_free_asset, measured.risk.risk_free_asset);
    assert_eq!(failed.risk.risk_free_rate, None);
    assert_eq!(failed.risk.sharpe_ratio, None);
    assert_eq!(failed.risk.sortino_ratio, None);
    assert_eq!(
        failed.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(
        failed.risk.sortino_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(h.quote_service.take_symbol_fetches(), ["benchmark"]);

    *h.base_currency.write().unwrap() = "CAD".to_string();
    let other = benchmark().await.unwrap();
    assert_eq!(
        other.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::OtherCurrency)
    );
    assert_eq!(h.quote_service.take_symbol_fetches(), ["benchmark"]);
    *h.base_currency.write().unwrap() = "USD".to_string();

    // Replace two stored closes with prices in the wrong currency. A filled
    // series would hide the gap, and a fresh fetch must never repair it.
    let mut missing: Vec<_> = h
        .quote_service
        .all_quotes()
        .into_iter()
        .filter(|quote| quote.id == "proxy-52" || quote.id == "proxy-53")
        .collect();
    for quote in &mut missing {
        quote.currency = "EUR".into();
    }
    h.quote_service.add_quotes(missing);
    let missing = benchmark().await.unwrap();
    assert_eq!(
        missing.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(
        missing.risk.sortino_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(missing.risk.risk_free_rate, None);
    assert_eq!(h.quote_service.take_symbol_fetches(), ["benchmark"]);

    let short = service
        .calculate_performance_history("account", "acc-1", None, end, None, None)
        .await
        .unwrap();
    assert_eq!(
        short.risk.calmar_unavailable_reason,
        Some(RiskRatioNote::UnderAYear)
    );
    assert_eq!(
        short.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(
        short.risk.sortino_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    let day = chrono::NaiveDate::from_ymd_opt(2025, 1, 6);
    let one_day = service
        .calculate_performance_history("account", "acc-1", day, day, None, None)
        .await
        .unwrap();
    assert_eq!(
        one_day.risk.sharpe_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert_eq!(
        one_day.risk.sortino_unavailable_reason,
        Some(RiskRatioNote::RiskFreePricesMissing)
    );
    assert!(h.quote_service.take_symbol_fetches().is_empty());
    assert_eq!(h.quote_service.sync_calls(), 0);
}

/// A holdings account without a snapshot has not started: the portfolio
/// reads as it does without it, with no history gap and no mix of tracking
/// modes.
#[tokio::test]
async fn a_holdings_account_without_a_snapshot_changes_no_figure() {
    let mut facts = scenario("NOM-TRADE-01").facts();
    let others: Vec<String> = facts.accounts.iter().map(|a| a.id.clone()).collect();
    let mut unobserved = facts.accounts[0].clone();
    unobserved.id = "acc-unobserved".to_string();
    unobserved.tracking_mode = crate::accounts::TrackingMode::Holdings;
    facts.accounts.push(unobserved);
    let h = harness(facts).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let mut all = others.clone();
    all.push("acc-unobserved".to_string());

    let (history, performance) = scope_reads(&h, &all).await;
    let (reference_history, reference) = scope_reads(&h, &others).await;
    let values = |rows: Vec<crate::portfolio::valuation::DailyAccountValuation>| -> Vec<_> {
        rows.into_iter()
            .map(|r| (r.valuation_date, r.total_value_base))
            .collect()
    };
    assert_eq!(
        values(history.expect("history with the account")),
        values(reference_history.unwrap())
    );
    assert!(reference.returns.twr.period.is_some());
    assert_eq!(
        serde_json::to_value(&performance.returns).unwrap(),
        serde_json::to_value(&reference.returns).unwrap()
    );
    assert_eq!(
        performance.data_quality.warnings,
        reference.data_quality.warnings
    );
}

/// A holdings account with snapshots has started, whether or not it could be
/// projected: when its rows are missing (here an out-of-policy snapshot made
/// its rebuild fail), the scope's history is refused rather than read
/// without it (P-STRICT).
#[tokio::test]
async fn a_started_holdings_account_without_rows_is_not_left_out() {
    let facts = scenario("NOM-MIX-01").facts();
    let scope: Vec<String> = facts.accounts.iter().map(|a| a.id.clone()).collect();
    let h = harness(facts).await;
    let bad_date = chrono::NaiveDate::from_ymd_opt(224, 7, 20).unwrap();
    h.snapshot_repo
        .save_snapshots(&[manual_snapshot("acc-h", bad_date)])
        .await
        .unwrap();
    let report = h
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(h.rows("acc-h").is_empty());

    let (history, _) = scope_reads(&h, &scope).await;
    let error = history.expect_err("a history without acc-h");
    assert!(error.to_string().contains("count mismatch"), "{error}");
}

/// An account that cannot be projected keeps only its own markers: the
/// others are consumed, so later runs do not rebuild the healthy accounts
/// again, and a price change made meanwhile still reaches the failing
/// account once it is fixed, even when the fix marks it only from a later
/// day.
#[tokio::test]
async fn a_failing_account_holds_back_only_its_own_markers() {
    let scenario = scenario("NOM-MIX-01");
    let facts = scenario.facts();
    let holdings = "acc-h".to_string();
    let live = harness(facts.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    // A snapshot dated a month ahead (a typo) makes the account fail; the
    // store's triggers mark it from that day.
    let bad_date = facts.as_of + chrono::Duration::days(30);
    live.snapshot_repo
        .save_snapshots(&[manual_snapshot(&holdings, bad_date)])
        .await
        .unwrap();
    live.store
        .mark(MarkerScope::Account(holdings.clone()), bad_date);
    let pending_scopes = |live: &Harness| -> Vec<MarkerScope> {
        live.projections
            .pending_markers()
            .unwrap()
            .into_iter()
            .map(|m| m.scope)
            .collect()
    };
    let report = live
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert_eq!(report.failures[0].code, "INVALID_SNAPSHOT_DATE");
    assert_eq!(
        pending_scopes(&live),
        vec![MarkerScope::Account(holdings.clone())]
    );

    // Nothing changed: the healthy accounts are not rebuilt again.
    let report = live
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.plans.is_empty(), "{:?}", report.plans);

    // A price changes while the account is out: its holders are revalued
    // and the price marker is consumed.
    let template = facts
        .quotes
        .iter()
        .find(|q| q.timestamp.date_naive().to_string() == "2025-01-09")
        .expect("01-09 close")
        .clone();
    let changed = Quote {
        id: "late-quote".to_string(),
        timestamp: template.timestamp + chrono::Duration::days(1),
        close: template.close * rust_decimal_macros::dec!(1.5),
        ..template
    };
    live.add_quotes(vec![changed.clone()]);
    let report = live
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(!report.plans.is_empty());
    assert_eq!(
        pending_scopes(&live),
        vec![MarkerScope::Account(holdings.clone())]
    );

    // The typo is removed; the delete trigger marks the account only from
    // the bad day. It still catches up with the price change.
    live.snapshot_repo
        .delete_snapshots_for_account_and_dates(&holdings, &[bad_date])
        .await
        .unwrap();
    live.store
        .mark(MarkerScope::Account(holdings.clone()), bad_date);
    let report = live
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(pending_scopes(&live).is_empty());
    let mut after = facts.clone();
    after.quotes.push(changed);
    assert_matches_a_fresh_rebuild(&live, &after, "failing account fixed").await;
}

#[tokio::test]
async fn a_changed_transfer_leg_refolds_its_partner() {
    let scenario = scenario("NOM-TXF-01");
    let facts = scenario.facts();
    let (out, into) = transfer_legs(&facts);
    let harness = harness(facts.clone()).await;
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    // Only the sending account is marked; the pair brings the receiver in.
    harness.store.mark(
        MarkerScope::Account(out.account_id.clone()),
        out.activity_date.date_naive(),
    );
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(matches!(
        plan_of(&report, &into.account_id),
        Some(RebuildPlan::Refold { .. })
    ));
}

/// Settings this version reads but the engine does not compute: a profile
/// other than GENERIC.
const REFUSED_ACCOUNTING: &str =
    r#"{"accounting":{"costBasisMethod":"FIFO","costBasisProfile":"CANADA_ACB"}}"#;

#[tokio::test]
async fn unsupported_cost_basis_settings_fail_the_account() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let harness = harness(facts).await;
    harness.account_repo.set_meta(&account, REFUSED_ACCOUNTING);
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert_eq!(report.failures[0].code, "UNSUPPORTED_COST_BASIS");
    assert!(harness
        .lot_repo
        .get_all_lots_for_account(&account)
        .await
        .unwrap()
        .is_empty());
}

/// Engine rules R7.2: an account whose settings name WAC is computed, not
/// refused, its purchases pool (one lot, one disposal per sale), and its lot
/// and disposal rows record the method they were computed with.
#[tokio::test]
async fn an_account_set_to_wac_is_computed_and_its_rows_record_it() {
    let facts = scenario("NOM-CB-01").facts();
    let account = facts.accounts[0].id.clone();
    let harness = harness(facts).await;
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let lots = harness
        .lot_repo
        .get_all_lots_for_account(&account)
        .await
        .unwrap();
    let disposals = harness
        .lot_repo
        .get_lot_disposals_for_account(&account)
        .await
        .unwrap();
    assert_eq!((lots.len(), disposals.len()), (1, 2));
    assert!(lots.iter().all(|lot| lot.cost_basis_method == "WAC"));
    assert!(disposals.iter().all(|d| d.cost_basis_method == "WAC"));
}

/// Engine rules R7.2: accounts whose settings name LIFO or HIFO are computed,
/// each sale relieving the lots its method orders first, and their rows
/// record the method.
#[tokio::test]
async fn accounts_set_to_lifo_or_hifo_are_computed_and_their_rows_record_it() {
    // (fixture, method, lots, disposals, the lot sell-2 empties)
    for (fixture, method, lot_count, disposal_count, emptied) in [
        ("NOM-CB-02", "LIFO", 3, 2, "buy-3"),
        ("NOM-CB-03", "HIFO", 3, 3, "buy-2"),
    ] {
        let facts = scenario(fixture).facts();
        let account = facts.accounts[0].id.clone();
        let harness = harness(facts).await;
        let report = harness
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(
            report.failures.is_empty(),
            "{fixture}: {:?}",
            report.failures
        );
        let lots = harness
            .lot_repo
            .get_all_lots_for_account(&account)
            .await
            .unwrap();
        let disposals = harness
            .lot_repo
            .get_lot_disposals_for_account(&account)
            .await
            .unwrap();
        assert_eq!(
            (lots.len(), disposals.len()),
            (lot_count, disposal_count),
            "{fixture}"
        );
        assert!(
            lots.iter().all(|lot| lot.cost_basis_method == method),
            "{fixture}"
        );
        assert!(
            disposals.iter().all(|d| d.cost_basis_method == method),
            "{fixture}"
        );
        let emptied_lot = lots
            .iter()
            .find(|lot| lot.open_activity_id.as_deref() == Some(emptied))
            .unwrap_or_else(|| panic!("{fixture}: no lot for {emptied}"));
        assert!(emptied_lot.is_closed, "{fixture}: {emptied} still open");
    }
}

/// Runs EDGE-TXF-02 (acc-a transfers to acc-b) with acc-a's meta set to
/// `meta` and checks the job refuses acc-a alone, and folds it FIFO as acc-b's
/// transfer partner: acc-b's results are those of an all-FIFO run.
async fn assert_acc_a_refused_and_folded_fifo(meta: &str) {
    let facts = scenario("EDGE-TXF-02").facts();
    let baseline = harness(facts.clone()).await;
    baseline
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();

    let refused = harness(facts).await;
    refused.account_repo.set_meta("acc-a", meta);
    let report = refused
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert_eq!(
        report
            .failures
            .iter()
            .map(|f| (f.account_id.as_str(), f.code.as_str()))
            .collect::<Vec<_>>(),
        vec![("acc-a", "UNSUPPORTED_COST_BASIS")],
        "{meta}"
    );
    let rows = |h: &Harness| {
        let mut rows = h.rows("acc-b");
        for row in &mut rows {
            row.calculated_at = chrono::DateTime::<chrono::Utc>::MIN_UTC;
        }
        rows
    };
    assert!(!rows(&refused).is_empty());
    assert_eq!(rows(&refused), rows(&baseline), "{meta}");
}

/// Engine rules R7.2: an account set to a method the engine does not compute
/// fails alone; folded as a transfer partner it folds FIFO.
#[tokio::test]
async fn a_refused_transfer_partner_folds_fifo() {
    assert_acc_a_refused_and_folded_fifo(REFUSED_ACCOUNTING).await;
}

/// Engine rules R7.2: settings this version cannot read (a code it does not
/// know, an entry that is not an object) are refused the same way: never read
/// as the defaults, and never failing another account.
#[tokio::test]
async fn an_account_whose_settings_cannot_be_read_fails_alone() {
    for meta in [
        r#"{"accounting":{"costBasisMethod":"ACB"}}"#,
        r#"{"accounting":"LIFO"}"#,
    ] {
        assert_acc_a_refused_and_folded_fifo(meta).await;
    }
}

#[tokio::test]
async fn explicitly_requested_archived_accounts_are_rebuilt() {
    let scenario = scenario("NOM-TXF-01");
    let mut facts = scenario.facts();
    let (_, into) = transfer_legs(&facts);
    let archived = into.account_id.clone();
    facts
        .accounts
        .iter_mut()
        .find(|a| a.id == archived)
        .unwrap()
        .is_archived = true;
    let harness = harness(facts).await;
    let report = harness
        .coordinator
        .run_job(
            PortfolioJobRequest {
                account_ids: Some(vec![archived.clone()]),
                force_full: true,
                ..request()
            },
            &SilentObserver,
        )
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert!(report.account_ids.contains(&archived));
}

#[tokio::test]
async fn rejected_activities_are_stored_for_the_read_path() {
    let scenario = scenario("EDGE-DRIP-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let harness = harness(facts).await;
    let report = harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    let rejected: Vec<_> = harness
        .projections
        .activity_issues(std::slice::from_ref(&account))
        .unwrap()
        .into_iter()
        .filter(|issue| issue.kind == ActivityIssueKind::Rejected)
        .collect();
    assert_eq!(rejected.len(), 1, "{rejected:?}");
    assert_eq!(rejected[0].activity_id, "drip-1");
}

/// The health check reads what the fold decided: an oversell (EDGE-POS-04),
/// a row without an amount (NOM-CASH-04), and the FX directions that
/// disagree (EDGE-FX-10).
#[tokio::test]
async fn the_health_view_reports_the_engine_decisions() {
    use crate::portfolio::coordinator::ProjectionFreshnessTrait;
    let kinds = |id: &str| {
        let id = id.to_string();
        async move {
            let harness = harness(scenario(&id).facts()).await;
            let report = harness
                .coordinator
                .run_job(request(), &SilentObserver)
                .await
                .unwrap();
            assert!(report.failures.is_empty(), "{:?}", report.failures);
            let mut kinds: Vec<(String, ActivityIssueKind)> = harness
                .coordinator
                .activity_issues()
                .unwrap()
                .into_iter()
                .map(|issue| {
                    if matches!(
                        issue.kind,
                        ActivityIssueKind::Oversold | ActivityIssueKind::MissingAmount
                    ) {
                        assert!(issue.reason.is_some(), "stored activity reason: {issue:?}");
                    }
                    (issue.activity_id, issue.kind)
                })
                .collect();
            kinds.sort_by(|a, b| a.0.cmp(&b.0));
            (kinds, harness.coordinator.fx_conflicts().unwrap())
        }
    };
    let (oversold, _) = kinds("EDGE-POS-04").await;
    assert!(
        oversold
            .iter()
            .any(|(_, kind)| *kind == ActivityIssueKind::Oversold),
        "{oversold:?}"
    );
    let (no_amount, _) = kinds("NOM-CASH-04").await;
    assert!(
        no_amount
            .iter()
            .any(|(_, kind)| *kind == ActivityIssueKind::MissingAmount),
        "{no_amount:?}"
    );
    let (_, conflicts) = kinds("EDGE-FX-10").await;
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].days, 1);
}

fn manual_snapshot(account_id: &str, date: chrono::NaiveDate) -> AccountStateSnapshot {
    AccountStateSnapshot {
        id: format!("{account_id}_{date}"),
        account_id: account_id.to_string(),
        snapshot_date: date,
        base_currency: None,
        source: SnapshotSource::ManualEntry,
        ..AccountStateSnapshot::default()
    }
}

fn transfer_legs(
    facts: &ScenarioFacts,
) -> (crate::activities::Activity, crate::activities::Activity) {
    let out = facts
        .activities
        .iter()
        .find(|a| a.activity_type == "TRANSFER_OUT")
        .expect("transfer out")
        .clone();
    let into = facts
        .activities
        .iter()
        .find(|a| a.activity_type == "TRANSFER_IN" && a.source_group_id == out.source_group_id)
        .expect("paired transfer in")
        .clone();
    (out, into)
}

#[tokio::test]
async fn manual_snapshots_survive_a_rebuild() {
    let scenario = scenario("NOM-TRADE-01");
    let facts = scenario.facts();
    let account = facts.accounts[0].id.clone();
    let manual_date = facts.as_of - chrono::Duration::days(1);
    let harness = harness(facts).await;
    harness
        .snapshot_repo
        .save_snapshots(&[manual_snapshot(&account, manual_date)])
        .await
        .unwrap();
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    let snapshots = harness
        .snapshot_repo
        .get_snapshots_by_account(&account, None, None)
        .unwrap();
    assert!(snapshots
        .iter()
        .any(|s| s.snapshot_date == manual_date && s.source == SnapshotSource::ManualEntry));
    assert!(snapshots
        .iter()
        .any(|s| s.source == SnapshotSource::Calculated));
}

#[tokio::test]
async fn one_run_refolds_and_revalues_different_accounts_like_a_fresh_rebuild() {
    // acc-b's deposit changes (acc-b and its transfer partner acc-a refold)
    // while a new close revalues the holdings account acc-h from 01-10: one
    // job writes both kinds, in windows cut at each account's first day.
    let scenario = scenario("NOM-MIX-01");
    let before = scenario.facts();
    let mut after = before.clone();
    let deposit = after
        .activities
        .iter_mut()
        .find(|a| a.id == "dep-2")
        .expect("dep-2");
    deposit.amount = deposit
        .amount
        .map(|amount| amount + rust_decimal_macros::dec!(100));
    let edited: Vec<Activity> = vec![deposit.clone()];
    let template = before
        .quotes
        .iter()
        .find(|q| q.asset_id == "aapl" && q.timestamp.date_naive().to_string() == "2025-01-09")
        .expect("aapl close on 01-09")
        .clone();
    let late = Quote {
        id: "aapl-2025-01-10".to_string(),
        timestamp: template.timestamp + chrono::Duration::days(1),
        close: rust_decimal_macros::dec!(109),
        ..template
    };
    let revalued_from = late.timestamp.date_naive();
    after.quotes.push(late.clone());

    for cadence in [
        WindowCadence::Days(2),
        WindowCadence::Days(3),
        WindowCadence::Year,
    ] {
        let live = harness_with(before.clone(), cadence).await;
        live.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        live.change_activities(Vec::new(), edited.clone(), &[], &before.activities);
        live.add_quotes(vec![late.clone()]);
        let report = live
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        assert!(
            report.failures.is_empty(),
            "{cadence:?}: {:?}",
            report.failures
        );
        for account in ["acc-a", "acc-b"] {
            assert!(
                matches!(plan_of(&report, account), Some(RebuildPlan::Refold { .. })),
                "{cadence:?}: {account} refolds"
            );
        }
        assert_eq!(
            plan_of(&report, "acc-h"),
            Some(RebuildPlan::Revalue {
                from: revalued_from
            }),
            "{cadence:?}"
        );

        let fresh = harness_with(after.clone(), cadence).await;
        fresh
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        for account in ["acc-a", "acc-b", "acc-h"] {
            assert_eq!(
                normalized_valuations(live.rows(account)),
                normalized_valuations(fresh.rows(account)),
                "{cadence:?}: valuations of {account}"
            );
        }
    }
}

#[tokio::test]
async fn an_fx_rate_revalues_from_its_previous_observation_and_refolds_only_later_activity() {
    // USD/CAD is observed daily to 01-08, then on 01-13. A rate for 01-11 is
    // the nearest one for 01-10 too (and 01-12), so every account revalues
    // from 01-09; acc-1 sells (converting USD) on 01-10 and refolds, acc-2's
    // only activity is its 01-02 deposit, so it just revalues.
    let day = |d: u32| NaiveDate::from_ymd_opt(2025, 1, d).unwrap();
    let mut before = scenario("NOM-FX-01").facts();
    before
        .fx_rates
        .retain(|r| !(day(9)..=day(12)).contains(&r.timestamp.date_naive()));
    let mut second = before.accounts[0].clone();
    second.id = "acc-2".to_string();
    second.name = "CAD savings".to_string();
    before.accounts.push(second);
    let mut deposit = before
        .activities
        .iter()
        .find(|a| a.id == "dep-1")
        .expect("dep-1")
        .clone();
    deposit.id = "dep-2".to_string();
    deposit.account_id = "acc-2".to_string();
    before.activities.push(deposit);

    let mut rate = before
        .fx_rates
        .iter()
        .find(|r| r.timestamp.date_naive() == day(8))
        .expect("01-08 rate")
        .clone();
    rate.timestamp += chrono::Duration::days(3);
    rate.rate = rust_decimal_macros::dec!(1.50);
    let mut after = before.clone();
    after.fx_rates.push(rate.clone());

    let live = harness(before.clone()).await;
    live.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    live.fx_repo.add_rates(vec![rate.clone()]);
    live.store.mark(MarkerScope::Fx(rate.id.clone()), day(11));
    let report = live
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(
        plan_of(&report, "acc-1"),
        Some(RebuildPlan::Refold { from: day(9) })
    );
    assert_eq!(
        plan_of(&report, "acc-2"),
        Some(RebuildPlan::Revalue { from: day(9) })
    );

    let fresh = harness(after).await;
    fresh
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .unwrap();
    for account in ["acc-1", "acc-2"] {
        assert_eq!(
            normalized_valuations(live.rows(account)),
            normalized_valuations(fresh.rows(account)),
            "valuations of {account}"
        );
    }
    let realized = |disposals: Vec<crate::lots::LotDisposal>| -> Vec<(String, String)> {
        disposals
            .into_iter()
            .map(|d| (d.disposal_activity_id, d.realized_pnl_base))
            .collect()
    };
    assert_eq!(
        realized(
            live.lot_repo
                .get_lot_disposals_for_account("acc-1")
                .await
                .unwrap()
        ),
        realized(
            fresh
                .lot_repo
                .get_lot_disposals_for_account("acc-1")
                .await
                .unwrap()
        )
    );
}

// ------------------------------------------------------------- app parity

/// What every app path must reproduce: one kernel run over all of a
/// scenario's facts (no window, no scope, no sparse read), stored through
/// the same row mappings the coordinator writes with.
struct Reference {
    valuations: BTreeMap<String, Vec<crate::portfolio::valuation::DailyAccountValuation>>,
    lots: BTreeMap<String, Vec<crate::lots::LotRecord>>,
    disposals: BTreeMap<String, Vec<crate::lots::LotDisposal>>,
    resolved: persist::Resolved,
    rejected: BTreeSet<engine::model::ActivityId>,
}

fn reference(harness: &Harness, facts: &ScenarioFacts) -> Reference {
    use crate::portfolio::snapshot::snapshot_date_requires_remediation;
    let quotes: Vec<engine::model::RawQuote> = harness
        .quote_service
        .get_all_historical_quotes()
        .unwrap()
        .into_values()
        .flatten()
        .map(|(_, quote)| facts::raw_quote(&quote))
        .collect();
    let mut observed = Vec::new();
    for account in facts
        .accounts
        .iter()
        .filter(|a| a.tracking_mode == crate::accounts::TrackingMode::Holdings)
    {
        for snapshot in harness
            .snapshot_repo
            .get_snapshots_by_account(&account.id, None, None)
            .unwrap()
            .iter()
            .filter(|s| {
                s.source != SnapshotSource::Calculated
                    && !snapshot_date_requires_remediation(s.snapshot_date, facts.as_of)
            })
        {
            observed.push(facts::raw_observed_snapshot(snapshot));
        }
    }
    let loaded = facts::LoadedFacts {
        scope: Vec::new(),
        raw: engine::model::RawFacts {
            policy: engine::model::Policy::new(
                engine::model::Currency::parse(&facts.base_currency).unwrap(),
                facts.timezone.parse().unwrap_or(chrono_tz::Tz::UTC),
                facts.as_of,
            ),
            // Each account folds by the method its settings name, as the job
            // reads them (engine rules R7.2).
            accounts: facts
                .accounts
                .iter()
                .map(|account| engine::model::RawAccount {
                    cost_basis_method: Some(
                        account
                            .accounting_settings()
                            .unwrap()
                            .cost_basis_method
                            .as_str()
                            .to_string(),
                    ),
                    ..facts::raw_account(account)
                })
                .collect(),
            assets: facts.assets.iter().map(facts::raw_asset).collect(),
            activities: facts.activities.iter().map(facts::raw_activity).collect(),
            quotes,
            fx_rates: facts.fx_rates.iter().map(facts::raw_fx_rate).collect(),
            observed_snapshots: observed,
        },
        fx_pairs: BTreeMap::new(),
        invalid_snapshot_dates: Vec::new(),
        unsupported_accounts: Vec::new(),
        base_currency: facts.base_currency.clone(),
        timezone: facts.timezone.clone(),
        as_of: facts.as_of,
    };
    let resolved = persist::resolve(&loaded).unwrap();
    let fx = engine::FxResolver {
        surface: &resolved.surfaces.fx,
        policy: resolved.facts.policy(),
    };
    let range = resolved.range();
    let bundle = engine::project(&resolved.ledger, &resolved.facts, &fx, None, range).unwrap();
    let series = engine::value(&engine::ValueInputs {
        resolved: engine::Resolved {
            facts: &resolved.facts,
            ledger: &resolved.ledger,
            surfaces: &resolved.surfaces,
            range,
        },
        bundle: &bundle,
        lots: None,
    });
    let records = engine::lot_records(&bundle, &resolved.facts, &fx);
    let mut valuations = BTreeMap::new();
    let mut lots = BTreeMap::new();
    let mut disposals = BTreeMap::new();
    for account in facts.accounts.iter().filter(|a| !a.is_archived) {
        let id = engine::model::AccountId::new(account.id.as_str());
        valuations.insert(
            account.id.clone(),
            series
                .get(&id)
                .map(|s| persist::valuation_rows(s, &account.id, &facts.base_currency))
                .unwrap_or_default(),
        );
        lots.insert(
            account.id.clone(),
            persist::lot_rows(&resolved, records.clone(), &account.id),
        );
        let own: Vec<&engine::model::LotDisposal> = bundle
            .disposals
            .iter()
            .filter(|d| d.account == id)
            .collect();
        disposals.insert(
            account.id.clone(),
            persist::disposal_rows(&resolved, &own, &account.id),
        );
    }
    let rejected = bundle.rejected_activities();
    Reference {
        valuations,
        lots,
        disposals,
        resolved,
        rejected,
    }
}

fn normalized_disposals(mut rows: Vec<crate::lots::LotDisposal>) -> Vec<crate::lots::LotDisposal> {
    for row in &mut rows {
        row.created_at.clear();
    }
    rows.sort_by(|a, b| a.id.cmp(&b.id));
    rows
}

/// The first difference between two row lists, field by field.
fn first_difference<T: serde::Serialize>(app: &[T], kernel: &[T]) -> Option<String> {
    let app: Vec<serde_json::Value> = app
        .iter()
        .map(|r| serde_json::to_value(r).unwrap())
        .collect();
    let kernel: Vec<serde_json::Value> = kernel
        .iter()
        .map(|r| serde_json::to_value(r).unwrap())
        .collect();
    for (index, (a, k)) in app.iter().zip(&kernel).enumerate() {
        if a == k {
            continue;
        }
        let fields: Vec<String> = a
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, value)| k.get(key.as_str()) != Some(value))
            .map(|(key, value)| format!("{key}: app {value} kernel {}", k[key.as_str()]))
            .collect();
        let at = a
            .get("valuation_date")
            .or_else(|| a.get("id"))
            .cloned()
            .unwrap_or_default();
        return Some(format!("row {index} ({at}): {}", fields.join(", ")));
    }
    (app.len() != kernel.len()).then(|| format!("{} rows, kernel {}", app.len(), kernel.len()))
}

/// Where the stored projection of `accounts` differs from the reference.
async fn stored_differences(
    harness: &Harness,
    reference: &Reference,
    accounts: &[String],
    label: &str,
) -> Vec<String> {
    let mut found = Vec::new();
    for account in accounts {
        let mut note = |what: &str, difference: Option<String>| {
            if let Some(difference) = difference {
                found.push(format!("{label}: {what} of {account}: {difference}"));
            }
        };
        note(
            "valuations",
            first_difference(
                &normalized_valuations(harness.rows(account)),
                &normalized_valuations(reference.valuations[account].clone()),
            ),
        );
        let stored = harness
            .lot_repo
            .get_all_lots_for_account(account)
            .await
            .unwrap();
        note(
            "lots",
            first_difference(
                &normalized_lots(stored),
                &normalized_lots(reference.lots[account].clone()),
            ),
        );
        let stored = harness
            .lot_repo
            .get_lot_disposals_for_account(account)
            .await
            .unwrap();
        note(
            "disposals",
            first_difference(
                &normalized_disposals(stored),
                &normalized_disposals(reference.disposals[account].clone()),
            ),
        );
    }
    found
}

/// Where the read path's performance differs from the kernel's over the
/// reference.
async fn read_differences(
    harness: &Harness,
    reference: &Reference,
    accounts: &[String],
    label: &str,
) -> Vec<String> {
    use crate::portfolio::performance::{
        from_kernel, PerformanceService, PerformanceServiceTrait, PerformanceSummaryProfile,
    };
    let service = PerformanceService::new(
        harness.base_currency.clone(),
        harness.timezone.clone(),
        harness.sources.clone(),
        harness.valuation_repo.clone(),
        harness.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    let all_rows: Vec<_> = reference.valuations.values().flatten().cloned().collect();
    let series = rows::stored_series(&all_rows);
    let lot_rows: Vec<_> = reference.lots.values().flatten().cloned().collect();
    let lots = rows::stored_lots(&lot_rows);
    let disposal_rows: Vec<_> = reference.disposals.values().flatten().cloned().collect();
    let disposals = rows::stored_disposals(&disposal_rows);
    let range = reference.resolved.range();
    let inputs = engine::measure_inputs(
        &engine::Resolved {
            facts: &reference.resolved.facts,
            ledger: &reference.resolved.ledger,
            surfaces: &reference.resolved.surfaces,
            range,
        },
        &series,
        &lots,
        &disposals,
        &reference.rejected,
        engine::MeasureProfile::Full,
    );
    let mut found = Vec::new();
    let mut compare = |what: String,
                       read: crate::errors::Result<
        crate::portfolio::performance::PerformanceResult,
    >,
                       kernel: std::result::Result<
        engine::model::PerformanceResult,
        engine::EngineError,
    >| {
        let difference = match (read, kernel) {
            (Ok(read), Ok(kernel)) => {
                let read = serde_json::to_value(&read).unwrap();
                let kernel = serde_json::to_value(from_kernel(kernel)).unwrap();
                (read != kernel).then(|| {
                    let keys: Vec<String> = read
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(key, value)| kernel.get(key.as_str()) != Some(value))
                        .map(|(key, value)| {
                            let short = |v: &serde_json::Value| {
                                v.to_string().chars().take(160).collect::<String>()
                            };
                            format!(
                                "{key}: read {} kernel {}",
                                short(value),
                                short(&kernel[key.as_str()])
                            )
                        })
                        .collect();
                    keys.join("; ")
                })
            }
            (Err(_), Err(_)) => None,
            (read, kernel) => Some(format!(
                "read {:?}, kernel {:?}",
                read.map(|_| ()),
                kernel.map(|_| ())
            )),
        };
        if let Some(difference) = difference {
            found.push(format!("{label}: {what}: {difference}"));
        }
    };
    let modes = std::collections::HashMap::new();
    let types = std::collections::HashMap::new();
    let window = engine::Window::default();
    let full = engine::MeasureProfile::Full;
    for account in accounts {
        let id = engine::model::AccountId::new(account.as_str());
        compare(
            format!("summary of {account}"),
            service
                .calculate_performance_summary(
                    "account",
                    account,
                    None,
                    None,
                    None,
                    None,
                    PerformanceSummaryProfile::Full,
                )
                .await,
            engine::measure_account(&inputs, &id, window, full, false),
        );
        compare(
            format!("history of {account}"),
            service
                .calculate_performance_history("account", account, None, None, None, None)
                .await,
            engine::measure_account(&inputs, &id, window, full, true),
        );
        compare(
            format!("scope of {account}"),
            service
                .calculate_performance_summary_for_accounts(
                    account,
                    std::slice::from_ref(account),
                    "",
                    &modes,
                    &types,
                    None,
                    None,
                    PerformanceSummaryProfile::Full,
                )
                .await,
            engine::measure_scope(
                &inputs,
                account,
                std::slice::from_ref(&id),
                window,
                full,
                false,
            ),
        );
    }
    if accounts.len() > 1 {
        let scope: Vec<engine::model::AccountId> = accounts
            .iter()
            .map(|a| engine::model::AccountId::new(a.as_str()))
            .collect();
        let bounded = engine::Window {
            start: range.end.checked_sub_signed(chrono::Duration::days(7)),
            end: Some(range.end),
        };
        for (profile, kernel_profile, period) in [
            (PerformanceSummaryProfile::Full, full, window),
            (
                PerformanceSummaryProfile::Summary,
                engine::MeasureProfile::Summary,
                bounded,
            ),
            (
                PerformanceSummaryProfile::Dashboard,
                engine::MeasureProfile::Dashboard,
                bounded,
            ),
        ] {
            compare(
                format!("portfolio {profile:?}"),
                service
                    .calculate_performance_summary_for_accounts(
                        "portfolio",
                        accounts,
                        "",
                        &modes,
                        &types,
                        period.start,
                        period.end,
                        profile,
                    )
                    .await,
                engine::measure_scope(&inputs, "portfolio", &scope, period, kernel_profile, false),
            );
        }
    }
    found
}

/// Where the app's answer differs from one kernel run over all the facts:
/// at every window cadence (a boundary every day included), when one account
/// is rebuilt on its own, and when performance is read back.
async fn app_differences(facts: &ScenarioFacts, label: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut reference = None;
    for cadence in [
        WindowCadence::Days(1),
        WindowCadence::Days(2),
        WindowCadence::Year,
    ] {
        let harness = harness_with(facts.clone(), cadence).await;
        let report = harness
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        let failed: BTreeSet<&str> = report
            .failures
            .iter()
            .map(|f| f.account_id.as_str())
            .collect();
        let accounts: Vec<String> = facts
            .accounts
            .iter()
            .filter(|a| !a.is_archived && !failed.contains(a.id.as_str()))
            .map(|a| a.id.clone())
            .collect();
        let reference = reference.get_or_insert_with(|| self::reference(&harness, facts));
        found.extend(
            stored_differences(
                &harness,
                reference,
                &accounts,
                &format!("{label} {cadence:?}"),
            )
            .await,
        );
        if matches!(cadence, WindowCadence::Year) {
            found.extend(
                read_differences(&harness, reference, &accounts, &format!("{label} read")).await,
            );
            for account in &accounts {
                let alone = harness_with(facts.clone(), WindowCadence::Year).await;
                let request = PortfolioJobRequest {
                    account_ids: Some(vec![account.clone()]),
                    ..request()
                };
                alone
                    .coordinator
                    .run_job(request, &SilentObserver)
                    .await
                    .unwrap();
                found.extend(
                    stored_differences(
                        &alone,
                        reference,
                        std::slice::from_ref(account),
                        &format!("{label} {account} alone"),
                    )
                    .await,
                );
            }
        }
    }
    found
}

#[tokio::test]
async fn the_app_matches_one_kernel_run_on_every_scenario() {
    let mut compared = 0;
    let mut found = Vec::new();
    for scenario in load_all_scenarios()
        .into_iter()
        .filter(|s| !s.has_marker(crate::test_support::scenario::Marker::S))
    {
        found.extend(app_differences(&scenario.facts(), &scenario.id).await);
        compared += 1;
    }
    assert!(
        found.is_empty(),
        "{} differences:\n{}",
        found.len(),
        found.join("\n")
    );
    assert!(compared > 100, "only {compared} scenarios compared");
}

#[tokio::test]
async fn the_app_matches_one_kernel_run_on_generated_scenarios() {
    let mut found = Vec::new();
    for (seed, yaml) in crate::test_support::generate::scenario_yamls().enumerate() {
        let scenario: Scenario =
            serde_yaml::from_str(&yaml).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        scenario
            .validate()
            .unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        found.extend(app_differences(&scenario.facts(), &scenario.id).await);
    }
    assert!(
        found.is_empty(),
        "{} differences:\n{}",
        found.len(),
        found.join("\n")
    );
}

/// Valuation rows whose history reads hold their thread until another task
/// has run. On a runtime's only async worker that task could not run, so the
/// read would wait out its timeout instead.
struct GatedValuations {
    inner: Arc<dyn ValuationRepositoryTrait>,
    started: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    released_in_time: std::sync::atomic::AtomicBool,
}

impl GatedValuations {
    fn new(
        inner: Arc<dyn ValuationRepositoryTrait>,
    ) -> (
        Arc<Self>,
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let gate = Arc::new(Self {
            inner,
            started: std::sync::Mutex::new(Some(started_tx)),
            release: std::sync::Mutex::new(release_rx),
            released_in_time: std::sync::atomic::AtomicBool::new(false),
        });
        (gate, started_rx, release_tx)
    }

    fn hold(&self) {
        let Some(started) = self.started.lock().unwrap().take() else {
            return;
        };
        let _ = started.send(());
        let released = self
            .release
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5))
            .is_ok();
        self.released_in_time
            .store(released, std::sync::atomic::Ordering::SeqCst);
    }

    /// Ends the wait of a releaser whose read never reached the rows.
    fn close(&self) {
        self.started.lock().unwrap().take();
    }

    fn released_in_time(&self) -> bool {
        self.released_in_time
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait]
impl ValuationRepositoryTrait for GatedValuations {
    async fn replace_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
        valuation_records: &[crate::portfolio::valuation::DailyAccountValuation],
    ) -> Result<()> {
        self.inner
            .replace_valuations_for_account(account_id, since_date, valuation_records)
            .await
    }

    fn get_historical_valuations(
        &self,
        account_id: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<crate::portfolio::valuation::DailyAccountValuation>> {
        self.hold();
        self.inner
            .get_historical_valuations(account_id, start_date, end_date)
    }

    fn get_historical_valuations_for_accounts(
        &self,
        account_ids: &[String],
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<crate::portfolio::valuation::DailyAccountValuation>> {
        self.hold();
        self.inner
            .get_historical_valuations_for_accounts(account_ids, start_date, end_date)
    }

    async fn delete_valuations_for_account(
        &self,
        account_id: &str,
        since_date: Option<NaiveDate>,
    ) -> Result<()> {
        self.inner
            .delete_valuations_for_account(account_id, since_date)
            .await
    }

    fn get_latest_valuations(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<crate::portfolio::valuation::DailyAccountValuation>> {
        self.inner.get_latest_valuations(account_ids)
    }

    fn get_valuations_on_date(
        &self,
        account_ids: &[String],
        date: NaiveDate,
    ) -> Result<Vec<crate::portfolio::valuation::DailyAccountValuation>> {
        self.inner.get_valuations_on_date(account_ids, date)
    }

    fn get_accounts_with_negative_balance(
        &self,
        account_ids: &[String],
    ) -> Result<Vec<crate::portfolio::valuation::NegativeBalanceInfo>> {
        self.inner.get_accounts_with_negative_balance(account_ids)
    }
}

/// Releases the gated read once it has started. This task needs the async
/// worker the read would hold if it ran there.
fn release_when_started(
    started: tokio::sync::oneshot::Receiver<()>,
    release: std::sync::mpsc::Sender<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if started.await.is_ok() {
            let _ = release.send(());
        }
    })
}

/// A 4% risk-free rate whose read waits at `gate`, to see where it runs.
struct GatedSettings(Arc<GatedValuations>);

#[async_trait]
impl crate::settings::SettingsServiceTrait for GatedSettings {
    fn get_settings(&self) -> Result<crate::settings::Settings> {
        self.0.hold();
        Ok(crate::settings::Settings {
            risk_free_rate_percent: Some("4".into()),
            ..crate::settings::Settings::default()
        })
    }
    async fn update_settings(&self, _: &crate::settings::SettingsUpdate) -> Result<()> {
        unimplemented!("performance reads write no settings")
    }
    fn get_base_currency(&self) -> Result<Option<String>> {
        unimplemented!("performance reads take the shared base currency")
    }
    fn is_auto_update_check_enabled(&self) -> Result<bool> {
        unimplemented!("not a performance setting")
    }
    fn is_sync_enabled(&self) -> Result<bool> {
        unimplemented!("not a performance setting")
    }
    fn get_setting_value(&self, _: &str) -> Result<Option<String>> {
        unimplemented!("performance reads take a settings snapshot")
    }
    async fn set_setting_value(&self, _: &str, _: &str) -> Result<()> {
        unimplemented!("performance reads write no settings")
    }
}

/// The risk-free rate is a stored setting: an account's and a benchmark's
/// full read take it off the async worker, as they do the rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn the_risk_free_rate_is_read_off_the_async_worker() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let day = |d| chrono::NaiveDate::from_ymd_opt(2025, 1, d);
    for read in ["account", "symbol", "replayed benchmark"] {
        let harness = harness(scenario("NOM-TRADE-01").facts()).await;
        harness
            .coordinator
            .run_job(request(), &SilentObserver)
            .await
            .expect("projection");
        let (gate, started, release) = GatedValuations::new(harness.valuation_repo.clone());
        let service = PerformanceService::new(
            harness.base_currency.clone(),
            harness.timezone.clone(),
            harness.sources.clone(),
            harness.valuation_repo.clone(),
            harness.lot_repo.clone(),
            Arc::new(GatedSettings(gate.clone())),
        );

        let task = tokio::spawn(async move {
            let result = match read {
                "account" => {
                    service
                        .calculate_performance_history("account", "acc-1", None, None, None, None)
                        .await
                }
                "symbol" => {
                    service
                        .calculate_performance_history(
                            "symbol",
                            "msft",
                            day(2),
                            day(16),
                            None,
                            None,
                        )
                        .await
                }
                _ => {
                    service
                        .calculate_symbol_performance_replayed(
                            "msft",
                            day(2),
                            day(16),
                            &["acc-1".to_string()],
                        )
                        .await
                }
            };
            result.map(|result| result.risk.risk_free_rate)
        });
        let releaser = release_when_started(started, release);
        let rate = task.await.expect("read task").expect("performance read");
        gate.close();
        releaser.await.expect("releaser task");

        assert_eq!(rate, Some(dec!(0.04)), "{read}");
        assert!(
            gate.released_in_time(),
            "the {read} read held the async worker"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn performance_reads_leave_the_async_worker_free() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let harness = harness(scenario("NOM-TXF-01").facts()).await;
    let (gate, started, release) = GatedValuations::new(harness.valuation_repo.clone());
    let service = PerformanceService::new(
        harness.base_currency.clone(),
        harness.timezone.clone(),
        harness.sources.clone(),
        gate.clone(),
        harness.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );

    let read = tokio::spawn(async move {
        service
            .calculate_performance_history("account", "acc-a", None, None, None, None)
            .await
            .map(|_| ())
    });
    let releaser = release_when_started(started, release);
    read.await.expect("read task").expect("performance read");
    gate.close();
    releaser.await.expect("releaser task");

    assert!(gate.released_in_time(), "the read held the async worker");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn scoped_valuation_reads_leave_the_async_worker_free() {
    use crate::portfolio::valuation::{ValuationService, ValuationServiceTrait};
    let harness = harness(scenario("NOM-TXF-01").facts()).await;
    // The scope's aggregation reads the stored histories of both accounts.
    harness
        .coordinator
        .run_job(request(), &SilentObserver)
        .await
        .expect("projection");
    let (gate, started, release) = GatedValuations::new(harness.valuation_repo.clone());
    let service = ValuationService::new(
        gate.clone(),
        harness.sources.clone(),
        harness.lot_repo.clone(),
        harness.timezone.clone(),
    );
    let base_currency = harness.base_currency.read().unwrap().clone();

    let read = tokio::spawn(async move {
        let accounts = ["acc-a".to_string(), "acc-b".to_string()];
        service
            .get_historical_valuations_for_accounts(
                "portfolio",
                &accounts,
                &base_currency,
                None,
                None,
            )
            .await
            .map(|_| ())
    });
    let releaser = release_when_started(started, release);
    read.await
        .expect("read task")
        .expect("scoped valuation read");
    gate.close();
    releaser.await.expect("releaser task");

    assert!(gate.released_in_time(), "the read held the async worker");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn valuation_totals_leave_the_async_worker_free() {
    use crate::portfolio::valuation::{ValuationService, ValuationServiceTrait};
    let harness = harness(scenario("NOM-TXF-01").facts()).await;
    let (gate, started, release) = GatedValuations::new(harness.valuation_repo.clone());
    let service = ValuationService::new(
        gate.clone(),
        harness.sources.clone(),
        harness.lot_repo.clone(),
        harness.timezone.clone(),
    );
    let base_currency = harness.base_currency.read().unwrap().clone();

    let read = tokio::spawn(async move {
        let accounts = ["acc-a".to_string(), "acc-b".to_string()];
        service
            .get_historical_valuation_totals_for_accounts(
                "portfolio",
                &accounts,
                &base_currency,
                None,
                None,
            )
            .await
            .map(|_| ())
    });
    let releaser = release_when_started(started, release);
    read.await
        .expect("read task")
        .expect("valuation totals read");
    gate.close();
    releaser.await.expect("releaser task");

    assert!(gate.released_in_time(), "the read held the async worker");
}

/// Whether a holding counts toward its account's value is core's rule
/// (`AssetKind::is_alternative`); the engine applies it as a fact. An
/// alternative asset bought in an account stays out of the account's value,
/// for net worth to add on its own.
#[tokio::test]
async fn an_account_values_a_holding_unless_its_kind_is_alternative() {
    use crate::assets::AssetKind;
    for kind in [
        AssetKind::Investment,
        AssetKind::Property,
        AssetKind::Vehicle,
        AssetKind::Collectible,
        AssetKind::PreciousMetal,
        AssetKind::PrivateEquity,
        AssetKind::Liability,
        AssetKind::Other,
    ] {
        let yaml = format!(
            r#"
id: KIND-{kind}
title: a {kind} holding
policy: {{ base_currency: USD, timezone: UTC, as_of: 2025-01-04 }}
accounts:
  - {{ id: acc-1, currency: USD }}
assets:
  - {{ id: thing, quote_ccy: USD, kind: {kind}, instrument_type: NONE, quote_mode: MANUAL, alternative: {alternative} }}
activities:
  - {{ id: dep, account: acc-1, type: DEPOSIT, date: 2025-01-02T10:00:00Z, amount: 1000 }}
  - {{ id: buy, account: acc-1, type: BUY, asset: thing, date: 2025-01-03T10:00:00Z, quantity: 2, unit_price: 100, amount: 200 }}
quotes:
  - {{ asset: thing, day: 2025-01-03, close: 100, currency: USD, source: MANUAL }}
"#,
            kind = kind.as_db_str(),
            alternative = kind.is_alternative()
        );
        let scenario: Scenario = serde_yaml::from_str(&yaml).unwrap();
        scenario.validate().unwrap();
        let h = harness(scenario.facts()).await;
        h.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .unwrap();
        let value = h.rows("acc-1").last().unwrap().investment_market_value;
        let expected = if kind.is_alternative() {
            Decimal::ZERO
        } else {
            dec!(200)
        };
        assert_eq!(value, expected, "{kind:?}");
    }
}

#[tokio::test]
async fn all_job_entry_points_await_completion_before_returning() {
    struct Observer(std::sync::atomic::AtomicUsize);
    #[async_trait::async_trait]
    impl JobObserver for Observer {
        async fn update_completed(&self) {
            tokio::task::yield_now().await;
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let h = harness(scenario("NOM-TRADE-01").facts()).await;
    let observer = Observer(std::sync::atomic::AtomicUsize::new(0));
    h.coordinator.run_job(request(), &observer).await.unwrap();
    assert_eq!(observer.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    h.coordinator
        .run_job_with_retry(request(), &observer, RetryPolicy::default())
        .await
        .unwrap();
    assert_eq!(observer.0.load(std::sync::atomic::Ordering::SeqCst), 2);
    // The periodic/startup paths both use update_all, including when no account is stale.
    h.coordinator
        .update_all(MarketSyncMode::None, &observer)
        .await;
    assert_eq!(observer.0.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[tokio::test]
async fn replayed_benchmark_preserves_opening_timing_for_same_day_internal_transfer() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let yaml = r#"
id: REPLAY-SAME-DAY-INTERNAL-TRANSFER
title: benchmark replay after same-day buy and internal transfer
policy: { base_currency: USD, timezone: UTC, as_of: 2025-01-04 }
accounts:
  - { id: acc-a, currency: USD }
  - { id: acc-b, currency: USD }
assets:
  - { id: vt, quote_ccy: USD }
  - { id: spy, quote_ccy: USD }
activities:
  - { id: dep, account: acc-a, type: DEPOSIT, date: 2025-01-03T08:00:00Z, amount: 1000 }
  - { id: buy, account: acc-a, type: BUY, asset: vt, date: 2025-01-03T09:00:00Z, quantity: 10, unit_price: 100, amount: 1000 }
  - { id: out, account: acc-a, type: TRANSFER_OUT, asset: vt, date: 2025-01-03T10:00:00Z, quantity: 10, source_group_id: g }
  - { id: in, account: acc-b, type: TRANSFER_IN, asset: vt, date: 2025-01-03T10:01:00Z, quantity: 10, source_group_id: g }
quotes:
  - { asset: vt, day: 2025-01-03, close: 100, currency: USD, source: MANUAL }
  - { asset: vt, day: 2025-01-04, close: 100, currency: USD, source: MANUAL }
  - { asset: spy, day: 2025-01-02, close: 90, currency: USD, source: MANUAL }
  - { asset: spy, day: 2025-01-03, close: 100, currency: USD, source: MANUAL }
  - { asset: spy, day: 2025-01-04, close: 100, currency: USD, source: MANUAL }
"#;
    let scenario: Scenario = serde_yaml::from_str(yaml).unwrap();
    scenario.validate().unwrap();
    let h = harness(scenario.facts()).await;
    h.coordinator
        .run_job(request(), &SilentObserver)
        .await
        .expect("projection");

    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    let end = chrono::NaiveDate::from_ymd_opt(2025, 1, 4);
    let replayed = service
        .calculate_symbol_performance_replayed(
            "spy",
            None,
            end,
            &["acc-a".to_string(), "acc-b".to_string()],
        )
        .await
        .expect("replayed benchmark");

    assert_eq!(
        replayed
            .returns
            .money_weighted
            .period
            .expect("money-weighted benchmark return")
            .round_dp(4),
        dec!(0.1111)
    );
}

/// A benchmark asked from a day its market was closed opens on the last close
/// before it, as the account's calendar-daily line does, so both lines cover
/// the same move. 2026-06-19 was a holiday, 06-20 and 06-21 a weekend.
#[tokio::test]
async fn a_benchmark_asked_from_a_closed_day_opens_on_the_last_close_before_it() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let yaml = |before: &str| {
        format!(
            r#"
id: BENCHMARK-FROM-A-CLOSED-DAY
title: benchmark asked from a weekend or a market holiday
policy: {{ base_currency: USD, timezone: UTC, as_of: 2026-06-26 }}
accounts:
  - {{ id: acc-1, currency: USD }}
assets:
  - {{ id: spx, quote_ccy: USD }}
activities:
  - {{ id: dep, account: acc-1, type: DEPOSIT, date: 2026-06-15T08:00:00Z, amount: 1000 }}
quotes:
{before}
  - {{ asset: spx, day: 2026-06-22, close: 7472.79, currency: USD, source: MANUAL }}
  - {{ asset: spx, day: 2026-06-26, close: 7354.02, currency: USD, source: MANUAL }}
"#
        )
    };
    let close = |day: &str, price: &str| {
        format!("  - {{ asset: spx, day: {day}, close: {price}, currency: USD, source: MANUAL }}\n")
    };
    let trading_days = close("2026-06-17", "7480") + &close("2026-06-18", "7500.58");
    let from_thursday = dec!(-0.0195);
    let from_monday = dec!(-0.0159);
    // The two moves are the same from any closed day; the days they cover are
    // not, and volatility is annualized over those.
    let volatility = |start| match start {
        18 => dec!(0.0832),
        19 => dec!(0.0889),
        20 => dec!(0.0960),
        21 => dec!(0.1052),
        _ => unreachable!("no two moves from day {start}"),
    };
    let cases = [
        ("holiday", trading_days.clone(), 19, 19, from_thursday),
        ("Saturday", trading_days.clone(), 20, 20, from_thursday),
        ("Sunday", trading_days.clone(), 21, 21, from_thursday),
        ("trading day", trading_days.clone(), 18, 18, from_thursday),
        ("Monday", trading_days.clone(), 22, 22, from_monday),
        ("no close before", String::new(), 21, 22, from_monday),
        (
            "stale close",
            close("2026-06-01", "7000"),
            21,
            22,
            from_monday,
        ),
        (
            "zero quote before",
            close("2026-06-17", "7500.58") + &close("2026-06-18", "0"),
            21,
            21,
            from_thursday,
        ),
        (
            "negative quote before",
            close("2026-06-17", "7500.58") + &close("2026-06-18", "-1"),
            21,
            21,
            from_thursday,
        ),
        (
            "close 10 days before",
            close("2026-06-11", "7500.58"),
            21,
            21,
            from_thursday,
        ),
        (
            "close 11 days before",
            close("2026-06-10", "7500.58"),
            21,
            22,
            from_monday,
        ),
    ];
    let day = |d| chrono::NaiveDate::from_ymd_opt(2026, 6, d);
    for (name, before, start, opens, expected) in cases {
        let scenario: Scenario = serde_yaml::from_str(&yaml(&before)).unwrap();
        scenario.validate().unwrap();
        let h = harness(scenario.facts()).await;
        h.coordinator
            .run_job(request(), &SilentObserver)
            .await
            .expect("projection");
        let service = PerformanceService::new(
            h.base_currency.clone(),
            h.timezone.clone(),
            h.sources.clone(),
            h.valuation_repo.clone(),
            h.lot_repo.clone(),
            Arc::new(InMemorySettings::default()),
        );
        let symbol = service
            .calculate_performance_history("symbol", "spx", day(start), day(26), None, None)
            .await
            .expect("symbol performance");
        let replayed = service
            .calculate_symbol_performance_replayed(
                "spx",
                day(start),
                day(26),
                &["acc-1".to_string()],
            )
            .await
            .expect("replayed benchmark");
        for (path, result) in [("symbol", symbol), ("replayed", replayed)] {
            let twr = &result.returns.twr;
            assert_eq!(
                twr.period.map(|r| r.round_dp(4)),
                Some(expected),
                "{name}, {path}: return"
            );
            let first = twr.series.first().expect("a first point");
            assert_eq!(
                (Some(first.date), first.value),
                (day(opens), dec!(0)),
                "{name}, {path}: opening point"
            );
            // The closes only fall, so the drawdown is the whole return.
            assert_eq!(
                result.risk.max_drawdown.map(|r| r.round_dp(4)),
                Some(expected),
                "{name}, {path}: drawdown"
            );
            assert_eq!(
                result.risk.volatility.map(|v| v.round_dp(4)),
                (expected == from_thursday).then(|| volatility(start)),
                "{name}, {path}: volatility"
            );
            assert_eq!(
                result.period.start_date,
                day(opens),
                "{name}, {path}: period"
            );
        }
    }
}

/// Reading prices from before the window does not change what a window without
/// prices, or one that ends before it starts, answers.
#[tokio::test]
async fn a_symbol_window_without_prices_still_says_so() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let h = harness(scenario("NOM-TRADE-01").facts()).await;
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    // The scenario's prices end on 2025-01-16.
    let day = |d| chrono::NaiveDate::from_ymd_opt(2025, 1, d);
    let empty = service
        .calculate_performance_history("symbol", "msft", day(17), day(19), None, None)
        .await
        .expect("an answer");
    assert_eq!(empty.returns.twr.period, None);
    assert_eq!(
        (empty.period.start_date, empty.period.end_date),
        (day(17), day(19))
    );
    let backwards = service
        .calculate_performance_history("symbol", "msft", day(16), day(15), None, None)
        .await;
    assert!(backwards.is_err());
}

/// A close before the window in another currency is not carried onto the start,
/// and does not name the result's currency.
#[tokio::test]
async fn a_close_in_another_currency_does_not_open_the_window() {
    use crate::portfolio::performance::{PerformanceService, PerformanceServiceTrait};
    let mut facts = scenario("NOM-TRADE-01").facts();
    let mut quote = facts.quotes[0].clone();
    quote.id = "msft-in-pounds-before-the-window".to_string();
    quote.currency = "GBP".to_string();
    quote.timestamp = "2024-12-31T00:00:00Z".parse().expect("valid date");
    facts.quotes.push(quote);
    let h = harness(facts).await;
    let service = PerformanceService::new(
        h.base_currency.clone(),
        h.timezone.clone(),
        h.sources.clone(),
        h.valuation_repo.clone(),
        h.lot_repo.clone(),
        Arc::new(InMemorySettings::default()),
    );
    let day = |d| chrono::NaiveDate::from_ymd_opt(2025, 1, d);
    let result = service
        .calculate_performance_history("symbol", "msft", day(2), day(16), None, None)
        .await
        .expect("symbol performance");
    assert_eq!(result.scope.currency, "USD");
    assert_eq!(result.period.start_date, day(3));
}

#[test]
fn every_sixth_periodic_run_is_a_full_pass() {
    let full: Vec<u64> = (0..13)
        .filter(|run| scheduled_pass(*run) == ScheduledPass::Full)
        .collect();
    assert_eq!(full, [0, 6, 12]);
}

/// The app starts the periodic sync by itself, so it reports what came of it but
/// not that it is running. A manual update reports both.
#[tokio::test]
async fn the_periodic_sync_does_not_report_that_it_started() {
    #[derive(Default)]
    struct Recorder(std::sync::Mutex<Vec<&'static str>>);
    impl Recorder {
        fn record(&self, event: &'static str) {
            self.0.lock().unwrap().push(event);
        }
    }
    #[async_trait]
    impl JobObserver for Recorder {
        fn market_sync_started(&self) {
            self.record("sync started");
        }
        fn market_sync_completed(&self, _: &SyncResult) {
            self.record("sync completed");
        }
        fn update_started(&self) {
            self.record("update started");
        }
        async fn update_completed(&self) {
            self.record("update completed");
        }
    }

    let h = harness(scenario("NOM-TRADE-01").facts()).await;
    let events = async |mode| {
        let recorder = Recorder::default();
        h.coordinator.update_all(mode, &recorder).await;
        recorder.0.into_inner().unwrap()
    };
    assert_eq!(
        events(MarketSyncMode::Scheduled(ScheduledPass::Full)).await,
        ["sync completed", "update completed"]
    );
    assert_eq!(
        events(MarketSyncMode::Incremental { asset_ids: None }).await,
        [
            "sync started",
            "sync completed",
            "update started",
            "update completed"
        ]
    );
}
