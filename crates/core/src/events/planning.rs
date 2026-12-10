//! What a batch of domain events asks the host to do.
//!
//! Shared by every host's domain-event worker (desktop, server and the
//! native bridge), so a batch of events schedules the same work everywhere.

use std::collections::HashSet;

use crate::accounts::TrackingMode;
use crate::events::DomainEvent;
use crate::portfolio::coordinator::PortfolioJobRequest;
use crate::quotes::MarketSyncMode;

/// The portfolio job a batch of events calls for, or `None` when no event in
/// it changes what the portfolio projection reflects.
///
/// Account ids are merged from activity, holdings and account changes; a split,
/// an asset update, a price change or a device-sync pull widens the job to every
/// account. Asset ids from creations ride along for the market sync but never
/// trigger a job alone. Price-only and classification-only batches use the
/// saved quotes instead of syncing.
pub fn plan_portfolio_job(events: &[DomainEvent]) -> Option<PortfolioJobRequest> {
    let mut account_ids: HashSet<String> = HashSet::new();
    let mut asset_ids: HashSet<String> = HashSet::new();
    let mut has_recalc_event = false;
    let mut recalculate_all_accounts = false;
    let needs_market_sync = events.iter().any(|event| {
        !matches!(
            event,
            DomainEvent::PriceHistoryChanged
                | DomainEvent::AssetClassificationsChanged { .. }
                | DomainEvent::AssetsMerged { .. }
        )
    });
    let non_empty = |ids: &[String]| {
        ids.iter()
            .filter(|id| !id.is_empty())
            .cloned()
            .collect::<Vec<_>>()
    };

    for event in events {
        match event {
            DomainEvent::ActivitiesChanged {
                account_ids: changed_accounts,
                asset_ids: changed_assets,
                ..
            }
            | DomainEvent::HoldingsChanged {
                account_ids: changed_accounts,
                asset_ids: changed_assets,
            } => {
                has_recalc_event = true;
                account_ids.extend(non_empty(changed_accounts));
                asset_ids.extend(non_empty(changed_assets));
            }
            DomainEvent::AssetSplitActivitiesChanged {
                asset_ids: changed_assets,
                ..
            }
            | DomainEvent::AssetsUpdated {
                asset_ids: changed_assets,
            } => {
                has_recalc_event = true;
                recalculate_all_accounts = true;
                asset_ids.extend(non_empty(changed_assets));
            }
            DomainEvent::AccountsChanged {
                account_ids: changed_accounts,
                ..
            } => {
                has_recalc_event = true;
                account_ids.extend(non_empty(changed_accounts));
            }
            DomainEvent::DeviceSyncPullComplete | DomainEvent::PriceHistoryChanged => {
                has_recalc_event = true;
                recalculate_all_accounts = true;
            }
            DomainEvent::AssetsCreated { asset_ids: created } => {
                asset_ids.extend(non_empty(created));
            }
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
            DomainEvent::AssetClassificationsChanged { .. } | DomainEvent::AssetsMerged { .. } => {}
        }
    }

    if !has_recalc_event {
        return None;
    }

    Some(PortfolioJobRequest {
        account_ids: if recalculate_all_accounts || account_ids.is_empty() {
            None
        } else {
            Some(sorted(account_ids))
        },
        market_sync: if needs_market_sync {
            MarketSyncMode::Incremental {
                asset_ids: (!asset_ids.is_empty()).then(|| sorted(asset_ids)),
            }
        } else {
            MarketSyncMode::None
        },
        force_full: false,
    })
}

/// Newly created assets whose profile should be enriched from their provider.
pub fn plan_asset_enrichment(events: &[DomainEvent]) -> Vec<String> {
    let mut asset_ids: HashSet<String> = HashSet::new();
    for event in events {
        if let DomainEvent::AssetsCreated { asset_ids: created } = event {
            asset_ids.extend(created.iter().filter(|id| !id.is_empty()).cloned());
        }
    }
    sorted(asset_ids)
}

