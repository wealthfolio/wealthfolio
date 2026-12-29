// Exercise the full health entry point using the accounting fixture's real
// holdings, coordinator, activity and valuation services.
use crate::health::{HealthService, HealthServiceTrait, HealthStatus};
use crate::portfolio::coordinator::{ProjectionFreshnessTrait, StaleAccount};
use crate::portfolio::projection::ActivityIssue;
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

struct HealthAccounts(Arc<InMemoryAccountRepository>);

#[async_trait]
impl crate::accounts::AccountServiceTrait for HealthAccounts {
    async fn create_account(&self, _: crate::accounts::NewAccount) -> Result<Account> {
        unimplemented!("health reads do not create accounts")
    }
    async fn update_account(&self, _: crate::accounts::AccountUpdate) -> Result<Account> {
        unimplemented!("health reads do not update accounts")
    }
    async fn delete_account(&self, _: &str) -> Result<()> {
        unimplemented!("health reads do not delete accounts")
    }
    fn get_account(&self, id: &str) -> Result<Account> {
        crate::accounts::AccountRepositoryTrait::get_by_id(self.0.as_ref(), id)
    }
    fn list_accounts(
        &self,
        active: Option<bool>,
        archived: Option<bool>,
        ids: Option<&[String]>,
    ) -> Result<Vec<Account>> {
        crate::accounts::AccountRepositoryTrait::list(self.0.as_ref(), active, archived, ids)
    }
    fn get_all_accounts(&self) -> Result<Vec<Account>> {
        self.list_accounts(None, None, None)
    }
    fn get_active_accounts(&self) -> Result<Vec<Account>> {
        self.list_accounts(Some(true), None, None)
    }
    fn get_accounts_by_ids(&self, ids: &[String]) -> Result<Vec<Account>> {
        self.list_accounts(None, None, Some(ids))
    }
    fn get_non_archived_accounts(&self) -> Result<Vec<Account>> {
        self.list_accounts(None, Some(false), None)
    }
    fn get_active_non_archived_accounts(&self) -> Result<Vec<Account>> {
        self.list_accounts(Some(true), Some(false), None)
    }
    fn get_base_currency(&self) -> Option<String> {
        Some("CAD".into())
    }
}

struct NoDismissals;

#[async_trait]
impl crate::health::HealthDismissalStore for NoDismissals {
    async fn save_dismissal(&self, _: &crate::health::IssueDismissal) -> Result<()> {
        unimplemented!("health reads do not save dismissals")
    }
    async fn remove_dismissal(&self, _: &str) -> Result<()> {
        unimplemented!("health reads do not remove dismissals")
    }
    async fn get_dismissals(&self) -> Result<Vec<crate::health::IssueDismissal>> {
        Ok(Vec::new())
    }
    async fn get_dismissal(&self, _: &str) -> Result<Option<crate::health::IssueDismissal>> {
        Ok(None)
    }
    async fn clear_all(&self) -> Result<()> {
        unimplemented!("health reads do not clear dismissals")
    }
}

fn health_service(freshness: impl ProjectionFreshnessTrait + 'static) -> HealthService {
    HealthService::new(Arc::new(NoDismissals)).with_projection_freshness(Arc::new(freshness))
}

struct PauseHealthGather {
    reached: Mutex<Option<oneshot::Sender<()>>>,
    resume: Mutex<mpsc::Receiver<()>>,
}

impl ProjectionFreshnessTrait for PauseHealthGather {
    fn stale_accounts(&self) -> Result<Vec<StaleAccount>> {
        // Full checks read and analyze the activities before this call.
        if let Some(reached) = self.reached.lock().unwrap().take() {
            reached.send(()).unwrap();
            self.resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        }
        Ok(Vec::new())
    }

    fn activity_issues(&self) -> Result<Vec<ActivityIssue>> {
        Ok(Vec::new())
    }

