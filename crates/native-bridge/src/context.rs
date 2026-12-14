//! Builds the core service graph over one SQLite database.
//!
//! This follows `apps/tauri/src/context/providers.rs::build_context` step for
//! step, with the same constructors in the same order, restricted to the
//! services the first native screens use. The desktop and server apps each
//! keep their own copy of that construction inside their app crates; see the
//! crate README for the proposed extraction that would let all three share it.
//! Not built here (deferred with their screens): AI, limits, health,
//! broker/device sync, exports, and Spending beyond its dashboard page.

use std::sync::{Arc, RwLock};

use tokio::sync::mpsc;
use wealthfolio_core::{
    accounts::AccountService,
    activities::{rebuild_pending_final_cash_accounts, run_final_cash_migration, ActivityService},
    addons::{AddonService, AddonStorageRepositoryTrait},
    assets::{AlternativeAssetService, AssetClassificationService, AssetService},
    events::{DomainEvent, DomainEventSink},
    fx::{FxService, FxServiceTrait},
    goals::{GoalService, GoalServiceTrait, GoalValuationServices},
    portfolio::{
        allocation::AllocationService,
        coordinator::{CoordinatorDeps, FactSources, PortfolioCoordinator, WindowCadence},
        holdings::{HoldingsService, HoldingsValuationService},
        income::IncomeService,
        net_worth::NetWorthService,
        performance::PerformanceService,
        projection::ProjectionStoreTrait,
        snapshot::SnapshotService,
        valuation::ValuationService,
    },
    portfolios::PortfolioService,
    profiles::ProfilePaths,
    quotes::{QuoteService, QuoteServiceTrait},
    secrets::SecretStore,
    settings::{SettingsService, SettingsServiceTrait},
    taxonomies::TaxonomyService,
};
use wealthfolio_spending::{
    activity_assignments::ActivityTaxonomyAssignmentService, analytics::AnalyticsService,
    budget::BudgetService, cash_activities::CashActivityService,
    categorization_rules::CategorizationRulesService, dashboard::SpendingDashboardService,
    events::EventsService, settings::SpendingSettingsService,
};
use wealthfolio_storage_sqlite::{
    accounts::AccountRepository,
    activities::ActivityRepository,
    addons::AddonStorageRepository,
    assets::{AlternativeAssetRepository, AssetRepository},
    custom_provider::CustomProviderSqliteRepository,
    db::{self, write_actor, WriteHandle, WriterTask},
    fx::FxRepository,
    goals::GoalRepository,
    lots::LotsRepository,
    market_data::{MarketDataRepository, QuoteSyncStateRepository},
    portfolio::{
        projection::ProjectionStore, snapshot::SnapshotRepository, valuation::ValuationRepository,
    },
    portfolios::PortfolioRepository,
    settings::SettingsRepository,
    spending,
    sync::AppSyncRepository,
    taxonomies::TaxonomyRepository,
};

/// Sends domain events to the bridge's event worker (see `events.rs`).
pub(crate) struct ChannelEventSink {
    sender: mpsc::UnboundedSender<DomainEvent>,
}

impl DomainEventSink for ChannelEventSink {
    fn emit(&self, event: DomainEvent) {
        // A closed channel means the core is shutting down; dropping is fine.
        let _ = self.sender.send(event);
    }
}

pub(crate) struct CoreContext {
    pub base_currency: Arc<RwLock<String>>,
    pub timezone: Arc<RwLock<String>>,
    pub settings_service: Arc<SettingsService>,
    pub account_service: Arc<AccountService>,
    pub activity_service: Arc<ActivityService>,
    pub asset_service: Arc<AssetService>,
    pub quote_service: Arc<dyn QuoteServiceTrait>,
    pub fx_service: Arc<FxService>,
    pub snapshot_service: Arc<SnapshotService>,
    pub holdings_service: Arc<HoldingsService>,
    pub valuation_service: Arc<ValuationService>,
    pub performance_service: Arc<PerformanceService>,
    pub portfolio_service: Arc<PortfolioService>,
    pub portfolio_coordinator: Arc<PortfolioCoordinator>,
    pub net_worth_service: Arc<NetWorthService>,
    pub taxonomy_service: Arc<TaxonomyService>,
    pub income_service: Arc<IncomeService>,
    pub alternative_asset_service: Arc<AlternativeAssetService>,
    pub goal_service: Arc<dyn GoalServiceTrait>,
    pub allocation_service: Arc<AllocationService>,
    pub spending_dashboard: SpendingDashboardService,
    pub domain_event_sink: Arc<dyn DomainEventSink>,
    pub addon_service: Arc<AddonService>,
    pub secret_store: Arc<dyn SecretStore>,
    pub rating_instance_id: String,
}