fn sorted(ids: HashSet<String>) -> Vec<String> {
    let mut ids: Vec<String> = ids.into_iter().collect();
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn merges_activity_and_account_changes() {
        let plan = plan_portfolio_job(&[
            DomainEvent::activities_changed(ids(&["a1"]), ids(&["AAPL"]), vec![], None),
            DomainEvent::accounts_changed(ids(&["a2", ""]), vec![]),
            DomainEvent::assets_created(ids(&["MSFT"])),
        ])
        .expect("activity changes call for a job");
        assert_eq!(plan.account_ids, Some(ids(&["a1", "a2"])));
        assert!(matches!(
            plan.market_sync,
            MarketSyncMode::Incremental { asset_ids: Some(ref assets) } if *assets == ids(&["AAPL", "MSFT"])
        ));
        assert!(!plan.force_full);
    }

    #[test]
    fn asset_creation_alone_is_not_a_job() {
        assert!(plan_portfolio_job(&[DomainEvent::assets_created(ids(&["AAPL"]))]).is_none());
        assert_eq!(
            plan_asset_enrichment(&[DomainEvent::assets_created(ids(&["B", "", "A"]))]),
            ids(&["A", "B"])
        );
    }

    #[test]
    fn price_changes_revalue_every_account_without_syncing() {
        let plan = plan_portfolio_job(&[DomainEvent::PriceHistoryChanged]).expect("job");
        assert_eq!(plan.account_ids, None);
        assert!(matches!(plan.market_sync, MarketSyncMode::None));
    }

    #[test]
    fn no_events_or_no_recalc_events_is_not_a_job() {
        assert!(plan_portfolio_job(&[]).is_none());
        assert!(
            plan_portfolio_job(&[DomainEvent::asset_classifications_changed(
                ids(&["asset-1"]),
                ids(&["asset_classes"]),
            )])
            .is_none()
        );
    }

    #[test]
    fn split_changes_recalculate_every_account() {
        let plan = plan_portfolio_job(&[
            DomainEvent::activities_changed(ids(&["edited"]), ids(&["VGT"]), ids(&["USD"]), None),
            DomainEvent::asset_split_activities_changed(ids(&["VGT"]), None),
        ])
        .expect("job");
        assert_eq!(plan.account_ids, None);
    }

    #[test]
    fn account_currency_changes_do_not_invent_fx_asset_ids() {
        let plan = plan_portfolio_job(&[DomainEvent::AccountsChanged {
            account_ids: ids(&["acc1"]),
            currency_changes: vec![crate::events::CurrencyChange {
                account_id: "acc1".to_string(),
                old_currency: Some("EUR".to_string()),
                new_currency: "GBP".to_string(),
            }],
        }])
        .expect("job");
        assert!(matches!(
            plan.market_sync,
            MarketSyncMode::Incremental { asset_ids: None }
        ));
    }

    #[test]
    fn only_holdings_to_transactions_tracking_changes_recalculate() {
        let change = |old_mode, new_mode| DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode,
            new_mode,
            is_connected: true,
        };
        let plan =
            plan_portfolio_job(&[change(TrackingMode::Holdings, TrackingMode::Transactions)])
                .expect("job");
        assert_eq!(plan.account_ids, Some(ids(&["acc1"])));
        assert!(
            plan_portfolio_job(&[change(TrackingMode::Transactions, TrackingMode::Holdings)])
                .is_none()
        );
    }

    #[test]
    fn asset_updates_sync_their_assets() {
        let plan =
            plan_portfolio_job(&[DomainEvent::assets_updated(ids(&["asset-1"]))]).expect("job");
        assert_eq!(plan.account_ids, None);
        assert!(matches!(
            plan.market_sync,
            MarketSyncMode::Incremental { asset_ids: Some(ref assets) } if *assets == ids(&["asset-1"])
        ));
    }

    #[test]
    fn device_sync_pulls_recalculate_every_account_with_a_full_sync() {
        let plan = plan_portfolio_job(&[DomainEvent::device_sync_pull_complete()]).expect("job");
        assert_eq!(plan.account_ids, None);
        assert!(matches!(
            plan.market_sync,
            MarketSyncMode::Incremental { asset_ids: None }
        ));
    }

    #[test]
    fn price_changes_keep_other_work_syncing() {
        let plan = plan_portfolio_job(&[
            DomainEvent::PriceHistoryChanged,
            DomainEvent::activities_changed(ids(&["acc1"]), vec![], vec![], None),
        ])
        .expect("job");
        assert_eq!(plan.account_ids, None);
        assert!(plan.market_sync.requires_sync());
    }

    #[test]
    fn enrichment_merges_and_deduplicates_created_assets() {
        assert_eq!(
            plan_asset_enrichment(&[
                DomainEvent::assets_created(ids(&["AAPL", "MSFT"])),
                DomainEvent::assets_created(ids(&["GOOG", "AAPL"])),
            ]),
            ids(&["AAPL", "GOOG", "MSFT"])
        );
    }

    #[test]
    fn asset_updates_widen_to_all_accounts() {
        let plan = plan_portfolio_job(&[
            DomainEvent::holdings_changed(ids(&["a1"]), ids(&["AAPL"])),
            DomainEvent::assets_updated(ids(&["AAPL"])),
        ])
        .expect("job");
        assert_eq!(plan.account_ids, None);
    }
}
