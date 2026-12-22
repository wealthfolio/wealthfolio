//! Event planning functions for domain events.
//!
//! These functions analyze batches of domain events and determine what actions
//! to take (portfolio recalculation, broker sync, asset enrichment).

use std::collections::HashSet;

use wealthfolio_core::{accounts::TrackingMode, events::DomainEvent, quotes::MarketSyncMode};

use crate::api::shared::PortfolioJobConfig;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetClassificationChangePlan {
    pub asset_ids: Vec<String>,
    pub taxonomy_ids: Vec<String>,
}

/// Plans a UI cache refresh for asset classification changes.
pub fn plan_asset_classification_change(
    events: &[DomainEvent],
) -> Option<AssetClassificationChangePlan> {
    let mut asset_ids: HashSet<String> = HashSet::new();
    let mut taxonomy_ids: HashSet<String> = HashSet::new();
    let mut has_event = false;

    for event in events {
        if let DomainEvent::AssetClassificationsChanged {
            asset_ids: changed_asset_ids,
            taxonomy_ids: changed_taxonomy_ids,
        } = event
        {
            has_event = true;
            asset_ids.extend(
                changed_asset_ids
                    .iter()
                    .filter(|id| !id.is_empty())
                    .cloned(),
            );
            taxonomy_ids.extend(
                changed_taxonomy_ids
                    .iter()
                    .filter(|id| !id.is_empty())
                    .cloned(),
            );
        }
    }

    if !has_event {
        return None;
    }

    let mut asset_ids = asset_ids.into_iter().collect::<Vec<_>>();
    asset_ids.sort();
    let mut taxonomy_ids = taxonomy_ids.into_iter().collect::<Vec<_>>();
    taxonomy_ids.sort();

    Some(AssetClassificationChangePlan {
        asset_ids,
        taxonomy_ids,
    })
}