    fn fx_conflicts(&self) -> Result<Vec<wealthfolio_portfolio_engine::FxConflict>> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn health_check_started_before_cache_clear_cannot_recache_deleted_activity() {
    let account = account("brokerage", "CAD", TrackingMode::Transactions);
    let mut activity = buy(&account.id, "CAD", dec!(100));
    activity.activity_date = "0224-07-20T12:00:00Z".parse().unwrap();
    let activity_id = activity.id.clone();
    let fixture = Fixture::new(vec![activity], Vec::new());
    let _clock = crate::utils::clock::freeze(fixture.now);
    let accounts = vec![account];
    let (_, holdings, snapshots) = fixture.services(accounts.clone());
    let (reached, gathering_paused) = oneshot::channel();
    let (resume, wait_for_resume) = mpsc::channel();
    let health = health_service(PauseHealthGather {
        reached: Mutex::new(Some(reached)),
        resume: Mutex::new(wait_for_resume),
    });

    let check = fixture.full_health_status(&health, accounts.clone(), holdings, snapshots, &|| {
        ("CAD".into(), Some("UTC".into()))
    });
    tokio::pin!(check);
    tokio::select! {
        paused = gathering_paused => paused.unwrap(),
        _ = &mut check => panic!("health check completed before the gather paused"),
    }
    fixture
        .activities
        .apply(Vec::new(), Vec::new(), &[activity_id]);
    health.clear_cache().await;
    resume.send(()).unwrap();
    let status = check.await;
    let reports_invalid_date = |status: &HealthStatus| {
        status
            .issues
            .iter()
            .any(|issue| issue.code.as_deref() == Some("INVALID_SNAPSHOT_DATE"))
    };
    assert!(reports_invalid_date(&status));

    assert!(health.get_cached_status().await.is_none());
    let (_, holdings, snapshots) = fixture.services(accounts.clone());
    let fresh = fixture
        .full_health_status(&health, accounts, holdings, snapshots, &|| {
            ("CAD".into(), Some("UTC".into()))
        })
        .await;
    assert!(!reports_invalid_date(&fresh));
    assert!(!reports_invalid_date(
        &health.get_cached_status().await.unwrap()
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn health_check_captures_cache_generation_before_reading_settings() {
    let accounts = vec![account("brokerage", "CAD", TrackingMode::Transactions)];
    let fixture = Fixture::new(Vec::new(), Vec::new());
    let (_, holdings, snapshots) = fixture.services(accounts.clone());
    let health = HealthService::new(Arc::new(NoDismissals));
    let read_settings = || {
        let old_timezone = None;
        // Simulate the settings write clearing the cache after we read the old value.
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(health.clear_cache())
        });
        ("CAD".into(), old_timezone)
    };

    let status = fixture
        .full_health_status(&health, accounts, holdings, snapshots, &read_settings)
        .await;
    assert!(status
        .issues
        .iter()
        .any(|issue| issue.code.as_deref() == Some("account_timezone_missing")));
    assert!(health.get_cached_status().await.is_none());
}

#[tokio::test]
async fn health_checks_continue_with_pending_unavailable_and_failed_accounts() {
    for state in ["pending", "unsupported", "failed"] {
        let healthy = account("healthy", "CAD", TrackingMode::Transactions);
        let mut incomplete = account("incomplete", "CAD", TrackingMode::Transactions);
        if state == "unsupported" {
            incomplete.meta = Some(
                r#"{"accounting":{"costBasisMethod":"FIFO","costBasisProfile":"CANADA_ACB"}}"#
                    .into(),
            );
        }
        let accounts = vec![
            healthy.clone(),
            incomplete.clone(),
            account("unconfigured", "CAD", TrackingMode::NotSet),
        ];
        let fixture = Fixture::new(
            vec![
                buy(&healthy.id, "CAD", dec!(100)),
                buy(&incomplete.id, "CAD", dec!(80)),
            ],
            Vec::new(),
        );
        let _clock = crate::utils::clock::freeze(fixture.now);
        let (coordinator, holdings, snapshots) = fixture.services(accounts.clone());
        coordinator
            .run_job(PortfolioJobRequest::default(), &SilentObserver)
            .await
            .unwrap();
        if state != "unsupported" {
            fixture
                .store
                .invalidate(MarkerScope::Account(incomplete.id.clone()), GENESIS)
                .await
                .unwrap();
            if state == "failed" {
                fixture.store.fail_next_completion();
                coordinator
                    .run_job(PortfolioJobRequest::default(), &SilentObserver)
                    .await
                    .unwrap();
            }
        }
        let status = fixture
            .full_health_status(
                &health_service(coordinator),
                accounts,
                holdings,
                snapshots,
                &|| ("CAD".into(), Some("UTC".into())),
            )
            .await;
        assert_eq!(
            fixture.store.holdings_read_count(),
            1,
            "a full health run must capture holdings once"
        );
        assert!(
            status
                .issues
                .iter()
                .any(|issue| issue.code.as_deref() == Some("account_unconfigured")),
            "{state}: unrelated account checks must still run"
        );
        assert!(
            status
                .issues
                .iter()
                .any(|issue| issue.code.as_deref() == Some("data_stale_projection")),
            "{state}: incomplete history must still be reported: {:?}",
            status
                .issues
                .iter()
                .map(|issue| &issue.code)
                .collect::<Vec<_>>()
        );
    }
}

impl Fixture {
    async fn full_health_status(
        &self,
        health: &HealthService,
        accounts: Vec<Account>,
        holdings: HoldingsService,
        snapshots: Arc<SnapshotService>,
        read_settings: &(dyn Fn() -> (String, Option<String>) + Sync),
    ) -> HealthStatus {
        let account_repo = Arc::new(InMemoryAccountRepository::new(accounts));
        let accounts = Arc::new(HealthAccounts(account_repo.clone()));
        let assets = Arc::new(AssetService::new(self.assets.clone(), self.quotes.clone()).unwrap());
        let timezone = Arc::new(RwLock::new("UTC".into()));
        let valuations = Arc::new(crate::portfolio::valuation::ValuationService::new(
            Arc::new(InMemoryValuationRepository::default()),
            FactSources {
                accounts: account_repo,
                activities: self.activities.clone(),
                assets: self.assets.clone(),
                quotes: self.quotes.clone(),
                fx_rates: self.fx_repo.clone(),
                snapshots: self.snapshots.clone(),
                projections: self.store.clone(),
            },
            self.lots.clone(),
            timezone,
        ));
        let activities = Arc::new(crate::activities::ActivityService::new(
            self.activities.clone(),
            accounts.clone(),
            assets.clone(),
            self.fx.clone(),
            self.quotes.clone(),
        ));
        health
            .run_full_checks(
                read_settings,
                accounts,
                Arc::new(holdings),
                self.quotes.clone(),
                assets,
                Arc::new(EmptyTaxonomyService::default()),
                valuations,
                snapshots,
                activities,
                self.lots.clone(),
                None,
            )
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn health_missing_fx_keeps_the_base_impact_unknown() {
    let account = account("observed", "CAD", TrackingMode::Holdings);
    let fixture = Fixture::new(Vec::new(), Vec::new());
    let _clock = crate::utils::clock::freeze(fixture.now);
    let (coordinator, holdings, snapshots) = fixture.services(vec![account.clone()]);
    fixture.save_holding(&snapshots, &account, dec!(100)).await;
    *fixture.base_currency.write().unwrap() = "USD".into();
    let status = fixture
        .full_health_status(
            &health_service(coordinator),
            vec![account],
            holdings,
            snapshots,
            &|| ("USD".into(), Some("UTC".into())),
        )
        .await;
    let fx = status
        .issues
        .iter()
        .find(|issue| issue.code.as_deref() == Some("fx_missing"))
        .expect("missing FX remains a health issue");
    assert_eq!(fx.affected_count, 1);
    assert_eq!(fx.affected_mv_pct, None);
    assert!(status
        .issues
        .iter()
        .all(|issue| issue.affected_mv_pct.is_none()));
    assert!(fx.diagnostics.as_ref().unwrap()[0].evidence[0]
        .value
        .contains("unknown"));
}

#[tokio::test]
async fn health_totals_include_accounts_mid_calculation_but_not_withheld_ones() {
    use crate::portfolio::snapshot::SnapshotRepositoryTrait;
    for withheld in [false, true] {
        let healthy = account("healthy", "CAD", TrackingMode::Transactions);
        let calculating = account("calculating", "CAD", TrackingMode::Transactions);
        let accounts = vec![healthy.clone(), calculating.clone()];
        let fixture = Fixture::new(
            vec![
                buy(&healthy.id, "CAD", dec!(100)),
                buy(&calculating.id, "CAD", dec!(80)),
            ],
            Vec::new(),
        );
        let _clock = crate::utils::clock::freeze(fixture.now);
        let (coordinator, holdings, snapshots) = fixture.services(accounts.clone());
        coordinator
            .run_job(PortfolioJobRequest::default(), &SilentObserver)
            .await
            .unwrap();
        fixture
            .store
            .invalidate(MarkerScope::Account(calculating.id.clone()), GENESIS)
            .await
            .unwrap();
        if withheld {
            // Nothing calculated is left to show for it.
            fixture
                .snapshots
                .delete_snapshots_by_account_ids(std::slice::from_ref(&calculating.id))
                .await
                .unwrap();
        }
        let status = fixture
            .full_health_status(
                &health_service(coordinator),
                accounts,
                holdings,
                snapshots,
                &|| ("CAD".into(), Some("UTC".into())),
            )
            .await;
        let stale_prices = status
            .issues
            .iter()
            .find(|issue| issue.code.as_deref() == Some("price_stale_outdated"))
            .expect("the fixture's prices are outdated");
        // An account mid-calculation keeps its last holdings in the total, so
        // the issue's share of the portfolio stays known; a withheld one
        // leaves the total unknown.
        assert_eq!(
            stale_prices.affected_mv_pct.is_some(),
            !withheld,
            "withheld: {withheld}"
        );
    }
}
