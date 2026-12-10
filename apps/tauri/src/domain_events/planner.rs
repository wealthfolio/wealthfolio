//! Event planning functions for translating domain events into actions.
//!
//! These functions analyze batches of domain events and determine what
//! platform-specific actions need to be triggered.

use std::collections::HashSet;

use wealthfolio_core::accounts::TrackingMode;
use wealthfolio_core::events::DomainEvent;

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

/// Plans broker sync for eligible tracking mode changes.
///
/// Returns account IDs that need broker sync when:
/// - is_connected == true
/// - old_mode != new_mode
/// - Transition is: NOT_SET -> TRANSACTIONS/HOLDINGS or HOLDINGS -> TRANSACTIONS
pub fn plan_broker_sync(events: &[DomainEvent]) -> Vec<String> {
    let mut account_ids = Vec::new();

    for event in events {
        if let DomainEvent::TrackingModeChanged {
            account_id,
            old_mode,
            new_mode,
            is_connected,
        } = event
        {
            // Skip if not connected or mode didn't change
            if !is_connected || old_mode == new_mode {
                continue;
            }

            // Check for eligible transitions:
            // - NOT_SET -> TRANSACTIONS
            // - NOT_SET -> HOLDINGS
            // - HOLDINGS -> TRANSACTIONS
            let eligible = matches!(
                (old_mode, new_mode),
                (TrackingMode::NotSet, TrackingMode::Transactions)
                    | (TrackingMode::NotSet, TrackingMode::Holdings)
                    | (TrackingMode::Holdings, TrackingMode::Transactions)
            );

            if eligible {
                account_ids.push(account_id.clone());
            }
        }
    }

    account_ids
}

/// Plans an auto-categorization pass over spending accounts touched by this batch.
///
/// Returns the unique set of opted-in spending account IDs that appeared in any
/// `ActivitiesChanged` event. Empty result means no work to do.
///
/// Other events (DeviceSyncPullComplete, asset events, holdings events, account
/// events, tracking-mode changes) are intentionally ignored:
///   - device-sync propagates `activity_taxonomy_assignments` rows directly, so
///     newly-pulled activities arrive pre-categorized; rerunning rules would be
///     redundant and could clash with sync conflict resolution.
///   - asset / holdings / account events don't change spending activities.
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
    fn test_plan_broker_sync_not_connected() {
        let events = vec![DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode: TrackingMode::NotSet,
            new_mode: TrackingMode::Transactions,
            is_connected: false, // Not connected
        }];

        let result = plan_broker_sync(&events);
        assert!(result.is_empty());
    }

    #[test]
    fn test_plan_broker_sync_eligible_transition() {
        let events = vec![DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode: TrackingMode::NotSet,
            new_mode: TrackingMode::Transactions,
            is_connected: true,
        }];

        let result = plan_broker_sync(&events);
        assert_eq!(result, vec!["acc1".to_string()]);
    }

    #[test]
    fn test_plan_broker_sync_ineligible_transition() {
        // TRANSACTIONS -> HOLDINGS is not an eligible transition
        let events = vec![DomainEvent::TrackingModeChanged {
            account_id: "acc1".to_string(),
            old_mode: TrackingMode::Transactions,
            new_mode: TrackingMode::Holdings,
            is_connected: true,
        }];

        let result = plan_broker_sync(&events);
        assert!(result.is_empty());
    }

    // ── plan_categorization_job ──────────────────────────────────────────────

    fn opted_in(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn test_plan_categorization_job_filters_to_opted_in_accounts() {
        let events = vec![DomainEvent::ActivitiesChanged {
            account_ids: vec!["acc1".to_string(), "acc2".to_string(), "acc3".to_string()],
            asset_ids: vec![],
            currencies: vec![],
            earliest_activity_at_utc: None,
        }];
        // Only acc1 and acc3 are opted into spending.
        let result = plan_categorization_job(&events, &opted_in(&["acc1", "acc3"]));
        let mut sorted = result.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["acc1".to_string(), "acc3".to_string()]);
    }

    #[test]
    fn test_plan_categorization_job_empty_when_no_overlap() {
        let events = vec![DomainEvent::ActivitiesChanged {
            account_ids: vec!["acc-non-spending".to_string()],
            asset_ids: vec![],
            currencies: vec![],
            earliest_activity_at_utc: None,
        }];
        let result = plan_categorization_job(&events, &opted_in(&["acc-spending"]));
        assert!(result.is_empty());
    }

    #[test]
    fn test_plan_categorization_job_empty_when_no_activity_events() {
        let events = vec![
            DomainEvent::AssetsCreated {
                asset_ids: vec!["AAPL".to_string()],
            },
            DomainEvent::device_sync_pull_complete(),
            DomainEvent::holdings_changed(vec!["acc1".to_string()], vec![]),
        ];
        // Device sync, asset events, and holdings changes must not trigger categorization.
        let result = plan_categorization_job(&events, &opted_in(&["acc1"]));
        assert!(result.is_empty());
    }

    #[test]
    fn test_plan_categorization_job_coalesces_multiple_events() {
        let events = vec![
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc1".to_string()],
                asset_ids: vec![],
                currencies: vec![],
                earliest_activity_at_utc: None,
            },
            DomainEvent::ActivitiesChanged {
                account_ids: vec!["acc1".to_string(), "acc2".to_string()],
                asset_ids: vec![],
                currencies: vec![],
                earliest_activity_at_utc: None,
            },
        ];
        let result = plan_categorization_job(&events, &opted_in(&["acc1", "acc2"]));
        let mut sorted = result.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["acc1".to_string(), "acc2".to_string()]);
    }

    #[test]
    fn test_plan_categorization_job_empty_opted_in_yields_no_work() {
        let events = vec![DomainEvent::ActivitiesChanged {
            account_ids: vec!["acc1".to_string()],
            asset_ids: vec![],
            currencies: vec![],
            earliest_activity_at_utc: None,
        }];
        let result = plan_categorization_job(&events, &HashSet::new());
        assert!(result.is_empty());
    }
}