/// Plans a portfolio job from a batch of domain events.
///
/// Merges account_ids and asset_ids from ActivitiesChanged, HoldingsChanged,
/// AccountsChanged, and AssetsUpdated events. Also carries through asset IDs
/// from AssetsCreated when a recalc-triggering event exists in the same batch.
///
/// Returns None if no events require portfolio recalculation.
pub fn plan_portfolio_job(events: &[DomainEvent]) -> Option<PortfolioJobConfig> {
    let mut account_ids: HashSet<String> = HashSet::new();
    let mut asset_ids: HashSet<String> = HashSet::new();
    let mut has_recalc_event = false;
    let mut recalculate_all_accounts = false;
    let mut sync_all_assets = false;
    // Price-only and incremental non-asset sync batches use saved quotes.
    let mut needs_market_sync = events.iter().any(|event| {
        !matches!(
            event,
            DomainEvent::PriceHistoryChanged
                | DomainEvent::AssetClassificationsChanged { .. }
                | DomainEvent::AssetsMerged { .. }
                | DomainEvent::DeviceSyncPullComplete { .. }
        )
    });

    for event in events {
        match event {
            DomainEvent::ActivitiesChanged {
                account_ids: acc_ids,
                asset_ids: ast_ids,
                ..
            } => {
                has_recalc_event = true;
                account_ids.extend(acc_ids.iter().filter(|id| !id.is_empty()).cloned());
                asset_ids.extend(ast_ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            DomainEvent::AssetSplitActivitiesChanged { asset_ids: ids, .. } => {
                has_recalc_event = true;
                recalculate_all_accounts = true;
                asset_ids.extend(ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            DomainEvent::HoldingsChanged {
                account_ids: acc_ids,
                asset_ids: ast_ids,
            } => {
                has_recalc_event = true;
                account_ids.extend(acc_ids.iter().filter(|id| !id.is_empty()).cloned());
                asset_ids.extend(ast_ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            DomainEvent::AccountsChanged {
                account_ids: acc_ids,
                ..
            } => {
                has_recalc_event = true;
                account_ids.extend(acc_ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            DomainEvent::DeviceSyncPullComplete { summary } => {
                if summary.affects_portfolio {
                    has_recalc_event = true;
                    recalculate_all_accounts = true;
                }
                if summary.full_market_sync {
                    needs_market_sync = true;
                    sync_all_assets = true;
                }
                if !summary.market_sync_asset_ids.is_empty() {
                    needs_market_sync = true;
                    asset_ids.extend(
                        summary
                            .market_sync_asset_ids
                            .iter()
                            .filter(|id| !id.is_empty())
                            .cloned(),
                    );
                }
            }
            DomainEvent::AssetsUpdated { asset_ids: ids } => {
                has_recalc_event = true;
                recalculate_all_accounts = true;
                asset_ids.extend(ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            // AssetsCreated: include IDs for sync (e.g., FX assets), but don't trigger recalc alone
            DomainEvent::AssetsCreated { asset_ids: ids } => {
                asset_ids.extend(ids.iter().filter(|id| !id.is_empty()).cloned());
            }
            // Saved prices changed: the quote triggers marked their holders
            // for a revalue; the job only has to run.
            DomainEvent::PriceHistoryChanged => {
                has_recalc_event = true;
                recalculate_all_accounts = true;
            }
            DomainEvent::AssetClassificationsChanged { .. } => {}
            DomainEvent::TrackingModeChanged {
                account_id,
                old_mode,
                new_mode,
                ..
            } => {
                if *old_mode == TrackingMode::Holdings
                    && *new_mode == TrackingMode::Transactions
                    && !account_id.is_empty()
                {
                    account_ids.insert(account_id.clone());
                    has_recalc_event = true;
                }
            }
            DomainEvent::AssetsMerged { .. } => {}
        }
    }

    if !has_recalc_event {
        return None;
    }

    Some(PortfolioJobConfig {
        account_ids: if recalculate_all_accounts || account_ids.is_empty() {
            None
        } else {
            Some(account_ids.into_iter().collect())
        },
        market_sync_mode: if !needs_market_sync {
            MarketSyncMode::None
        } else {
            MarketSyncMode::Incremental {
                asset_ids: if sync_all_assets || asset_ids.is_empty() {
                    None
                } else {
                    Some(asset_ids.into_iter().collect())
                },
            }
        },
        force_full: false,
    })
}

/// Plans broker sync for TrackingModeChanged events.
///
/// Returns account_ids that need broker sync. An account needs sync when:
/// - is_connected == true
/// - old_mode != new_mode
/// - Transition is: NOT_SET -> TRANSACTIONS/HOLDINGS or HOLDINGS -> TRANSACTIONS
pub fn plan_broker_sync(events: &[DomainEvent]) -> Vec<String> {
    let mut account_ids: Vec<String> = Vec::new();

    for event in events {
        if let DomainEvent::TrackingModeChanged {
            account_id,
            old_mode,
            new_mode,
            is_connected,
        } = event
        {
            if !is_connected {
                continue;
            }

            if old_mode == new_mode {
                continue;
            }

            // Check for eligible transitions:
            // NOT_SET -> TRANSACTIONS or HOLDINGS (initial sync)
            // HOLDINGS -> TRANSACTIONS (need transaction history)
            let needs_sync = matches!(
                (old_mode, new_mode),
                (TrackingMode::NotSet, TrackingMode::Transactions)
                    | (TrackingMode::NotSet, TrackingMode::Holdings)
                    | (TrackingMode::Holdings, TrackingMode::Transactions)
            );

            if needs_sync {
                account_ids.push(account_id.clone());
            }
        }
    }

    account_ids
}

/// Plans an auto-categorization pass over spending accounts touched by this
/// batch. Returns the unique set of opted-in spending account IDs that
/// appeared in any `ActivitiesChanged` or `AccountsChanged` event: saving an
/// account can add it to Spending. Empty result means no work.
///
/// Other events (DeviceSyncPullComplete, asset events, holdings events,
/// tracking-mode events) are intentionally ignored — sync already
/// propagates assignments, and the other events don't touch spend activities.
pub fn plan_categorization_job(
    events: &[DomainEvent],
    opted_in_accounts: &HashSet<String>,
) -> Vec<String> {
    let mut out: HashSet<String> = HashSet::new();
    for event in events {
        if let DomainEvent::ActivitiesChanged { account_ids, .. }
        | DomainEvent::AccountsChanged { account_ids, .. } = event
        {
            for id in account_ids {
                if opted_in_accounts.contains(id) {
                    out.insert(id.clone());
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Plans asset enrichment for AssetsCreated events.
///
/// Returns unique asset_ids that need enrichment.
pub fn plan_asset_enrichment(events: &[DomainEvent]) -> Vec<String> {
    let mut asset_ids: HashSet<String> = HashSet::new();

    for event in events {
        if let DomainEvent::AssetsCreated { asset_ids: ids } = event {
            for id in ids {
                if !id.is_empty() {
                    asset_ids.insert(id.clone());
                }
            }
        }
    }

    asset_ids.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plan_portfolio_job_merges_events() {
        let events = vec![
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc1".to_string()],
                asset_ids: vec!["AAPL".to_string()],
                currencies: vec!["USD".to_string()],
                earliest_activity_at_utc: None,
            },
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc2".to_string()],
                asset_ids: vec!["MSFT".to_string()],
                currencies: vec!["CAD".to_string()],
                earliest_activity_at_utc: None,
            },
        ];

        let config = plan_portfolio_job(&events).unwrap();
        let acc_ids = config.account_ids.unwrap();
        assert!(acc_ids.contains(&"acc1".to_string()));
        assert!(acc_ids.contains(&"acc2".to_string()));

        if let MarketSyncMode::Incremental { asset_ids } = config.market_sync_mode {
            let ids = asset_ids.unwrap();
            assert!(ids.contains(&"AAPL".to_string()));
            assert!(ids.contains(&"MSFT".to_string()));
        } else {
            panic!("Expected Incremental mode");
        }
    }

    #[test]
    fn test_split_activity_change_recalculates_all_accounts() {
        let events = vec![
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["edited-account".to_string()],
                asset_ids: vec!["VGT".to_string()],
                currencies: vec!["USD".to_string()],
                earliest_activity_at_utc: None,
            },
            DomainEvent::asset_split_activities_changed(vec!["VGT".to_string()], None),
        ];

        let config = plan_portfolio_job(&events).unwrap();

        assert!(config.account_ids.is_none());
    }

    #[test]
    fn test_assets_updated_keeps_all_account_scope_when_batched_with_holdings() {
        let events = vec![
            DomainEvent::holdings_changed(
                vec!["holdings-account".to_string()],
                vec!["AAPL".to_string()],
            ),
            DomainEvent::AssetsUpdated {
                asset_ids: vec!["AAPL".to_string()],
            },
        ];

        let config = plan_portfolio_job(&events).unwrap();
        assert!(config.account_ids.is_none());
    }

    #[test]
    fn test_plan_portfolio_job_accounts_changed_no_fake_fx_ids() {
        let events = vec![DomainEvent::AccountsChanged {
            account_ids: vec!["acc1".to_string()],
            currency_changes: vec![wealthfolio_core::events::CurrencyChange {
                account_id: "acc1".to_string(),
                old_currency: None,
                new_currency: "EUR".to_string(),
            }],
        }];

        let config = plan_portfolio_job(&events).unwrap();
        let acc_ids = config.account_ids.unwrap();
        assert!(acc_ids.contains(&"acc1".to_string()));

        // FX assets are synced via AssetsCreated events, not constructed from currencies
        if let MarketSyncMode::Incremental { asset_ids } = config.market_sync_mode {
            assert!(asset_ids.is_none());
        } else {
            panic!("Expected Incremental mode");
        }
    }

    #[test]
    fn test_plan_portfolio_job_assets_created_contributes_ids() {
        // AssetsCreated alone doesn't trigger recalc, but combined with
        // ActivitiesChanged, the created asset IDs are included for sync
        let events = vec![
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc1".to_string()],
                asset_ids: vec!["equity-uuid".to_string()],
                currencies: vec!["USD".to_string()],
                earliest_activity_at_utc: None,
            },
            DomainEvent::AssetsCreated {
                asset_ids: vec!["fx-uuid".to_string()],
            },
        ];

        let config = plan_portfolio_job(&events).unwrap();
        if let MarketSyncMode::Incremental { asset_ids } = config.market_sync_mode {
            let ids = asset_ids.unwrap();
            assert!(ids.contains(&"equity-uuid".to_string()));
            assert!(ids.contains(&"fx-uuid".to_string()));
        } else {
            panic!("Expected Incremental mode");
        }
    }

    #[test]
    fn test_plan_portfolio_job_returns_none_for_no_recalc_events() {
        let events = vec![DomainEvent::AssetsCreated {
            asset_ids: vec!["AAPL".to_string()],
        }];

        let config = plan_portfolio_job(&events);
        assert!(config.is_none());
    }

    #[test]
    fn test_plan_portfolio_job_assets_updated_triggers_recalc() {
        let events = vec![DomainEvent::AssetsUpdated {
            asset_ids: vec!["asset-1".to_string()],
        }];

        let config = plan_portfolio_job(&events).unwrap();
        assert!(config.account_ids.is_none());

        if let MarketSyncMode::Incremental { asset_ids } = config.market_sync_mode {
            assert_eq!(asset_ids, Some(vec!["asset-1".to_string()]));
        } else {
            panic!("Expected Incremental mode");
        }
    }

    #[test]
    fn test_plan_portfolio_job_device_sync_pull_complete_recalculates_all_accounts() {
        let events = vec![DomainEvent::device_sync_pull_complete()];

        let config = plan_portfolio_job(&events).expect("device sync should plan a job");

        assert!(config.account_ids.is_none());
        assert!(matches!(
            config.market_sync_mode,
            MarketSyncMode::Incremental { asset_ids: None }
        ));
    }

    #[test]
    fn test_plan_portfolio_job_device_sync_non_portfolio_pull_skips_recalc() {
        let events = vec![DomainEvent::device_sync_pull_complete_with_summary(
            wealthfolio_core::events::DeviceSyncPullSummary::default(),
        )];

        assert!(plan_portfolio_job(&events).is_none());
    }

    #[test]
    fn test_plan_portfolio_job_device_sync_activity_pull_skips_market_sync() {
        let mut summary = wealthfolio_core::events::DeviceSyncPullSummary::default();
        summary.record_applied(
            wealthfolio_core::sync::SyncEntity::Activity,
            "act-1",
            wealthfolio_core::sync::SyncOperation::Create,
        );
        let events = vec![DomainEvent::device_sync_pull_complete_with_summary(summary)];

        let config = plan_portfolio_job(&events).expect("activity pull should plan a recalc job");
        assert!(config.account_ids.is_none());
        assert_eq!(config.market_sync_mode, MarketSyncMode::None);
    }

    #[test]
    fn test_plan_portfolio_job_device_sync_asset_pull_scopes_market_sync() {
        let mut summary = wealthfolio_core::events::DeviceSyncPullSummary::default();
        summary.record_applied(
            wealthfolio_core::sync::SyncEntity::Asset,
            "asset-new",
            wealthfolio_core::sync::SyncOperation::Create,
        );
        let events = vec![DomainEvent::device_sync_pull_complete_with_summary(summary)];

        let config = plan_portfolio_job(&events).expect("asset pull should plan a recalc job");
        assert!(config.account_ids.is_none());
        assert_eq!(
            config.market_sync_mode,
            MarketSyncMode::Incremental {
                asset_ids: Some(vec!["asset-new".to_string()]),
            }
        );
    }

    #[test]
    fn test_plan_portfolio_job_asset_classifications_changed_does_not_trigger_recalc() {
        let events = vec![DomainEvent::asset_classifications_changed(
            vec!["asset-1".to_string()],
            vec!["asset_classes".to_string()],
        )];

        assert!(plan_portfolio_job(&events).is_none());
    }

    #[test]
    fn test_plan_asset_classification_change_deduplicates_ids() {
        let events = vec![
            DomainEvent::asset_classifications_changed(
                vec!["asset-2".to_string(), "asset-1".to_string()],
                vec!["regions".to_string()],
            ),
            DomainEvent::asset_classifications_changed(
                vec!["asset-1".to_string(), "".to_string()],
                vec!["regions".to_string(), "asset_classes".to_string()],
            ),
        ];

        let plan = plan_asset_classification_change(&events).unwrap();
        assert_eq!(
            plan.asset_ids,
            vec!["asset-1".to_string(), "asset-2".to_string()]
        );
        assert_eq!(
            plan.taxonomy_ids,
            vec!["asset_classes".to_string(), "regions".to_string()]
        );
    }

    #[test]
    fn test_plan_portfolio_job_holdings_to_transactions_triggers_recalc() {
        let events = vec![DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode: TrackingMode::Holdings,
            new_mode: TrackingMode::Transactions,
            is_connected: true,
        }];

        let config = plan_portfolio_job(&events).unwrap();
        assert_eq!(config.account_ids, Some(vec!["acc1".to_string()]));
    }

    #[test]
    fn test_plan_portfolio_job_transactions_to_holdings_does_not_trigger_recalc() {
        let events = vec![DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode: TrackingMode::Transactions,
            new_mode: TrackingMode::Holdings,
            is_connected: true,
        }];

        assert!(plan_portfolio_job(&events).is_none());
    }

    #[test]
    fn test_plan_broker_sync_filters_correctly() {
        let events = vec![
            // Should sync: NOT_SET -> TRANSACTIONS, connected
            DomainEvent::TrackingModeChanged {
                account_id: "acc1".to_string(),
                old_mode: TrackingMode::NotSet,
                new_mode: TrackingMode::Transactions,
                is_connected: true,
            },
            // Should NOT sync: same mode
            DomainEvent::TrackingModeChanged {
                account_id: "acc2".to_string(),
                old_mode: TrackingMode::Holdings,
                new_mode: TrackingMode::Holdings,
                is_connected: true,
            },
            // Should NOT sync: not connected
            DomainEvent::TrackingModeChanged {
                account_id: "acc3".to_string(),
                old_mode: TrackingMode::NotSet,
                new_mode: TrackingMode::Transactions,
                is_connected: false,
            },
            // Should sync: HOLDINGS -> TRANSACTIONS, connected
            DomainEvent::TrackingModeChanged {
                account_id: "acc4".to_string(),
                old_mode: TrackingMode::Holdings,
                new_mode: TrackingMode::Transactions,
                is_connected: true,
            },
            // Should NOT sync: TRANSACTIONS -> HOLDINGS (downgrade)
            DomainEvent::TrackingModeChanged {
                account_id: "acc5".to_string(),
                old_mode: TrackingMode::Transactions,
                new_mode: TrackingMode::Holdings,
                is_connected: true,
            },
        ];

        let accounts = plan_broker_sync(&events);
        assert_eq!(accounts.len(), 2);
        assert!(accounts.contains(&"acc1".to_string()));
        assert!(accounts.contains(&"acc4".to_string()));
    }

    #[test]
    fn test_plan_asset_enrichment_deduplicates() {
        let events = vec![
            DomainEvent::AssetsCreated {
                asset_ids: vec!["AAPL".to_string(), "MSFT".to_string()],
            },
            DomainEvent::AssetsCreated {
                asset_ids: vec!["AAPL".to_string(), "GOOG".to_string()],
            },
        ];

        let assets = plan_asset_enrichment(&events);
        assert_eq!(assets.len(), 3);
    }

    #[test]
    fn price_history_notifications_do_not_schedule_market_fetches() {
        let events = vec![
            DomainEvent::PriceHistoryChanged,
            DomainEvent::PriceHistoryChanged,
        ];
        let job = plan_portfolio_job(&events).unwrap();
        assert!(!job.market_sync_mode.requires_sync());
        assert!(job.account_ids.is_none());
    }

    #[test]
    fn price_history_notifications_preserve_other_portfolio_work() {
        let events = vec![
            DomainEvent::PriceHistoryChanged,
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc1".to_string()],
                asset_ids: vec![],
                currencies: vec![],
                earliest_activity_at_utc: None,
            },
        ];
        let job = plan_portfolio_job(&events).unwrap();
        assert!(job.account_ids.is_none());
        assert!(job.market_sync_mode.requires_sync());
    }
}
