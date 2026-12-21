//! Captured accounting inputs for one holdings read. Storage captures these
//! together; core interprets them after the read transaction has ended.
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use chrono::NaiveDate;

use crate::accounts::{Account, TrackingMode};
use crate::activities::Activity;
use crate::assets::Asset;
use crate::fx::ExchangeRate;
use crate::lots::{LotDisposal, LotRecord};
use crate::portfolio::projection::{ActivityIssue, MarkerScope, ProjectionMarker};
use crate::portfolio::snapshot::{AccountStateSnapshot, SnapshotSource};

#[derive(Default)]
pub struct HoldingsRead {
    pub day: NaiveDate,
    pub accounts: Vec<Account>,
    pub snapshots: HashMap<String, AccountStateSnapshot>,
    pub unavailable_accounts: HashSet<String>,
    pub failed_accounts: HashSet<String>,
    pub assets: HashMap<String, Asset>,
    /// Requested accounts and their transitive transfer counterparties, plus
    /// split rows for held assets (including splits recorded in other accounts).
    pub activities: Vec<Activity>,
    /// Captured FX history, consumed when HoldingsService builds its converter.
    pub fx_rates: Vec<ExchangeRate>,
    pub lots: Vec<LotRecord>,
    pub accounts_with_open_lots: HashSet<String>,
    pub disposals: Vec<LotDisposal>,
    pub markers: Vec<ProjectionMarker>,
    pub issues: Vec<ActivityIssue>,
    /// Latest stored valuation day for each requested account, when present.
    pub last_valued: HashMap<String, NaiveDate>,
    pub base_currency: String,
    pub timezone: String,
}

/// Pending reason of an account with no calculated holdings to show yet.
/// Other pending accounts are returned with their last calculated holdings.
pub const CALCULATION_REQUIRED: &str = "CALCULATION_REQUIRED";

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IncompleteHoldingsAccount {
    pub account_id: String,
    pub status: &'static str,
    pub reason_code: &'static str,
}

