//! Event planning functions for domain events.
//!
//! These functions analyze batches of domain events and determine what actions
//! to take (portfolio recalculation, broker sync, asset enrichment).

use std::collections::HashSet;

use wealthfolio_core::{accounts::TrackingMode, events::DomainEvent};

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
/// appeared in any `ActivitiesChanged` event. Empty result means no work.
///
/// Other events (DeviceSyncPullComplete, asset events, holdings events,
/// account / tracking-mode events) are intentionally ignored — sync already
/// propagates assignments, and the other events don't touch spend activities.
pub fn plan_categorization_job(
    events: &[DomainEvent],
    opted_in_accounts: &HashSet<String>,
) -> Vec<String> {
    let mut out: HashSet<String> = HashSet::new();
    for event in events {
        if let DomainEvent::ActivitiesChanged { account_ids, .. } = event {
            for id in account_ids {
                if opted_in_accounts.contains(id) {
                    out.insert(id.clone());
                }
            }
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
