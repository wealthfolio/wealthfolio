//! End-to-end integration tests exercising the real `BrokerSyncService` against
//! real SQLite repositories (archived target preview/live parity, incremental
//! staged-draft protection, account matching, and live-binding replacement guards).
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod common;

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use diesel::prelude::*;
use rust_decimal::Decimal;
use wealthfolio_connect::broker::{
    AccountUniversalActivity, AccountUniversalActivityCurrency, AccountUniversalActivityExchange,
    AccountUniversalActivitySymbol, AccountUniversalActivitySymbolType, BrokerAccount,
    BrokerSyncService, BrokerSyncServiceTrait,
};
use wealthfolio_connect::platform::Platform;
use wealthfolio_core::accounts::{
    AccountService, AccountServiceTrait, NewAccount, TrackingMode, INSTITUTION_ACCOUNT_ID_META_KEY,
};
use wealthfolio_core::activities::{
    ActivityRepositoryTrait, ActivityService, ActivityStatus, ActivityUpsert,
    RELINK_CANDIDATE_ACTIVITY_ID_META_KEY,
};
use wealthfolio_core::assets::{
    AssetKind, AssetService, AssetServiceTrait, InstrumentType, NewAsset,
};
use wealthfolio_core::events::NoOpDomainEventSink;
use wealthfolio_core::fx::{FxService, FxServiceTrait};
use wealthfolio_core::quotes::QuoteService;
use wealthfolio_core::secrets::SecretStore;
use wealthfolio_core::taxonomies::{TaxonomyService, TaxonomyServiceTrait};
use wealthfolio_core::{Error, QuoteMode, Result};
use wealthfolio_storage_sqlite::accounts::AccountRepository;
use wealthfolio_storage_sqlite::activities::ActivityRepository;
use wealthfolio_storage_sqlite::assets::AssetRepository;
use wealthfolio_storage_sqlite::db;
use wealthfolio_storage_sqlite::fx::FxRepository;
use wealthfolio_storage_sqlite::market_data::{MarketDataRepository, QuoteSyncStateRepository};
use wealthfolio_storage_sqlite::portfolio::snapshot::SnapshotRepository;
use wealthfolio_storage_sqlite::schema::{accounts, activities};
use wealthfolio_storage_sqlite::sync::{
    BrokerSyncStateRepository, ImportRunRepository, PlatformRepository,
};
use wealthfolio_storage_sqlite::taxonomies::TaxonomyRepository;

struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get_secret(&self, _: &str) -> Result<Option<String>> {
        Ok(None)
    }
    fn set_secret(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn delete_secret(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

struct RealBrokerStack {
    pool: Arc<db::DbPool>,
    account_service: Arc<AccountService>,
    asset_service: Arc<AssetService>,
    activity_repository: Arc<ActivityRepository>,
    platform_repository: Arc<PlatformRepository>,
    broker_service: BrokerSyncService,
    _dir: common::TestDir,
}

async fn setup_real_broker_stack() -> RealBrokerStack {
    let dir = common::TestDir::new();
    let access = db::DbAccess::plaintext(dir.path().join("app.db").to_str().unwrap());
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    let pool = access.create_pool().unwrap();
    diesel::sql_query("UPDATE market_data_providers SET enabled=0")
        .execute(&mut db::get_connection(&pool).unwrap())
        .unwrap();

    let (writer, _task) = db::write_actor::spawn_writer_with_sync_state(
        (*pool).clone(),
        Arc::new(|| {}),
        Arc::default(),
    )
    .unwrap();

    let event_sink = Arc::new(NoOpDomainEventSink);
    let account_repo = Arc::new(AccountRepository::new(pool.clone(), writer.clone()));
    let asset_repo = Arc::new(AssetRepository::new(pool.clone(), writer.clone()));
    let activity_repo = Arc::new(ActivityRepository::new(pool.clone(), writer.clone()));
    let market_data_repo = Arc::new(MarketDataRepository::new(pool.clone(), writer.clone()));
    let quote_sync_repo = Arc::new(QuoteSyncStateRepository::new(pool.clone(), writer.clone()));
    let fx_repo = Arc::new(FxRepository::new(pool.clone(), writer.clone()));
    let platform_repo = Arc::new(PlatformRepository::new(pool.clone(), writer.clone()));
    let broker_sync_state_repo =
        Arc::new(BrokerSyncStateRepository::new(pool.clone(), writer.clone()));
    let import_run_repo = Arc::new(ImportRunRepository::new(pool.clone(), writer.clone()));
    let snapshot_repo = Arc::new(SnapshotRepository::new(pool.clone(), writer.clone()));

    let fx_service = Arc::new(FxService::new(fx_repo).with_event_sink(event_sink.clone()));
    fx_service.initialize().unwrap();

    let base_currency = Arc::new(RwLock::new("USD".to_string()));
    let account_service = Arc::new(AccountService::new(
        account_repo,
        fx_service.clone(),
        base_currency,
        event_sink.clone(),
        asset_repo.clone(),
        quote_sync_repo.clone(),
    ));

    let quote_service = Arc::new(
        QuoteService::new(
            market_data_repo.clone(),
            quote_sync_repo,
            market_data_repo,
            asset_repo.clone(),
            activity_repo.clone(),
            Arc::new(NoSecrets),
        )
        .await
        .unwrap(),
    );
    let taxonomy_service: Arc<dyn TaxonomyServiceTrait> = Arc::new(TaxonomyService::new(Arc::new(
        TaxonomyRepository::new(pool.clone(), writer.clone()),
    )));
    let asset_service = Arc::new(
        AssetService::with_taxonomy_service(asset_repo, quote_service.clone(), taxonomy_service)
            .unwrap(),
    );
    let activity_service = Arc::new(ActivityService::new(
        activity_repo.clone(),
        account_service.clone(),
        asset_service.clone(),
        fx_service,
        quote_service,
    ));

    let broker_service = BrokerSyncService::new(
        account_service.clone(),
        asset_service.clone(),
        activity_service,
        activity_repo.clone(),
        platform_repo.clone(),
        broker_sync_state_repo,
        import_run_repo,
        snapshot_repo,
    );

    RealBrokerStack {
        pool,
        account_service,
        asset_service,
        activity_repository: activity_repo,
        platform_repository: platform_repo,
        broker_service,
        _dir: dir,
    }
}

#[tokio::test]
async fn archived_target_preview_and_live_reconciliation_agree_without_duplicating_history() {
    let stack = setup_real_broker_stack().await;

    // 1. Seed a real equity asset (canonical MIC NEOE) and an archived broker account.
    let aapl = stack
        .asset_service
        .create_asset(NewAsset {
            id: None,
            kind: AssetKind::Investment,
            name: Some("Apple Inc.".to_string()),
            display_code: Some("AAPL".to_string()),
            notes: None,
            metadata: None,
            quote_mode: QuoteMode::Market,
            quote_ccy: "USD".to_string(),
            instrument_type: Some(InstrumentType::Equity),
            instrument_symbol: Some("AAPL".to_string()),
            instrument_exchange_mic: Some("NEOE".to_string()),
            ..NewAsset::default()
        })
        .await
        .unwrap();

    let archived_acc = stack
        .account_service
        .create_account(NewAccount {
            id: Some("acc-archived".to_string()),
            name: "Archived TFSA".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: Some("51234567".to_string()),
            meta: Some(
                serde_json::json!({ INSTITUTION_ACCOUNT_ID_META_KEY: "inst-arch-1" }).to_string(),
            ),
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("st-old-1".to_string()),
            is_archived: true,
            tracking_mode: TrackingMode::Transactions,
        })
        .await
        .unwrap();
    assert!(archived_acc.is_archived);

    // 2. Seed existing local history on the archived account.
    stack
        .activity_repository
        .bulk_upsert(vec![
            ActivityUpsert {
                id: "perm-buy".to_string(),
                account_id: archived_acc.id.clone(),
                asset_id: Some(aapl.id.clone()),
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2026-01-10T00:00:00Z".to_string(),
                quantity: Some(Decimal::new(10, 0)),
                unit_price: Some(Decimal::new(100, 0)),
                currency: "USD".to_string(),
                fee: Some(Decimal::new(5, 0)),
                tax: None,
                // Stored final cash = gross (1000) + fee (5) = 1005.
                amount: Some(Decimal::new(1005, 0)),
                status: Some(ActivityStatus::Posted),
                notes: Some("Buy AAPL".to_string()),
                fx_rate: None,
                metadata: Some(r#"{"external_reference_id":"ext-buy-1"}"#.to_string()),
                needs_review: Some(false),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("old-buy-1".to_string()),
                source_group_id: None,
                idempotency_key: Some("k-old-buy".to_string()),
                import_run_id: None,
            },
            ActivityUpsert {
                id: "perm-dep-edited".to_string(),
                account_id: archived_acc.id.clone(),
                asset_id: None,
                activity_type: "DEPOSIT".to_string(),
                subtype: None,
                activity_date: "2026-01-12T00:00:00Z".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(Decimal::ZERO),
                tax: None,
                amount: Some(Decimal::new(500, 0)),
                status: Some(ActivityStatus::Posted),
                notes: Some("User custom note".to_string()),
                fx_rate: None,
                metadata: Some(r#"{"external_reference_id":"ext-dep-1"}"#.to_string()),
                needs_review: Some(false),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("old-dep-1".to_string()),
                source_group_id: None,
                idempotency_key: Some("k-old-dep".to_string()),
                import_run_id: None,
            },
            ActivityUpsert {
                id: "perm-older-div".to_string(),
                account_id: archived_acc.id.clone(),
                asset_id: Some(aapl.id.clone()),
                activity_type: "DIVIDEND".to_string(),
                subtype: None,
                activity_date: "2025-11-01T00:00:00Z".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(Decimal::ZERO),
                tax: None,
                amount: Some(Decimal::new(25, 0)),
                status: Some(ActivityStatus::Posted),
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: Some(false),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("old-div-1".to_string()),
                source_group_id: None,
                idempotency_key: Some("k-old-div".to_string()),
                import_run_id: None,
            },
            ActivityUpsert {
                id: "perm-ambig-base".to_string(),
                account_id: archived_acc.id.clone(),
                asset_id: None,
                activity_type: "DEPOSIT".to_string(),
                subtype: None,
                activity_date: "2026-01-15T00:00:00Z".to_string(),
                quantity: None,
                unit_price: None,
                currency: "USD".to_string(),
                fee: Some(Decimal::ZERO),
                tax: None,
                amount: Some(Decimal::new(300, 0)),
                status: Some(ActivityStatus::Posted),
                notes: None,
                fx_rate: None,
                metadata: None,
                needs_review: Some(false),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("old-ambig-1".to_string()),
                source_group_id: None,
                idempotency_key: Some("k-old-ambig".to_string()),
                import_run_id: None,
            },
        ])
        .await
        .unwrap();

    // Mark perm-dep-edited as user-modified directly in SQLite.
    {
        let mut conn = db::get_connection(&stack.pool).unwrap();
        diesel::update(activities::table.find("perm-dep-edited"))
            .set(activities::is_user_modified.eq(1))
            .execute(&mut conn)
            .unwrap();
    }

    // 3. `has_local_activities` must return true even while the account is archived.
    assert!(stack
        .broker_service
        .has_local_activities(&archived_acc.id)
        .unwrap());

    // 4. Build a single incoming SnapTrade batch covering every reconciliation tier.
    let reconnected_broker = BrokerAccount {
        id: Some("st-new-1".to_string()),
        institution_account_id: Some("inst-arch-1".to_string()),
        name: Some("Reconnected TFSA".to_string()),
        account_type: Some("SECURITIES".to_string()),
        currency: Some("USD".to_string()),
        sync_enabled: true,
        ..BrokerAccount::default()
    };

    let incoming_batch = vec![
        // Trade with legacy venue alias "XNEO" (canonical NEOE), gross amount 1000 + fee 5 -> final 1005,
        // 1-day shift, new SnapTrade ID, same external_reference_id -> must match perm-buy in preview & live.
        AccountUniversalActivity {
            id: Some("new-buy-1".to_string()),
            provider_activity_id: Some("new-buy-1".to_string()),
            activity_type: Some("BUY".to_string()),
            trade_date: Some("2026-01-11T00:00:00Z".to_string()),
            units: Some(10.0),
            price: Some(100.0),
            amount: Some(1000.0),
            fee: Some(5.0),
            currency: Some(AccountUniversalActivityCurrency {
                code: Some("USD".to_string()),
                ..Default::default()
            }),
            symbol: Some(AccountUniversalActivitySymbol {
                symbol: Some("AAPL".to_string()),
                raw_symbol: Some("AAPL".to_string()),
                exchange: Some(AccountUniversalActivityExchange {
                    mic_code: Some("XNEO".to_string()),
                    ..Default::default()
                }),
                symbol_type: Some(AccountUniversalActivitySymbolType {
                    code: Some("cs".to_string()),
                    ..Default::default()
                }),
                currency: Some(AccountUniversalActivityCurrency {
                    code: Some("USD".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            external_reference_id: Some("ext-buy-1".to_string()),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("new-buy-1".to_string()),
            ..Default::default()
        },
        // User-edited deposit returning with new SnapTrade ID, 1-day shift, and different broker amount.
        AccountUniversalActivity {
            id: Some("new-dep-1".to_string()),
            provider_activity_id: Some("new-dep-1".to_string()),
            activity_type: Some("DEPOSIT".to_string()),
            trade_date: Some("2026-01-13T00:00:00Z".to_string()),
            amount: Some(490.0),
            fee: Some(0.0),
            currency: Some(AccountUniversalActivityCurrency {
                code: Some("USD".to_string()),
                ..Default::default()
            }),
            external_reference_id: Some("ext-dep-1".to_string()),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("new-dep-1".to_string()),
            ..Default::default()
        },
        // Shifted-date (+2 days) deposit without external_reference_id -> ambiguous duplicate (DRAFT).
        AccountUniversalActivity {
            id: Some("new-ambig-1".to_string()),
            provider_activity_id: Some("new-ambig-1".to_string()),
            activity_type: Some("DEPOSIT".to_string()),
            trade_date: Some("2026-01-17T00:00:00Z".to_string()),
            amount: Some(300.0),
            fee: Some(0.0),
            currency: Some(AccountUniversalActivityCurrency {
                code: Some("USD".to_string()),
                ..Default::default()
            }),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("new-ambig-1".to_string()),
            ..Default::default()
        },
        // Genuinely new deposit -> Tier 5 New.
        AccountUniversalActivity {
            id: Some("new-fresh-1".to_string()),
            provider_activity_id: Some("new-fresh-1".to_string()),
            activity_type: Some("DEPOSIT".to_string()),
            trade_date: Some("2026-02-01T00:00:00Z".to_string()),
            amount: Some(200.0),
            fee: Some(0.0),
            currency: Some(AccountUniversalActivityCurrency {
                code: Some("USD".to_string()),
                ..Default::default()
            }),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("new-fresh-1".to_string()),
            ..Default::default()
        },
    ];

    let active_ids = HashSet::from(["st-new-1".to_string()]);
    let asset_count_before = stack.asset_service.get_assets().unwrap().len();

    // 5. Read-only preview on the archived target account (before reactivation).
    let preview = stack
        .broker_service
        .preview_relink_activities(
            &reconnected_broker,
            &archived_acc.id,
            &active_ids,
            &incoming_batch,
            None,
            true,
            None,
        )
        .unwrap();
    assert!(preview.is_archived_target, "{preview:?}");
    assert_eq!(preview.matched_existing_count, 2, "{preview:?}");
    assert_eq!(preview.preserved_user_edits_count, 1);
    assert_eq!(preview.ambiguous_duplicates_count, 1);
    assert_eq!(preview.new_activities_count, 1);
    assert_eq!(preview.retained_older_history_count, 1);
    assert_eq!(
        stack.asset_service.get_assets().unwrap().len(),
        asset_count_before,
        "preview must perform zero asset writes"
    );

    // 6. Rebind WITHOUT reactivating (`reactivate_if_archived: false`) and run live reconciliation
    //    on the EXACT same batch: preview and live MUST agree and produce zero duplicates.
    let rebound = stack
        .broker_service
        .rebind_broker_account_to_existing(
            &archived_acc.id,
            &reconnected_broker,
            &active_ids,
            false,
            false,
        )
        .await
        .unwrap();
    assert!(rebound.is_archived);
    assert_eq!(rebound.provider_account_id.as_deref(), Some("st-new-1"));

    let (_upserted, _assets, _new_ids, needs_review, live_counts) = stack
        .broker_service
        .reconcile_and_upsert_account_activities(
            archived_acc.id.clone(),
            None,
            incoming_batch.clone(),
        )
        .await
        .unwrap();

    assert_eq!(live_counts.matched_existing, preview.matched_existing_count);
    assert_eq!(
        live_counts.preserved_user_edits,
        preview.preserved_user_edits_count
    );
    assert_eq!(
        live_counts.ambiguous_duplicates,
        preview.ambiguous_duplicates_count
    );
    assert_eq!(live_counts.new_activities, preview.new_activities_count);
    assert_eq!(
        live_counts.retained_older_history,
        preview.retained_older_history_count
    );
    assert_eq!(needs_review, 1);

    let persisted = stack
        .activity_repository
        .get_activities_by_account_ids_including_archived(std::slice::from_ref(&archived_acc.id))
        .unwrap();
    // 4 original + 1 staged ambiguous draft + 1 genuinely new = 6 total (zero duplicates).
    assert_eq!(persisted.len(), 6);

    let buy_row = persisted.iter().find(|a| a.id == "perm-buy").unwrap();
    assert_eq!(buy_row.source_record_id.as_deref(), Some("new-buy-1"));

    let edited_row = persisted
        .iter()
        .find(|a| a.id == "perm-dep-edited")
        .unwrap();
    assert_eq!(edited_row.source_record_id.as_deref(), Some("new-dep-1"));
    assert_eq!(edited_row.amount, Some(Decimal::new(500, 0)));
    assert_eq!(edited_row.notes.as_deref(), Some("User custom note"));
    assert!(edited_row.is_user_modified);

    let staged_row = persisted.iter().find(|a| a.id == "new-ambig-1").unwrap();
    assert_eq!(staged_row.status, ActivityStatus::Draft);
    assert!(staged_row.needs_review);
    assert_eq!(
        staged_row
            .metadata
            .as_ref()
            .and_then(|m| m.get(RELINK_CANDIDATE_ACTIVITY_ID_META_KEY))
            .and_then(serde_json::Value::as_str),
        Some("perm-ambig-base")
    );

    // 7. Subsequent incremental sync (reconcile_mode = false) must NOT overwrite
    //    `relink_candidate_activity_id` on the staged draft, even while archived.
    let (inc_upserted, _, _, inc_review) = stack
        .broker_service
        .upsert_account_activities(
            archived_acc.id.clone(),
            None,
            vec![incoming_batch[2].clone()],
        )
        .await
        .unwrap();
    assert_eq!(inc_upserted, 0);
    assert_eq!(inc_review, 1);

    let after_inc = stack
        .activity_repository
        .get_activity("new-ambig-1")
        .unwrap();
    assert_eq!(
        after_inc
            .metadata
            .as_ref()
            .and_then(|m| m.get(RELINK_CANDIDATE_ACTIVITY_ID_META_KEY))
            .and_then(serde_json::Value::as_str),
        Some("perm-ambig-base")
    );
}

#[tokio::test]
async fn real_broker_service_holds_relink_auto_creates_second_tfsa_and_blocks_live_rebind() {
    let stack = setup_real_broker_stack().await;

    stack
        .platform_repository
        .upsert(
            Platform {
                id: "QUESTRADE".to_string(),
                name: Some("Questrade".to_string()),
                url: "https://questrade.com".to_string(),
                external_id: None,
                kind: "BROKERAGE".to_string(),
                website_url: None,
                logo_url: None,
            }
            .into(),
        )
        .await
        .unwrap();

    // Live-connected TFSA (sync_enabled = false on Connect, still present in live feed).
    let live_tfsa = stack
        .account_service
        .create_account(NewAccount {
            id: Some("acc-live-tfsa".to_string()),
            name: "Live TFSA".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "CAD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: Some("QUESTRADE".to_string()),
            account_number: None,
            meta: Some(
                serde_json::json!({
                    INSTITUTION_ACCOUNT_ID_META_KEY: "inst-live",
                    "raw_type": "TFSA"
                })
                .to_string(),
            ),
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("st-live-disabled".to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
        })
        .await
        .unwrap();

    // Orphaned RRSP whose previous SnapTrade account ID disappeared after reconnect.
    let orphan_rrsp = stack
        .account_service
        .create_account(NewAccount {
            id: Some("acc-orphan-rrsp".to_string()),
            name: "My RRSP".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "CAD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: Some("QUESTRADE".to_string()),
            account_number: None,
            meta: Some(
                serde_json::json!({
                    INSTITUTION_ACCOUNT_ID_META_KEY: "inst-orphan",
                    "raw_type": "RRSP"
                })
                .to_string(),
            ),
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("st-old-deleted".to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
        })
        .await
        .unwrap();

    let live_disabled_sibling = BrokerAccount {
        id: Some("st-live-disabled".to_string()),
        institution_account_id: Some("inst-live".to_string()),
        institution_name: Some("Questrade".to_string()),
        name: Some("Live TFSA".to_string()),
        account_type: Some("SECURITIES".to_string()),
        raw_type: Some("TFSA".to_string()),
        currency: Some("CAD".to_string()),
        sync_enabled: false,
        ..BrokerAccount::default()
    };
    let brand_new_tfsa = BrokerAccount {
        id: Some("st-second-tfsa".to_string()),
        institution_account_id: Some("inst-second-tfsa".to_string()),
        institution_name: Some("Questrade".to_string()),
        name: Some("Second TFSA".to_string()),
        account_type: Some("SECURITIES".to_string()),
        raw_type: Some("TFSA".to_string()),
        currency: Some("CAD".to_string()),
        sync_enabled: true,
        ..BrokerAccount::default()
    };
    let reconnected_rrsp = BrokerAccount {
        id: Some("st-reconnected-rrsp".to_string()),
        institution_account_id: Some("inst-orphan".to_string()),
        institution_name: Some("Questrade".to_string()),
        name: Some("RRSP".to_string()),
        account_type: Some("SECURITIES".to_string()),
        raw_type: Some("RRSP".to_string()),
        currency: Some("CAD".to_string()),
        sync_enabled: true,
        ..BrokerAccount::default()
    };

    let all_live_ids = HashSet::from([
        "st-live-disabled".to_string(),
        "st-second-tfsa".to_string(),
        "st-reconnected-rrsp".to_string(),
    ]);

    // 1. sync_accounts_with_active_ids auto-creates brand_new_tfsa and holds reconnected_rrsp.
    let sync_res = stack
        .broker_service
        .sync_accounts_with_active_ids(
            vec![brand_new_tfsa.clone(), reconnected_rrsp.clone()],
            all_live_ids.clone(),
        )
        .await
        .unwrap();
    assert_eq!(sync_res.created, 1);
    assert_eq!(sync_res.pending_relinks.len(), 1);
    assert_eq!(
        sync_res.pending_relinks[0].provider_account_id,
        "st-reconnected-rrsp"
    );
    assert_eq!(
        sync_res.pending_relinks[0]
            .recommended_account_id
            .as_deref(),
        Some(orphan_rrsp.id.as_str())
    );

    // Verify reconnected_rrsp was NOT inserted into `accounts`.
    let all_local_ids: Vec<Option<String>> = {
        let mut conn = db::get_connection(&stack.pool).unwrap();
        accounts::table
            .select(accounts::provider_account_id)
            .load(&mut conn)
            .unwrap()
    };
    assert!(all_local_ids.contains(&Some("st-second-tfsa".to_string())));
    assert!(!all_local_ids.contains(&Some("st-reconnected-rrsp".to_string())));

    // 2. list_relink_candidates returns the same pending relink.
    let candidates = stack
        .broker_service
        .list_relink_candidates(&[
            live_disabled_sibling,
            brand_new_tfsa,
            reconnected_rrsp.clone(),
        ])
        .unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].provider_account_id, "st-reconnected-rrsp");

    // 3. rebind_broker_account_to_existing refuses to overwrite live-connected `live_tfsa`
    //    when replace_existing_binding = false, and succeeds when true.
    let blocked = stack
        .broker_service
        .rebind_broker_account_to_existing(
            &live_tfsa.id,
            &reconnected_rrsp,
            &all_live_ids,
            false,
            false,
        )
        .await;
    assert!(matches!(blocked, Err(Error::Validation(_))));

    let allowed = stack
        .broker_service
        .rebind_broker_account_to_existing(
            &live_tfsa.id,
            &reconnected_rrsp,
            &all_live_ids,
            false,
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        allowed.provider_account_id.as_deref(),
        Some("st-reconnected-rrsp")
    );
}