impl IncompleteHoldingsAccount {
    /// The scope left this account's holdings out: it is unavailable, or has
    /// nothing calculated to show. Other pending accounts are included with
    /// their last calculated holdings.
    pub fn withholds_holdings(&self) -> bool {
        self.status != "pending" || self.reason_code == CALCULATION_REQUIRED
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsScope {
    pub holdings: Vec<super::Holding>,
    pub incomplete_accounts: Vec<IncompleteHoldingsAccount>,
}

impl HoldingsScope {
    pub fn require_complete(self) -> crate::Result<Vec<super::Holding>> {
        if self.incomplete_accounts.is_empty() {
            return Ok(self.holdings);
        }
        if self
            .incomplete_accounts
            .iter()
            .any(|account| account.status == "unavailable")
        {
            return Err(crate::Error::HoldingsUnavailable(
                "accounting inputs are missing or invalid".into(),
            ));
        }
        let withheld: Vec<String> = self
            .incomplete_accounts
            .into_iter()
            .filter(IncompleteHoldingsAccount::withholds_holdings)
            .map(|account| account.account_id)
            .collect();
        if withheld.is_empty() {
            // Pending accounts are included with their last calculated holdings.
            return Ok(self.holdings);
        }
        Err(crate::Error::HoldingsPending(withheld))
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingsListResponse {
    pub holdings: Vec<super::HoldingListItem>,
    pub incomplete_accounts: Vec<IncompleteHoldingsAccount>,
}

impl From<HoldingsScope> for HoldingsListResponse {
    fn from(scope: HoldingsScope) -> Self {
        Self {
            holdings: scope.holdings.into_iter().map(Into::into).collect(),
            incomplete_accounts: scope.incomplete_accounts,
        }
    }
}

impl HoldingsRead {
    pub fn carry_observed_splits(&mut self) -> crate::Result<()> {
        let timezone = crate::utils::time_utils::parse_user_timezone_or_default(&self.timezone);
        let splits = wealthfolio_portfolio_engine::group_splits(
            self.activities
                .iter()
                .map(crate::portfolio::coordinator::raw_activity)
                .filter_map(|raw| {
                    wealthfolio_portfolio_engine::SplitRow::from_raw(&raw, &timezone)
                }),
        );
        for (id, snapshot) in &mut self.snapshots {
            if self
                .accounts
                .iter()
                .any(|a| a.id == *id && a.tracking_mode == TrackingMode::Holdings)
            {
                crate::portfolio::snapshot::snapshot_service::carry_snapshot_splits(
                    snapshot, &splits, self.day,
                )?;
            }
        }
        Ok(())
    }

    fn dependency_accounts(&self, account_id: &str) -> BTreeSet<String> {
        let mut accounts = BTreeSet::from([account_id.to_string()]);
        loop {
            let groups: HashSet<&str> = self
                .activities
                .iter()
                .filter(|a| accounts.contains(&a.account_id))
                .filter_map(|a| a.source_group_id.as_deref())
                .collect();
            let partners: Vec<String> = self
                .activities
                .iter()
                .filter(|a| {
                    a.source_group_id
                        .as_deref()
                        .is_some_and(|g| groups.contains(g))
                })
                .map(|a| a.account_id.clone())
                .collect();
            let before = accounts.len();
            accounts.extend(partners);
            if accounts.len() == before {
                break;
            }
        }
        accounts
    }

    /// Asset-scoped actions need complete ownership only from accounts that
    /// could hold the asset. Keep unknown/corrupt positions conservative.
    pub fn could_hold_asset(&self, account_id: &str, asset_id: &str) -> bool {
        let accounts = self.dependency_accounts(account_id);
        accounts.iter().any(|id| {
            self.unavailable_accounts.contains(id)
                || self
                    .snapshots
                    .get(id)
                    .is_some_and(|snapshot| snapshot.positions.contains_key(asset_id))
                || (!self.snapshots.contains_key(id) && self.accounts_with_open_lots.contains(id))
        }) || self.activities.iter().any(|activity| {
            accounts.contains(&activity.account_id)
                && activity.asset_id.as_deref() == Some(asset_id)
        })
    }

    /// A permanent exclusion or a failed attempt is not an in-progress calculation.
    pub fn unavailable_reason(&self, account_id: &str) -> Option<&'static str> {
        if self.unavailable_accounts.contains(account_id) {
            return Some("ACCOUNTING_UNAVAILABLE");
        }
        if self.accounts.iter().any(|account| {
            account.id == account_id && account.tracking_mode == TrackingMode::Holdings
        }) {
            return None;
        }
        let dependencies = self.dependency_accounts(account_id);
        if self
            .accounts
            .iter()
            .filter(|account| dependencies.contains(&account.id) && !account.is_archived)
            .any(|account| {
                account
                    .accounting_settings()
                    .and_then(|settings| settings.ensure_supported_for_calculation())
                    .is_err()
            })
        {
            return Some("UNSUPPORTED_COST_BASIS");
        }
        self.failed_accounts
            .iter()
            .any(|account| dependencies.contains(account))
            .then_some("PROJECTION_FAILED")
    }

    /// Marker dependencies include closed positions and transfer counterparties;
    /// limiting these to today's open assets can expose an obsolete lot book.
    pub fn history_pending(&self, account_id: &str, day: NaiveDate) -> bool {
        // Built on first use: with no account or asset marker, neither is read.
        let accounts = OnceCell::new();
        let accounts = || accounts.get_or_init(|| self.dependency_accounts(account_id));
        let assets = OnceCell::new();
        let assets = || {
            assets.get_or_init(|| {
                let accounts = accounts();
                self.activities
                    .iter()
                    .filter(|a| accounts.contains(&a.account_id))
                    .filter_map(|a| a.asset_id.as_deref())
                    .chain(
                        self.snapshots
                            .iter()
                            .filter(|(id, _)| accounts.contains(*id))
                            .flat_map(|(_, snapshot)| {
                                snapshot.positions.keys().map(String::as_str)
                            }),
                    )
                    .collect::<HashSet<&str>>()
            })
        };
        self.markers.iter().any(|marker| match &marker.scope {
            MarkerScope::All | MarkerScope::Fx(_) => true,
            MarkerScope::Account(id) => accounts().contains(id),
            MarkerScope::Asset(id) => assets().contains(id.as_str()),
            MarkerScope::Prices(_) => false,
        }) || self.day_advance_pending(account_id, day)
    }

    /// The calendar moving alone does not change accounting. Posted facts that
    /// became due since the last run (including shared splits) do.
    pub fn day_advance_pending(&self, account_id: &str, day: NaiveDate) -> bool {
        let Some(last) = self.last_valued.get(account_id).filter(|last| **last < day) else {
            return false;
        };
        let accounts = self.dependency_accounts(account_id);
        let assets: HashSet<&str> = self
            .activities
            .iter()
            .filter(|activity| accounts.contains(&activity.account_id))
            .filter_map(|activity| activity.asset_id.as_deref())
            .chain(
                self.snapshots
                    .get(account_id)
                    .into_iter()
                    .flat_map(|snapshot| snapshot.positions.keys().map(String::as_str)),
            )
            .collect();
        let timezone = crate::utils::time_utils::parse_user_timezone_or_default(&self.timezone);
        self.activities.iter().any(|activity| {
            let date =
                crate::utils::time_utils::activity_date_in_tz(activity.activity_date, timezone);
            activity.is_posted()
                && *last < date
                && date <= day
                && (accounts.contains(&activity.account_id)
                    || (activity.effective_type() == crate::activities::ACTIVITY_TYPE_SPLIT
                        && activity
                            .asset_id
                            .as_deref()
                            .is_some_and(|asset| assets.contains(asset))))
        })
    }

    /// A calculation is due or running for the account. Its last calculated
    /// holdings stay readable meanwhile; this only reports that they are
    /// about to be refreshed.
    pub fn position_pending(&self, account_id: &str, day: NaiveDate) -> bool {
        self.accounting_unready(account_id, day)
            || (!self.is_observed(account_id) && self.history_pending(account_id, day))
    }

    /// The account as pending, with why, while a calculation is due or running.
    pub fn pending_account(
        &self,
        account_id: &str,
        day: NaiveDate,
    ) -> Option<IncompleteHoldingsAccount> {
        self.position_pending(account_id, day)
            .then(|| IncompleteHoldingsAccount {
                account_id: account_id.to_string(),
                status: "pending",
                reason_code: if self.accounting_unready(account_id, day) {
                    CALCULATION_REQUIRED
                } else if self.day_advance_pending(account_id, day) {
                    "DAY_ADVANCE_PENDING"
                } else {
                    "PROJECTION_PENDING"
                },
            })
    }

    /// No calculated holdings can be shown yet: the account was never
    /// valued, or its snapshot predates base-currency provenance, so its
    /// base amounts could carry another currency's label.
    pub fn accounting_unready(&self, account_id: &str, day: NaiveDate) -> bool {
        !self.is_observed(account_id)
            && (self
                .snapshots
                .get(account_id)
                .is_some_and(|s| s.base_currency.is_none())
                || (!self.last_valued.contains_key(account_id)
                    && self.has_effective_activities(account_id, day)))
    }

    fn is_observed(&self, account_id: &str) -> bool {
        self.accounts
            .iter()
            .any(|a| a.id == account_id && a.tracking_mode == TrackingMode::Holdings)
    }

    /// Draft, future and rejected rows cannot establish current accounting.
    pub fn has_effective_activities(&self, account_id: &str, day: NaiveDate) -> bool {
        let timezone = crate::utils::time_utils::parse_user_timezone_or_default(&self.timezone);
        self.activities.iter().any(|activity| {
            activity.account_id == account_id
                && activity.is_posted()
                && crate::utils::time_utils::activity_date_in_tz(activity.activity_date, timezone)
                    <= day
                && !self.issues.iter().any(|issue| {
                    issue.activity_id == activity.id
                        && issue.kind == crate::portfolio::projection::ActivityIssueKind::Rejected
                })
        })
    }

    /// Selection matches SnapshotService's tracking-mode rule. The retained
    /// snapshots from the other mode remain stored but cannot enter this view.
    pub fn reads_snapshot(account: &Account, snapshot: &AccountStateSnapshot) -> bool {
        (account.tracking_mode == TrackingMode::Holdings)
            != (snapshot.source == SnapshotSource::Calculated)
    }
}