impl CoreContext {
    pub(crate) fn base_currency(&self) -> String {
        self.base_currency
            .read()
            .map(|value| value.clone())
            .unwrap_or_default()
    }

    pub(crate) fn timezone(&self) -> String {
        self.timezone
            .read()
            .map(|value| value.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_base_currency(&self, value: String) {
        if let Ok(mut current) = self.base_currency.write() {
            *current = value;
        }
    }

    pub(crate) fn set_timezone(&self, value: String) {
        if let Ok(mut current) = self.timezone.write() {
            *current = value;
        }
    }
}

pub(crate) struct OpenedContext {
    pub context: Arc<CoreContext>,
    pub events: mpsc::UnboundedReceiver<DomainEvent>,
    pub writer: WriteHandle,
    pub writer_task: WriterTask,
    /// Owns the database's lock file for the life of the core.
    pub owner: Arc<db::DatabaseOwner>,
}

/// Opens (creating and migrating when needed) a profile's database the way
/// the desktop app does, and builds the services over it. Must run inside the
/// bridge's Tokio runtime.
pub(crate) async fn open(
    paths: &ProfilePaths,
    secret_store: Arc<dyn SecretStore>,
) -> Result<OpenedContext, Box<dyn std::error::Error + Send + Sync>> {
    let db_path = paths.database.to_string_lossy().into_owned();
    let root = paths.root.to_string_lossy().into_owned();
    let data_dir = root.as_str();
    std::fs::create_dir_all(data_dir)?;
    let owner = Arc::new(db::DatabaseOwner::acquire(&db_path)?);
    db::purge_scratch_dir(
        std::path::Path::new(&db_path),
        std::path::Path::new(data_dir),
    );
    let provider = db::KeychainKeyProvider::new(secret_store.clone());
    let access = db::bootstrap(&db_path, &provider, db::creation_policy(&db_path))?;
    let pool = db::migrate_and_create_pool(&access, owner.clone(), data_dir).await?;
    db::record_encryption_state(&db_path, &access);
    // No device sync in the native app yet: nothing listens for outbox wakes.
    let (writer, writer_task) =
        write_actor::spawn_writer_with_outbox_observer(pool.as_ref().clone(), Arc::new(|| {}))?;

    match build(pool, writer.clone(), secret_store, data_dir).await {
        Ok((context, events)) => Ok(OpenedContext {
            context,
            events,
            writer,
            writer_task,
            owner,
        }),
        Err(error) => {
            writer.shutdown().await;
            writer_task.join().await;
            Err(error)
        }
    }
}

type Built = (Arc<CoreContext>, mpsc::UnboundedReceiver<DomainEvent>);

async fn build(
    pool: Arc<db::DbPool>,
    writer: WriteHandle,
    secret_store: Arc<dyn SecretStore>,
    data_dir: &str,
) -> Result<Built, Box<dyn std::error::Error + Send + Sync>> {
    let settings_repository = Arc::new(SettingsRepository::new(pool.clone(), writer.clone()));
    let account_repository = Arc::new(AccountRepository::new(pool.clone(), writer.clone()));
    let activity_repository = Arc::new(ActivityRepository::new(pool.clone(), writer.clone()));
    let asset_repository = Arc::new(AssetRepository::new(pool.clone(), writer.clone()));
    let market_data_repo = Arc::new(MarketDataRepository::new(pool.clone(), writer.clone()));
    let fx_repository = Arc::new(FxRepository::new(pool.clone(), writer.clone()));
    let snapshot_repository = Arc::new(SnapshotRepository::new(pool.clone(), writer.clone()));
    let lots_repository = Arc::new(LotsRepository::new(pool.clone(), writer.clone()));
    let app_sync_repository = Arc::new(AppSyncRepository::new(pool.clone(), writer.clone()));
    let valuation_repository = Arc::new(ValuationRepository::new(pool.clone(), writer.clone()));

    let (sender, events) = mpsc::unbounded_channel();
    let domain_event_sink: Arc<dyn DomainEventSink> = Arc::new(ChannelEventSink { sender });

    let fx_service =
        Arc::new(FxService::new(fx_repository.clone()).with_event_sink(domain_event_sink.clone()));
    fx_service.initialize()?;

    let settings_service = Arc::new(SettingsService::new(
        settings_repository.clone(),
        fx_service.clone(),
    ));
    let settings = settings_service.get_settings()?;
    let base_currency = Arc::new(RwLock::new(settings.base_currency.clone()));
    let timezone = Arc::new(RwLock::new(settings.timezone.clone()));
    let rating_instance_id = settings_service
        .get_setting_value("instance_id")?
        .ok_or_else(|| std::io::Error::other("Missing internal instance ID"))?;

    let custom_provider_repository = Arc::new(CustomProviderSqliteRepository::new(
        pool.clone(),
        writer.clone(),
    ));
    let quote_sync_state_repository =
        Arc::new(QuoteSyncStateRepository::new(pool.clone(), writer.clone()));
    let quote_service: Arc<dyn QuoteServiceTrait> = Arc::new(
        QuoteService::new_with_custom_provider(
            market_data_repo.clone(),
            quote_sync_state_repository.clone(),
            market_data_repo.clone(),
            asset_repository.clone(),
            activity_repository.clone(),
            secret_store.clone(),
            Some(custom_provider_repository),
        )
        .await?
        .with_event_sink(domain_event_sink.clone()),
    );

    let portfolio_repository = Arc::new(PortfolioRepository::new(pool.clone(), writer.clone()));
    let portfolio_service = Arc::new(PortfolioService::new(
        portfolio_repository,
        account_repository.clone(),
    ));

    let taxonomy_repository = Arc::new(TaxonomyRepository::new(pool.clone(), writer.clone()));
    let taxonomy_service = Arc::new(
        TaxonomyService::new(taxonomy_repository).with_event_sink(domain_event_sink.clone()),
    );
    let asset_service = Arc::new(
        AssetService::with_taxonomy_service(
            asset_repository.clone(),
            quote_service.clone(),
            taxonomy_service.clone(),
        )?
        .with_event_sink(domain_event_sink.clone()),
    );

    let account_service = Arc::new(AccountService::new(
        account_repository.clone(),
        fx_service.clone(),
        base_currency.clone(),
        domain_event_sink.clone(),
        asset_repository.clone(),
        quote_sync_state_repository.clone(),
    ));

    let activity_service = Arc::new(
        ActivityService::new(
            activity_repository.clone(),
            account_service.clone(),
            asset_service.clone(),
            fx_service.clone(),
            quote_service.clone(),
        )
        .with_timezone(timezone.clone())
        .with_valuation_repository(valuation_repository.clone())
        .with_event_sink(domain_event_sink.clone()),
    );
    let final_cash_migration = run_final_cash_migration(
        settings_service.as_ref(),
        activity_repository.as_ref(),
        account_service.as_ref(),
        asset_service.as_ref(),
    )
    .await?;

    let income_service = Arc::new(IncomeService::new_with_timezone(
        fx_service.clone(),
        activity_repository.clone(),
        base_currency.clone(),
        timezone.clone(),
    ));

    let snapshot_service = Arc::new(
        SnapshotService::new(
            timezone.clone(),
            account_repository.clone(),
            snapshot_repository.clone(),
            activity_repository.clone(),
        )
        .with_event_sink(domain_event_sink.clone()),
    );
    let holdings_valuation_service = Arc::new(HoldingsValuationService::new_with_timezone(
        fx_service.clone(),
        quote_service.clone(),
        timezone.clone(),
    ));

    let projection_store: Arc<dyn ProjectionStoreTrait> =
        Arc::new(ProjectionStore::new(pool.clone(), writer.clone()));
    let fact_sources = FactSources {
        accounts: account_repository.clone(),
        activities: activity_repository.clone(),
        assets: asset_repository.clone(),
        quotes: quote_service.clone(),
        fx_rates: fx_repository.clone(),
        snapshots: snapshot_repository.clone(),
        projections: projection_store.clone(),
    };
    let valuation_service = Arc::new(ValuationService::new(
        valuation_repository.clone(),
        fact_sources.clone(),
        lots_repository.clone(),
        timezone.clone(),
    ));
    let portfolio_coordinator = Arc::new(PortfolioCoordinator::new(CoordinatorDeps {
        base_currency: base_currency.clone(),
        timezone: timezone.clone(),
        sources: fact_sources.clone(),
        fx_service: fx_service.clone(),
        snapshot_service: snapshot_service.clone(),
        projections: projection_store.clone(),
        lots: lots_repository.clone(),
        window_cadence: WindowCadence::Year,
    }));

    if !final_cash_migration.pending_account_ids.is_empty() {
        // As on desktop: the coordinator serializes the rebuild, so it can run
        // in the background instead of blocking startup.
        let settings_service = settings_service.clone();
        let coordinator = portfolio_coordinator.clone();
        tokio::spawn(async move {
            if let Err(error) =
                rebuild_pending_final_cash_accounts(settings_service.as_ref(), coordinator.as_ref())
                    .await
            {
                log::warn!("Background final-cash rebuild failed: {}", error);
            }
        });
    }

    let alternative_asset_repository = Arc::new(AlternativeAssetRepository::new(
        pool.clone(),
        writer.clone(),
    ));
    let net_worth_service = Arc::new(
        NetWorthService::new(
            base_currency.clone(),
            account_repository.clone(),
            asset_repository.clone(),
            snapshot_service.clone(),
            quote_service.clone(),
            valuation_repository.clone(),
            fx_service.clone(),
        )
        .with_loan_payments(alternative_asset_repository.clone(), timezone.clone()),
    );
    let alternative_asset_service = Arc::new(
        AlternativeAssetService::new(
            alternative_asset_repository,
            asset_repository.clone(),
            quote_service.clone(),
        )
        .with_timezone(timezone.clone())
        .with_event_sink(domain_event_sink.clone())
        .with_fx_registration(fx_service.clone(), base_currency.clone()),
    );

    let performance_service = Arc::new(PerformanceService::new(
        base_currency.clone(),
        timezone.clone(),
        fact_sources,
        valuation_repository,
        lots_repository.clone(),
    ));
    let classification_service =
        Arc::new(AssetClassificationService::new(taxonomy_service.clone()));
    let holdings_service = Arc::new(
        HoldingsService::new_with_timezone(
            asset_service.clone(),
            snapshot_service.clone(),
            holdings_valuation_service,
            classification_service,
            timezone.clone(),
        )
        .with_lot_repository(lots_repository)
        .with_projection_store(projection_store),
    );

    // Durable per-addon key-value storage, as on desktop. Add-on packages live
    // under `<data_dir>/addons`, the same layout as the desktop app data dir.
    let addon_storage_repository: Arc<dyn AddonStorageRepositoryTrait> =
        Arc::new(AddonStorageRepository::new(pool.clone(), writer.clone()));
    let addon_service = Arc::new(AddonService::new(
        data_dir,
        rating_instance_id.as_str(),
        addon_storage_repository,
    ));

    // Same retention as the desktop app; the outbox only matters once device
    // sync exists here, but the writer records it regardless.
    let goal_repo = Arc::new(GoalRepository::new(pool.clone(), writer.clone()));
    let goal_service = Arc::new(
        GoalService::new(goal_repo, account_service.clone())
            .with_timezone(timezone.clone())
            .with_valuation_services(GoalValuationServices {
                snapshots: snapshot_service.clone(),
                assets: asset_service.clone(),
                quotes: quote_service.clone(),
                fx: fx_service.clone(),
                base_currency: base_currency.clone(),
            }),
    );

    let allocation_service = Arc::new(
        AllocationService::new(holdings_service.clone(), taxonomy_service.clone())
            .with_account_service(account_service.clone()),
    );
    let spending_dashboard = build_spending_dashboard(
        &pool,
        &writer,
        activity_repository,
        account_repository,
        taxonomy_service.clone(),
        fx_service.clone(),
    );

    let now = chrono::Utc::now();
    if let Err(err) = app_sync_repository
        .prune_sync_outbox(
            now - chrono::Duration::days(7),
            now - chrono::Duration::days(30),
        )
        .await
    {
        log::warn!("Failed to prune local sync outbox: {}", err);
    }

    Ok((
        Arc::new(CoreContext {
            base_currency,
            timezone,
            settings_service,
            account_service,
            activity_service,
            asset_service,
            quote_service,
            fx_service,
            snapshot_service,
            holdings_service,
            valuation_service,
            performance_service,
            portfolio_service,
            portfolio_coordinator,
            net_worth_service,
            taxonomy_service,
            income_service,
            alternative_asset_service,
            goal_service,
            allocation_service,
            spending_dashboard,
            domain_event_sink,
            addon_service,
            secret_store,
            rating_instance_id,
        }),
        events,
    ))
}

/// The Spending services its dashboard page reads, wired as on desktop.
fn build_spending_dashboard(
    pool: &Arc<db::DbPool>,
    writer: &WriteHandle,
    activities: Arc<ActivityRepository>,
    accounts: Arc<AccountRepository>,
    taxonomies: Arc<TaxonomyService>,
    fx: Arc<FxService>,
) -> SpendingDashboardService {
    let settings = Arc::new(SpendingSettingsService::new(Arc::new(
        spending::settings::SpendingSettingsRepository::new(pool.clone(), writer.clone()),
    )));
    let assignments = Arc::new(
        spending::activity_assignments::ActivityTaxonomyAssignmentRepository::new(
            pool.clone(),
            writer.clone(),
        ),
    );
    let assignment_service = Arc::new(ActivityTaxonomyAssignmentService::new(assignments.clone()));
    let event_tags = Arc::new(spending::activity_events::ActivityEventsRepository::new(
        pool.clone(),
        writer.clone(),
    ));
    let splits = Arc::new(spending::activity_splits::ActivitySplitRepository::new(
        pool.clone(),
        writer.clone(),
    ));
    let events = Arc::new(EventsService::new(
        Arc::new(spending::events::EventTypesRepository::new(
            pool.clone(),
            writer.clone(),
        )),
        Arc::new(spending::events::EventsRepository::new(
            pool.clone(),
            writer.clone(),
        )),
        activities.clone(),
        event_tags.clone(),
    ));
    let cash_activities = Arc::new(CashActivityService::new(
        activities.clone(),
        accounts.clone(),
        settings.clone(),
        assignment_service.clone(),
        splits.clone(),
        event_tags.clone(),
        events.clone(),
        fx.clone(),
        taxonomies.clone(),
    ));
    SpendingDashboardService {
        analytics: Arc::new(AnalyticsService::new(
            activities.clone(),
            accounts.clone(),
            assignments.clone(),
            splits.clone(),
            settings.clone(),
            taxonomies.clone(),
            events,
            fx.clone(),
            event_tags,
        )),
        budget: Arc::new(BudgetService::new(
            Arc::new(spending::budget::BudgetRepository::new(
                pool.clone(),
                writer.clone(),
            )),
            activities,
            accounts.clone(),
            assignments,
            splits,
            settings.clone(),
            taxonomies.clone(),
            fx,
        )),
        rules: Arc::new(CategorizationRulesService::new(
            Arc::new(
                spending::categorization_rules::CategorizationRulesRepository::new(
                    pool.clone(),
                    writer.clone(),
                ),
            ),
            cash_activities.clone(),
            assignment_service,
        )),
        cash_activities,
        settings,
        taxonomies,
        accounts,
    }
}

/// Mirrors the desktop `update_settings` command: a base-currency change
/// backfills quote history; a timezone change only recalculates.
pub(crate) fn recalculation_for_settings_change(
    base_currency_changed: bool,
    timezone_changed: bool,
) -> Option<wealthfolio_core::quotes::MarketSyncMode> {
    use wealthfolio_core::quotes::MarketSyncMode;
    if base_currency_changed {
        Some(MarketSyncMode::BackfillHistory {
            asset_ids: None,
            days: wealthfolio_core::quotes::DEFAULT_HISTORY_DAYS,
        })
    } else if timezone_changed {
        Some(MarketSyncMode::None)
    } else {
        None
    }
}
