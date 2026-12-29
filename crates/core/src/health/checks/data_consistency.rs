//! Data consistency health check.
//!
//! Detects orphan references, negative positions, and legacy data needing migration.

use async_trait::async_trait;
use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::errors::Result;
use crate::fx::currency::{currency_fraction_digits, is_below_zero_in_currency};
use crate::health::model::{
    AffectedItem, DiagnosticDomain, DiagnosticLevel, Evidence, FixAction, HealthCategory,
    HealthDiagnostic, HealthEntityRef, HealthIssue, NavigateAction, Severity,
};
use crate::health::traits::{HealthCheck, HealthContext};

const MAX_VALUATION_DIAGNOSTICS: usize = 100;

/// Types of data consistency issues.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConsistencyIssueType {
    /// Activity references a non-existent account
    OrphanActivityAccount,
    /// Activity references a non-existent asset
    OrphanActivityAsset,
    /// Holding has negative quantity for non-liability asset
    NegativePosition,
    /// Asset has legacy sector/country data not migrated to taxonomy
    LegacyClassification,
    /// Account has negative total portfolio value in its history
    NegativeAccountBalance,
    /// Cash account had a negative balance at some point (may be a bank overdraft)
    NegativeCashBalance,
    /// A sell activity has no matching lot disposal row for realized P&L attribution
    MissingLotDisposalForSell,
    /// Holdings snapshots exist for a date but the generated valuation read model has no row
    MissingGeneratedValuation,
    /// A generated valuation row has incomplete value coverage
    IncompleteValuationValue,
    /// A generated valuation row has incomplete cost-basis coverage
    IncompleteValuationBasis,
    /// A generated valuation row has an unknown performance flow boundary
    UnknownPerformanceFlowSource,
    /// Activity was stored without a currency, so FX conversion fails (#1388)
    MissingActivityCurrency,
    /// A stored snapshot falls outside the supported date policy.
    InvalidSnapshotDate,
    /// The account's facts changed since its history was last projected.
    StaleProjection,
    /// The engine rejected the activity: it contributes nothing.
    RejectedActivity,
    /// The activity sold or moved more units than were held: only the held
    /// units were disposed.
    OversoldActivity,
    /// The activity was posted without a final amount: it booked no cash.
    MissingActivityAmount,
}

/// Root cause classification for valuation-quality issues (incomplete value /
/// missing generated row). Drives the structured diagnostic `code`, wording and
/// remediation action shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValuationIssueReason {
    /// A held asset has no usable market quote (unresolved or wrong symbol,
    /// provider gap, or only zero closes).
    MissingMarketQuote,
    /// A manual/custom asset has no usable manual valuation entered.
    MissingManualValuation,
    /// A required FX rate is missing for the account/base currency conversion.
    MissingFxRate,
    /// The row is fully unavailable for returns (nothing priced, no cash).
    Unavailable,
    /// Cause could not be pinned to a specific asset (generic fallback).
    Unknown,
    /// Incomplete cost basis on a TRANSACTIONS-tracked account (an acquiring
    /// activity has no cost basis).
    IncompleteBasisActivity,
    /// Incomplete cost basis on a HOLDINGS-tracked account (the holdings
    /// snapshot has no cost basis; there are no transactions to fix).
    IncompleteBasisSnapshot,
}

impl ValuationIssueReason {
    /// Stable machine code used as the diagnostic `code`.
    pub fn code(self) -> &'static str {
        match self {
            ValuationIssueReason::MissingMarketQuote => "MISSING_MARKET_QUOTE",
            ValuationIssueReason::MissingManualValuation => "MISSING_MANUAL_VALUATION",
            ValuationIssueReason::MissingFxRate => "MISSING_FX_RATE",
            ValuationIssueReason::Unavailable => "UNAVAILABLE_VALUATION",
            ValuationIssueReason::Unknown => "INCOMPLETE_VALUATION",
            ValuationIssueReason::IncompleteBasisActivity => "INCOMPLETE_BASIS_ACTIVITY",
            ValuationIssueReason::IncompleteBasisSnapshot => "INCOMPLETE_BASIS_SNAPSHOT",
        }
    }
}

/// Data about a consistency issue.
#[derive(Debug, Clone)]
pub struct ConsistencyIssueInfo {
    /// Type of consistency issue
    pub issue_type: ConsistencyIssueType,
    /// ID of the affected record (activity_id, asset_id, etc.)
    pub record_id: String,
    /// Human-readable description (used as display name for affected items)
    pub description: String,
    /// Related account ID (if applicable)
    pub account_id: Option<String>,
    /// Related asset ID (if applicable)
    pub asset_id: Option<String>,
    /// First date the balance went negative (NegativeAccountBalance only)
    pub first_negative_date: Option<NaiveDate>,
    /// Cash balance on first_negative_date, in account currency (NegativeAccountBalance only)
    pub cash_balance: Option<Decimal>,
    /// Total portfolio value on first_negative_date, in account currency (NegativeAccountBalance only)
    pub total_value_at_date: Option<Decimal>,
    /// Account currency (NegativeAccountBalance only)
    pub account_currency: Option<String>,
    /// Activity date for activity-specific issues
    pub activity_date: Option<NaiveDate>,
    /// Last day of a gap that starts at `activity_date` (missing valuation
    /// source only), so the diagnostic carries a date range.
    pub end_date: Option<NaiveDate>,
    /// Asset display symbol for activity-specific issues
    pub asset_symbol: Option<String>,
    /// Asset display name for activity-specific issues
    pub asset_name: Option<String>,
    /// Activity quantity for activity-specific issues
    pub quantity: Option<Decimal>,
    /// Activity proceeds for activity-specific issues
    pub proceeds: Option<Decimal>,
    /// Root cause classification for valuation-quality issues (drives diagnostics).
    pub reason: Option<ValuationIssueReason>,
    /// The specific activity to deep-link to (e.g. the acquiring transaction that
    /// lacks a cost basis), when the issue traces to one activity row.
    pub activity_id: Option<String>,
    /// Raw stored snapshot date when it could not be parsed.
    pub snapshot_date_raw: Option<String>,
    /// Snapshot source for snapshot-specific consistency issues.
    pub snapshot_source: Option<String>,
    /// Earliest supported date for snapshot-specific consistency issues.
    pub snapshot_min_date: Option<NaiveDate>,
    /// Latest supported date for snapshot-specific consistency issues.
    pub snapshot_max_date: Option<NaiveDate>,
    /// The engine decision, with its fallback message and optional typed reason.
    pub engine_issue: Option<crate::portfolio::projection::ActivityIssue>,
}

/// Health check that detects data consistency problems.
pub struct DataConsistencyCheck;

impl DataConsistencyCheck {
    /// Creates a new data consistency check.
    pub fn new() -> Self {
        Self
    }

    /// Analyzes data for consistency issues.
    pub fn analyze(
        &self,
        issues_data: &[ConsistencyIssueInfo],
        _ctx: &HealthContext,
    ) -> Vec<HealthIssue> {
        let mut health_issues = Vec::new();

        if issues_data.is_empty() {
            return health_issues;
        }

        // Group by issue type
        let mut by_type: std::collections::HashMap<
            ConsistencyIssueType,
            Vec<&ConsistencyIssueInfo>,
        > = std::collections::HashMap::new();

        for issue in issues_data {
            by_type
                .entry(issue.issue_type.clone())
                .or_default()
                .push(issue);
        }

        if let Some(invalid_snapshots) = by_type.get(&ConsistencyIssueType::InvalidSnapshotDate) {
            let mut invalid_date_groups: std::collections::BTreeMap<
                (String, String, String),
                Vec<&ConsistencyIssueInfo>,
            > = std::collections::BTreeMap::new();
            for issue in invalid_snapshots {
                let Some(account_id) = issue.account_id.as_deref() else {
                    continue;
                };
                let Some(snapshot_date) = issue
                    .snapshot_date_raw
                    .clone()
                    .or_else(|| issue.activity_date.map(|date| date.to_string()))
                else {
                    continue;
                };
                let source = issue.snapshot_source.as_deref().unwrap_or("UNKNOWN");
                invalid_date_groups
                    .entry((account_id.to_string(), snapshot_date, source.to_string()))
                    .or_default()
                    .push(issue);
            }

            for ((account_id, snapshot_date, source), issues) in invalid_date_groups {
                let issue = issues[0];
                let count = issues.len();
                let supported_range = match (issue.snapshot_min_date, issue.snapshot_max_date) {
                    (Some(min_date), Some(max_date)) => format!("{} to {}", min_date, max_date),
                    _ => "Not available".to_string(),
                };
                let mut data_keys: Vec<String> =
                    issues.iter().map(|issue| issue.record_id.clone()).collect();
                data_keys.sort();
                let data_hash = compute_data_hash(&data_keys);
                let is_activity = issue.activity_id.is_some();
                let is_malformed_snapshot = issue.snapshot_date_raw.is_some();
                let (
                    title,
                    navigate,
                    message,
                    diagnostic_title,
                    diagnostic_explanation,
                    diagnostic_code,
                    diagnostic_key,
                ) = if is_activity {
                    let activity_date = issue
                        .activity_date
                        .expect("activity date issues always include a parsed date");
                    let title = if count == 1 {
                        "1 activity has an unsupported date".to_string()
                    } else {
                        format!("{} activities have unsupported dates", count)
                    };
                    let message = if count == 1 {
                        "This account wasn't recalculated because an activity is earlier than January 1, 1970. Change its date to January 1, 1970 or later, or delete it if it should not be kept."
                            .to_string()
                    } else {
                        format!(
                            "This account wasn't recalculated because {} activities are earlier than January 1, 1970. Change their dates to January 1, 1970 or later, or delete activities that should not be kept.",
                            count
                        )
                    };
                    (
                        title,
                        NavigateAction {
                            route: "/activities".to_string(),
                            query: Some(serde_json::json!({
                                "account": &account_id,
                                "from": activity_date.to_string(),
                                "to": activity_date.to_string(),
                                "healthContext": "activity"
                            })),
                            label: if count == 1 {
                                "Review activity".to_string()
                            } else {
                                "Review activities".to_string()
                            },
                        },
                        message,
                        "Why these activities were skipped".to_string(),
                        "The account's existing portfolio history remains unchanged until these source activities are corrected.",
                        "INVALID_ACTIVITY_DATE",
                        "invalid_activity_date",
                    )
                } else if is_malformed_snapshot {
                    (
                        "A holdings entry has a malformed date".to_string(),
                        NavigateAction {
                            route: format!("/accounts/{}", urlencoding::encode(&account_id)),
                            query: Some(serde_json::json!({
                                "tab": "snapshots",
                                "snapshotId": issue.record_id,
                                "snapshotDate": snapshot_date,
                                "healthContext": "invalidSnapshot"
                            })),
                            label: "Review entry".to_string(),
                        },
                        format!(
                            "The stored date '{}' cannot be read. Delete this holdings entry, then add a replacement with a valid date if needed.",
                            snapshot_date
                        ),
                        "Why this holdings entry was skipped".to_string(),
                        "This source holdings entry has a malformed stored date, so it cannot be included in holdings and valuation calculations.",
                        "INVALID_HOLDINGS_DATE",
                        "invalid_holdings_date_malformed",
                    )
                } else {
                    let parsed_snapshot_date = issue
                        .activity_date
                        .expect("supported-range issues always include a parsed date");
                    let message = match (issue.snapshot_min_date, issue.snapshot_max_date) {
                        (Some(min_date), _) if parsed_snapshot_date < min_date => format!(
                            "Portfolio history starts on {}. This earlier holdings entry was not included. Delete it, then add a replacement dated {} or later if needed.",
                            min_date, min_date
                        ),
                        (_, Some(max_date)) if parsed_snapshot_date > max_date => format!(
                            "Portfolio history currently supports holdings dates through {}. This later entry was not included. Delete it, then add a replacement within the supported range if needed.",
                            max_date
                        ),
                        _ => "This holdings entry is outside the supported portfolio-history range and was not included. Delete it, then add a replacement within the supported range if needed."
                            .to_string(),
                    };
                    (
                        "A holdings entry has an unsupported date".to_string(),
                        NavigateAction {
                            route: format!("/accounts/{}", urlencoding::encode(&account_id)),
                            query: Some(serde_json::json!({
                                "tab": "snapshots",
                                "snapshotId": issue.record_id,
                                "snapshotDate": snapshot_date,
                                "healthContext": "invalidSnapshot"
                            })),
                            label: "Review entry".to_string(),
                        },
                        message,
                        "Why this holdings entry was skipped".to_string(),
                        "This source holdings entry is outside the supported portfolio-history range, so it is excluded from holdings and valuation calculations.",
                        "INVALID_HOLDINGS_DATE",
                        "invalid_holdings_date_unsupported",
                    )
                };

                let mut diagnostic = HealthDiagnostic::new(
                    diagnostic_code,
                    diagnostic_title,
                    diagnostic_explanation,
                )
                .domain(DiagnosticDomain::Ledger)
                .level(DiagnosticLevel::Source)
                .message_key(diagnostic_key)
                .severity(Severity::Error)
                .fingerprint(data_hash.clone())
                .entity(
                    HealthEntityRef::new("account", account_id.clone())
                        .label(issue.description.clone()),
                )
                .date(snapshot_date.clone())
                .evidence(Evidence::new("Account", issue.description.clone()))
                .evidence(Evidence::new("Date", snapshot_date.clone()))
                .evidence(Evidence::new("Allowed range", supported_range.clone()))
                .navigate(true, navigate);
                if is_activity {
                    diagnostic = diagnostic
                        .evidence(Evidence::new("Affected activities", count.to_string()));
                }

                health_issues.push(
                    HealthIssue::builder()
                        .id(format!("invalid_snapshot_date:{}", data_hash))
                        .severity(Severity::Error)
                        .category(HealthCategory::DataConsistency)
                        .code("INVALID_SNAPSHOT_DATE")
                        .title(title)
                        .message(message)
                        .details(format!(
                            "Account: {}\nDate: {}\nAdded from: {}\nAffected records: {}\nDates you can use: {}",
                            issue.description,
                            snapshot_date,
                            snapshot_source_label(&source),
                            count,
                            supported_range
                        ))
                        .affected_count(count as u32)
                        .diagnostics(vec![diagnostic])
                        .data_hash(data_hash)
                        .build(),
                );
            }
        }

        // Emit health issue for orphan activities (account references)
        if let Some(orphan_account_issues) =
            by_type.get(&ConsistencyIssueType::OrphanActivityAccount)
        {
            let count = orphan_account_issues.len();
            let record_ids: Vec<String> = orphan_account_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&record_ids);

            health_issues.push(
                HealthIssue::builder()
                    .id(format!("orphan_activity_account:{}", data_hash))
                    .severity(Severity::Error)
                    .category(HealthCategory::DataConsistency)
                    .code("data_orphan_activity_account")
                    .param("count", count as u32)
                    .title(if count == 1 {
                        "Transaction references missing account".to_string()
                    } else {
                        format!("{} transactions reference missing accounts", count)
                    })
                    .message(
                        "Some transactions point to accounts that no longer exist. This may cause calculation errors.",
                    )
                    .affected_count(count as u32)
                    // Orphan activities reference a missing account, so they cannot
                    // be surfaced by the account-scoped activity search; link to the
                    // full activities view rather than an unsupported filter.
                    .navigate_action(NavigateAction::to_activities(None))
                    .data_hash(data_hash)
                    .build(),
            );
        }

        // Emit health issue for orphan activities (asset references)
        if let Some(orphan_asset_issues) = by_type.get(&ConsistencyIssueType::OrphanActivityAsset) {
            let count = orphan_asset_issues.len();
            let record_ids: Vec<String> = orphan_asset_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&record_ids);

            health_issues.push(
                HealthIssue::builder()
                    .id(format!("orphan_activity_asset:{}", data_hash))
                    .severity(Severity::Error)
                    .category(HealthCategory::DataConsistency)
                    .code("data_orphan_activity_asset")
                    .param("count", count as u32)
                    .title(if count == 1 {
                        "Transaction references missing asset".to_string()
                    } else {
                        format!("{} transactions reference missing assets", count)
                    })
                    .message(
                        "Some transactions point to assets that no longer exist. This may cause calculation errors.",
                    )
                    .affected_count(count as u32)
                    // No orphan filter on the activity search; link to the full view.
                    .navigate_action(NavigateAction::to_activities(None))
                    .data_hash(data_hash)
                    .build(),
            );
        }

        // Emit health issue for negative positions
        if let Some(negative_issues) = by_type.get(&ConsistencyIssueType::NegativePosition) {
            let count = negative_issues.len();
            let record_ids: Vec<String> = negative_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&record_ids);

            health_issues.push(
                HealthIssue::builder()
                    .id(format!("negative_position:{}", data_hash))
                    .severity(Severity::Warning)
                    .category(HealthCategory::DataConsistency)
                    .code("data_negative_position")
                    .param("count", count as u32)
                    .title(if count == 1 {
                        "Holding has negative quantity".to_string()
                    } else {
                        format!("{} holdings have negative quantities", count)
                    })
                    .message(
                        "Some holdings show negative quantities, which usually indicates missing or incorrect transactions.",
                    )
                    .affected_count(count as u32)
                    .navigate_action(NavigateAction::to_holdings(Some("negative")))
                    .data_hash(data_hash)
                    .build(),
            );
        }

        // Emit health issue for legacy classifications needing migration
        if let Some(legacy_issues) = by_type.get(&ConsistencyIssueType::LegacyClassification) {
            let count = legacy_issues.len();
            let asset_ids: Vec<String> = legacy_issues
                .iter()
                .filter_map(|i| i.asset_id.clone())
                .collect();
            let data_hash = compute_data_hash(&asset_ids);

            health_issues.push(
                HealthIssue::builder()
                    .id(format!("legacy_classification:{}", data_hash))
                    .severity(Severity::Info)
                    .category(HealthCategory::DataConsistency)
                    .code("data_legacy_classification")
                    .param("count", count as u32)
                    .title(if count == 1 {
                        "1 asset has old classification data".to_string()
                    } else {
                        format!("{} assets have old classification data", count)
                    })
                    .message(
                        "Some assets have legacy sector/country data that can be migrated to the new classification system.",
                    )
                    .affected_count(count as u32)
                    .navigate_action(NavigateAction::to_taxonomies())
                    .data_hash(data_hash)
                    .build(),
            );
        }

        // Emit health issue for accounts whose cash or total value went negative
        if let Some(negative_balance_issues) =
            by_type.get(&ConsistencyIssueType::NegativeAccountBalance)
        {
            let count = negative_balance_issues.len();
            let account_ids: Vec<String> = negative_balance_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&account_ids);
            let affected_items: Vec<AffectedItem> = negative_balance_issues
                .iter()
                .map(|i| AffectedItem::account(i.record_id.clone(), i.description.clone()))
                .collect();

            // Details: one entry per account with date, breakdown, and likely cause
            let details: String = negative_balance_issues
                .iter()
                .filter_map(|i| {
                    let ccy = i.account_currency.as_deref()?;
                    let (cash, investments) =
                        negative_balance_parts(i.cash_balance?, i.total_value_at_date?, ccy);
                    let date_line = i
                        .first_negative_date
                        .map(|d| format!("First went negative on {}.", d.format("%Y-%m-%d")))
                        .unwrap_or_default();
                    let breakdown = format!(
                        "Cash: {} {} | Investments: {} {}",
                        in_minor_units(cash, ccy),
                        ccy,
                        in_minor_units(investments, ccy),
                        ccy,
                    );
                    let likely_cause = if cash < Decimal::ZERO && investments >= Decimal::ZERO {
                        "→ Likely missing Transfer In or deposit before a buy transaction."
                    } else if cash >= Decimal::ZERO && investments < Decimal::ZERO {
                        "→ Likely missing Buy transaction before a Sell."
                    } else {
                        "→ Multiple data issues — check activities around this date."
                    };
                    Some(format!(
                        "{}\n{}\n{}\n{}",
                        i.description, date_line, breakdown, likely_cause
                    ))
                })
                .collect::<Vec<_>>()
                .join("\n\n");

            let diagnostics: Vec<HealthDiagnostic> = negative_balance_issues
                .iter()
                .map(|i| negative_balance_diagnostic(i, Severity::Warning))
                .collect();

            let mut builder = HealthIssue::builder()
                .id(format!("negative_account_balance:{}", data_hash))
                .severity(Severity::Warning)
                .category(HealthCategory::DataConsistency)
                .code("data_negative_account_balance")
                .param("count", count as u32)
                .title(if count == 1 {
                    "Account had a negative balance".to_string()
                } else {
                    format!("{} accounts had a negative balance", count)
                })
                .message(
                    "One or more investment accounts show negative cash or a negative total value in their history, so their returns can be wrong. This usually means a buy has no deposit or transfer in before it, or a sell has no buy before it.",
                )
                .affected_count(count as u32)
                .affected_items(affected_items)
                .navigate_action(NavigateAction::to_activities(None))
                .diagnostics(diagnostics)
                .data_hash(data_hash);
            if !details.is_empty() {
                builder = builder.details(details);
            }
            health_issues.push(builder.build());
        }

        // Emit info issue for cash accounts with negative balance (may be a normal overdraft)
        if let Some(cash_balance_issues) = by_type.get(&ConsistencyIssueType::NegativeCashBalance) {
            let count = cash_balance_issues.len();
            let account_ids: Vec<String> = cash_balance_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&account_ids);
            let affected_items: Vec<AffectedItem> = cash_balance_issues
                .iter()
                .map(|i| AffectedItem::account(i.record_id.clone(), i.description.clone()))
                .collect();
            let details: String = cash_balance_issues
                .iter()
                .filter_map(|i| {
                    let ccy = i.account_currency.as_deref()?;
                    let cash = i.cash_balance?;
                    let date_line = i
                        .first_negative_date
                        .map(|d| format!("First went negative on {}.", d.format("%Y-%m-%d")))
                        .unwrap_or_default();
                    Some(format!(
                        "{}\n{}\nCash: {} {}\n→ This may be a bank overdraft or a missing deposit entry.",
                        i.description, date_line, cash.round_dp(2), ccy,
                    ))
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let diagnostics: Vec<HealthDiagnostic> = cash_balance_issues
                .iter()
                .map(|i| negative_balance_diagnostic(i, Severity::Info))
                .collect();

            let mut builder = HealthIssue::builder()
                .id(format!("negative_cash_balance:{}", data_hash))
                .severity(Severity::Info)
                .category(HealthCategory::DataConsistency)
                .code("data_negative_cash_balance")
                .param("count", count as u32)
                .title(if count == 1 {
                    "Cash account had a negative balance".to_string()
                } else {
                    format!("{} cash accounts had a negative balance", count)
                })
                .message(
                    "One or more cash accounts show a negative balance in their history. This may be a normal bank overdraft or a missing deposit entry.",
                )
                .affected_count(count as u32)
                .affected_items(affected_items)
                .navigate_action(NavigateAction::to_activities(None))
                .diagnostics(diagnostics)
                .data_hash(data_hash);
            if !details.is_empty() {
                builder = builder.details(details);
            }
            health_issues.push(builder.build());
        }

        if let Some(missing_disposal_issues) =
            by_type.get(&ConsistencyIssueType::MissingLotDisposalForSell)
        {
            let count = missing_disposal_issues.len();
            let data_keys: Vec<String> = missing_disposal_issues
                .iter()
                .map(|i| {
                    format!(
                        "{}:{}:{}:{}",
                        i.record_id,
                        i.activity_date
                            .map(|d| d.format("%Y-%m-%d").to_string())
                            .unwrap_or_default(),
                        i.quantity.unwrap_or_default(),
                        i.proceeds.unwrap_or_default()
                    )
                })
                .collect();
            let data_hash = compute_data_hash(&data_keys);

            let mut seen_accounts = std::collections::HashSet::new();
            let affected_items: Vec<AffectedItem> = missing_disposal_issues
                .iter()
                .filter_map(|i| {
                    let account_id = i.account_id.as_ref()?;
                    if !seen_accounts.insert(account_id.clone()) {
                        return None;
                    }
                    Some(AffectedItem::account(
                        account_id.clone(),
                        i.description.clone(),
                    ))
                })
                .collect();

            let details = missing_disposal_issues
                .iter()
                .map(|i| {
                    let asset = i
                        .asset_symbol
                        .as_deref()
                        .or(i.asset_name.as_deref())
                        .unwrap_or("asset");
                    let date = i
                        .activity_date
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| "unknown date".to_string());
                    let quantity = i
                        .quantity
                        .map(|q| format!("Quantity: {}", q.round_dp(6)))
                        .unwrap_or_else(|| "Quantity: unavailable".to_string());
                    let proceeds = match (i.proceeds, i.account_currency.as_deref()) {
                        (Some(amount), Some(currency)) => {
                            format!("Proceeds: {} {}", amount.round_dp(2), currency)
                        }
                        (Some(amount), None) => format!("Proceeds: {}", amount.round_dp(2)),
                        _ => "Proceeds: unavailable".to_string(),
                    };
                    format!(
                        "{}\nSell: {} on {}\n{} | {}\nReview the sell activity or rebuild account history so cost-basis lots are available.",
                        i.description, asset, date, quantity, proceeds
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n");

            let mut builder = HealthIssue::builder()
                .id(format!("missing_lot_disposal_for_sell:{}", data_hash))
                .severity(Severity::Warning)
                .category(HealthCategory::DataConsistency)
                .code("data_missing_lot_disposal_for_sell")
                .param("count", count as u32)
                .title(if count == 1 {
                    "Sale missing cost-basis match".to_string()
                } else {
                    format!("{} sales missing cost-basis matches", count)
                })
                .message(
                    "A sale could not be matched to a lot, so realized gain/loss and performance attribution may be incomplete.",
                )
                .affected_count(count as u32)
                .navigate_action(NavigateAction {
                    route: "/activities".to_string(),
                    query: Some(serde_json::json!({ "types": "SELL" })),
                    label: "Review Transactions".to_string(),
                })
                .data_hash(data_hash);
            if !affected_items.is_empty() {
                builder = builder.affected_items(affected_items);
            }
            if !details.is_empty() {
                builder = builder.details(details);
            }
            health_issues.push(builder.build());
        }

        if let Some(missing_currency_issues) =
            by_type.get(&ConsistencyIssueType::MissingActivityCurrency)
        {
            let count = missing_currency_issues.len();
            let record_ids: Vec<String> = missing_currency_issues
                .iter()
                .map(|i| i.record_id.clone())
                .collect();
            let data_hash = compute_data_hash(&record_ids);

            // One entry per broken transaction, deep-linking to the row in the
            // activities grid so the user can set the currency in place.
            let affected_items: Vec<AffectedItem> = missing_currency_issues
                .iter()
                .map(|i| {
                    let date = i
                        .activity_date
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| "unknown date".to_string());
                    AffectedItem::activity(
                        i.record_id.clone(),
                        format!("{} — {}", i.description, date),
                    )
                })
                .collect();

            let details = missing_currency_issues
                .iter()
                .map(|i| {
                    let date = i
                        .activity_date
                        .map(|d| d.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| "unknown date".to_string());
                    let suggestion = i
                        .account_currency
                        .as_deref()
                        .map(|currency| format!("The account's currency is {}.", currency))
                        .unwrap_or_else(|| "The account has no currency either.".to_string());
                    format!("{}\nTransaction on {}\n{}", i.description, date, suggestion)
                })
                .collect::<Vec<_>>()
                .join("\n\n");

            let mut builder = HealthIssue::builder()
                .id(format!("missing_activity_currency:{}", data_hash))
                .severity(Severity::Error)
                .category(HealthCategory::DataConsistency)
                .code("data_missing_activity_currency")
                .param("count", count as u32)
                .title(if count == 1 {
                    "Transaction has no currency".to_string()
                } else {
                    format!("{} transactions have no currency", count)
                })
                .message(
                    "Some transactions were saved without a currency, so they can't be converted \
                     to your base currency and account values fail to calculate. Open each \
                     transaction and set its currency — usually the account's own currency.",
                )
                .affected_count(count as u32)
                .navigate_action(NavigateAction::to_activities(None))
                .data_hash(data_hash);
            if !affected_items.is_empty() {
                builder = builder.affected_items(affected_items);
            }
            if !details.is_empty() {
                builder = builder.details(details);
            }
            health_issues.push(builder.build());
        }

        if let Some(missing_issues) = by_type.get(&ConsistencyIssueType::MissingGeneratedValuation)
        {
            health_issues.push(build_valuation_quality_issue(
                "missing_generated_valuation",
                "data_missing_generated_valuation",
                missing_issues,
                Severity::Warning,
                "Account history needs rebuilding",
                "daily account values are missing",
                "Some daily account values are missing. Fix any missing prices, manual values, or exchange rates, then rebuild account history.",
            ));
        }

        if let Some(value_issues) = by_type.get(&ConsistencyIssueType::IncompleteValuationValue) {
            let copy = value_issue_copy(value_issues);
            health_issues.push(build_valuation_quality_issue(
                "incomplete_valuation_value",
                "data_incomplete_valuation_value",
                value_issues,
                Severity::Warning,
                copy.title,
                copy.plural_title,
                copy.message,
            ));
        }

        if let Some(basis_issues) = by_type.get(&ConsistencyIssueType::IncompleteValuationBasis) {
            let copy = basis_issue_copy(basis_issues);
            health_issues.push(build_valuation_quality_issue(
                "incomplete_valuation_basis",
                "data_incomplete_valuation_basis",
                basis_issues,
                Severity::Warning,
                copy.title,
                copy.plural_title,
                copy.message,
            ));
        }

        if let Some(stale) = by_type.get(&ConsistencyIssueType::StaleProjection) {
            health_issues.push(build_stale_projection_issue(stale));
        }

        if let Some(rejected) = by_type.get(&ConsistencyIssueType::RejectedActivity) {
            health_issues.push(build_engine_activity_issue(
                rejected,
                EngineActivityCopy {
                    id: "rejected_activity",
                    code: "data_rejected_activity",
                    severity: Severity::Error,
                    title_one: "Transaction could not be applied",
                    title_many: "transactions could not be applied",
                    message: "These transactions can't be applied as recorded (for example, their currency has no exchange rate, or they would open or close a short position without being marked to), so they are left out of balances, holdings and returns. Review them.",
                },
            ));
        }

        if let Some(oversold) = by_type.get(&ConsistencyIssueType::OversoldActivity) {
            health_issues.push(build_engine_activity_issue(
                oversold,
                EngineActivityCopy {
                    id: "oversold_activity",
                    code: "data_oversold_activity",
                    severity: Severity::Warning,
                    title_one: "Transaction sells more than was held",
                    title_many: "transactions sell more than was held",
                    message: "These transactions sell or move more units than the account held at the time. Only the units held were removed, and the rest has no cost basis. Check for a missing purchase or transfer in.",
                },
            ));
        }

        if let Some(no_amount) = by_type.get(&ConsistencyIssueType::MissingActivityAmount) {
            health_issues.push(build_engine_activity_issue(
                no_amount,
                EngineActivityCopy {
                    id: "missing_activity_amount",
                    code: "data_missing_activity_amount",
                    severity: Severity::Warning,
                    title_one: "Transaction has no amount",
                    title_many: "transactions have no amount",
                    message: "These transactions have no amount, so they did not change the cash balance. Add the amount if cash moved.",
                },
            ));
        }

        if let Some(flow_issues) = by_type.get(&ConsistencyIssueType::UnknownPerformanceFlowSource)
        {
            health_issues.push(build_unknown_performance_flow_issue(
                "unknown_performance_flow_source",
                "data_unknown_performance_flow_source",
                flow_issues,
                Severity::Error,
                "Transfer date needs review",
                "transfer dates need review",
                "Some transfers are unclear: Wealthfolio cannot tell if money moved between your own accounts or entered/left your portfolio. Review those transfers so returns are not overstated or understated.",
            ));
        }

        health_issues
    }
}

/// Wording of an issue about what the engine decided for activities.
struct EngineActivityCopy {
    id: &'static str,
    code: &'static str,
    severity: Severity,
    title_one: &'static str,
    title_many: &'static str,
    message: &'static str,
}

/// One issue per kind of engine decision, listing each activity with its
/// account and date and linking to it.
fn build_engine_activity_issue(
    issues: &[&ConsistencyIssueInfo],
    copy: EngineActivityCopy,
) -> HealthIssue {
    let record_ids: Vec<String> = issues.iter().map(|i| i.record_id.clone()).collect();
    let data_hash = compute_data_hash(&record_ids);
    let affected_items: Vec<AffectedItem> = issues
        .iter()
        .map(|i| {
            let date = i
                .activity_date
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown date".to_string());
            AffectedItem::activity(i.record_id.clone(), format!("{} — {}", i.description, date))
        })
        .collect();
    // One block per activity: its label, what the engine said, and its ID.
    let details = issues
        .iter()
        .zip(&affected_items)
        .map(|(i, item)| {
            let message = i
                .engine_issue
                .as_ref()
                .map(|issue| issue.message.as_str())
                .unwrap_or_default();
            format!("{}\n{}\nActivity: {}", item.name, message, i.record_id)
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let count = issues.len();
    let mut issue = HealthIssue::builder()
        .id(format!("{}:{}", copy.id, data_hash))
        .severity(copy.severity)
        .category(HealthCategory::DataConsistency)
        .code(copy.code)
        .param("count", count as u32)
        .title(if count == 1 {
            copy.title_one.to_string()
        } else {
            format!("{count} {}", copy.title_many)
        })
        .message(copy.message)
        .affected_count(count as u32)
        .affected_items(affected_items)
        .details(details)
        .data_hash(data_hash)
        .build();
    // Add per-activity evidence to the existing fallback diagnostic. Its
    // fingerprint continues to depend on activity IDs, not wording or reasons.
    if let Some(diagnostic) = issue
        .diagnostics
        .as_mut()
        .and_then(|items| items.first_mut())
    {
        for (evidence, info) in diagnostic.evidence.iter_mut().zip(issues) {
            evidence.activity_issue = info.engine_issue.clone();
        }
    }
    issue
}

/// Accounts whose recorded projection no longer matches their facts: the
/// fix is a scoped rebuild through the coordinator.
fn build_stale_projection_issue(issues: &[&ConsistencyIssueInfo]) -> HealthIssue {
    let mut account_ids: Vec<String> = issues.iter().filter_map(|i| i.account_id.clone()).collect();
    account_ids.sort();
    account_ids.dedup();
    let data_hash = compute_data_hash(
        &issues
            .iter()
            .map(|i| format!("{}:{}", i.record_id, i.description))
            .collect::<Vec<_>>(),
    );
    let affected_items: Vec<AffectedItem> = issues
        .iter()
        .filter_map(|i| {
            i.account_id
                .as_ref()
                .map(|id| AffectedItem::account(id.clone(), i.description.clone()))
        })
        .collect();
    let count = account_ids.len();
    let title = if count == 1 {
        "Account history is out of date".to_string()
    } else {
        format!("{count} account histories are out of date")
    };
    HealthIssue::builder()
        .id("stale_projection")
        .severity(Severity::Warning)
        .category(HealthCategory::DataConsistency)
        .title(title)
        .message("Activities, prices or settings changed after these account histories were last calculated. Rebuild them so values and returns reflect the current data.")
        .code("data_stale_projection")
        .param("count", count as u32)
        .affected_count(count as u32)
        .affected_items(affected_items)
        .fix_action(FixAction::rebuild_account_history(account_ids))
        .data_hash(data_hash)
        .build()
}

fn snapshot_source_label(source: &str) -> &str {
    match source {
        "ACCOUNT_ACTIVITY" | "CALCULATED" => "Account activity",
        "MANUAL_ENTRY" => "Manual entry",
        "BROKER_IMPORTED" => "Connected account",
        "CSV_IMPORT" => "CSV import",
        _ => "Unknown",
    }
}

struct IssueCopy {
    title: &'static str,
    plural_title: &'static str,
    message: &'static str,
}

fn value_issue_copy(issues: &[&ConsistencyIssueInfo]) -> IssueCopy {
    let has_market_quote = issues
        .iter()
        .any(|issue| issue.reason == Some(ValuationIssueReason::MissingMarketQuote));
    let has_manual_value = issues
        .iter()
        .any(|issue| issue.reason == Some(ValuationIssueReason::MissingManualValuation));
    let has_fx = issues
        .iter()
        .any(|issue| issue.reason == Some(ValuationIssueReason::MissingFxRate));
    let has_generic = issues.iter().any(|issue| {
        matches!(
            issue.reason,
            None | Some(ValuationIssueReason::Unavailable) | Some(ValuationIssueReason::Unknown)
        )
    });

    if has_market_quote && !has_manual_value && !has_fx && !has_generic {
        return IssueCopy {
            title: "Price date needs review",
            plural_title: "price dates need review",
            message: "Some holdings had no price to use on days you held them. Prices of 0 don't count: the symbol may be wrong, or the price may be too small for the provider to report. On those days, these holdings are valued at their cost. Options, and holdings with no cost or no exchange rate for it, are left out. Check the symbol and refetch prices on the asset page. If that doesn't help, switch to manual pricing and add a price.",
        };
    }

    if has_manual_value && !has_market_quote && !has_fx && !has_generic {
        return IssueCopy {
            title: "Manual price date needs review",
            plural_title: "manual price dates need review",
            message: "Some manual holdings had no price to use on days you held them. Prices of 0 don't count. On those days, these holdings are valued at their cost. Options, and holdings with no cost or no exchange rate for it, are left out. For each one, add a price above 0 for its first affected day or an earlier one.",
        };
    }

    if has_fx && !has_market_quote && !has_manual_value && !has_generic {
        return IssueCopy {
            title: "Exchange rate is missing",
            plural_title: "exchange rates are missing",
            message: "Some holdings need exchange rates before Wealthfolio can convert them to your base currency.",
        };
    }

    IssueCopy {
        title: "Holding value is missing",
        plural_title: "prices or values are missing",
        message: "Some holdings are missing a market price, manual value, or exchange rate. Add the missing data so Wealthfolio can calculate their value and returns.",
    }
}

fn basis_issue_copy(issues: &[&ConsistencyIssueInfo]) -> IssueCopy {
    let has_activity = issues
        .iter()
        .any(|issue| issue.reason == Some(ValuationIssueReason::IncompleteBasisActivity));
    let has_snapshot = issues
        .iter()
        .any(|issue| issue.reason == Some(ValuationIssueReason::IncompleteBasisSnapshot));
    let has_unclassified = issues.iter().any(|issue| issue.reason.is_none());

    if has_activity && !has_snapshot && !has_unclassified {
        return IssueCopy {
            title: "Transaction is missing a purchase price",
            plural_title: "transactions are missing purchase prices",
            message: "Some buys or transfer-ins are missing the price paid. Add the price to each transaction so Wealthfolio can calculate cost basis, gains/losses, and returns.",
        };
    }

    if has_snapshot && !has_activity && !has_unclassified {
        return IssueCopy {
            title: "Holding is missing cost basis",
            plural_title: "holdings are missing cost basis",
            message: "Some holdings are missing what you paid for them. Add the cost basis so Wealthfolio can calculate gains/losses and returns.",
        };
    }

    IssueCopy {
        title: "Cost basis input needs review",
        plural_title: "cost basis inputs need review",
        message: "Some transactions or holdings are missing what you paid. Add the missing cost basis so gains/losses and returns can be calculated.",
    }
}

#[allow(clippy::too_many_arguments)]
fn build_unknown_performance_flow_issue(
    id_prefix: &str,
    code: &str,
    issues: &[&ConsistencyIssueInfo],
    severity: Severity,
    title: &str,
    plural_title: &str,
    message: &str,
) -> HealthIssue {
    let mut data_keys: Vec<String> = issues
        .iter()
        .map(|i| {
            format!(
                "{}:{}",
                i.record_id,
                i.activity_date
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_default()
            )
        })
        .collect();
    data_keys.sort();
    let data_hash = compute_data_hash(&data_keys);

    let affected_items: Vec<AffectedItem> = issues
        .iter()
        .map(|issue| {
            let query = unknown_transfer_issue_query(issue);
            let date = issue
                .activity_date
                .map(|date| date.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown date".to_string());
            AffectedItem {
                id: issue.record_id.clone(),
                name: format!("{} transfer on {}", issue.description, date),
                symbol: None,
                route: Some(activity_route_from_query(&query)),
            }
        })
        .collect();

    let details = issues
        .iter()
        .map(|issue| {
            let date = issue
                .activity_date
                .map(|date| date.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown date".to_string());
            format!(
                "{}\nDate: {}\nReview transfer transactions for this account and date.",
                issue.description, date
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    let diagnostics: Vec<HealthDiagnostic> = issues
        .iter()
        .map(|issue| unknown_transfer_diagnostic(issue))
        .collect();

    let mut builder = HealthIssue::builder()
        .id(format!("{}:{}", id_prefix, data_hash))
        .severity(severity)
        .category(HealthCategory::DataConsistency)
        .code(code)
        .param("count", issues.len() as u32)
        .title(if issues.len() == 1 {
            title.to_string()
        } else {
            format!("{} {}", issues.len(), plural_title)
        })
        .message(message)
        .affected_count(issues.len() as u32)
        .navigate_action(NavigateAction {
            route: "/activities".to_string(),
            query: Some(unknown_transfer_review_query(issues)),
            label: "Review Transactions".to_string(),
        })
        .diagnostics(diagnostics)
        .data_hash(data_hash);

    if !affected_items.is_empty() {
        builder = builder.affected_items(affected_items);
    }
    if !details.is_empty() {
        builder = builder.details(details);
    }

    builder.build()
}

fn unknown_transfer_review_query(issues: &[&ConsistencyIssueInfo]) -> serde_json::Value {
    let mut query = serde_json::Map::new();
    query.insert(
        "types".to_string(),
        serde_json::json!("TRANSFER_IN,TRANSFER_OUT"),
    );
    query.insert("healthContext".to_string(), serde_json::json!("activity"));

    let mut dates: Vec<_> = issues.iter().filter_map(|i| i.activity_date).collect();
    dates.sort_unstable();
    if let Some(first_date) = dates.first() {
        query.insert(
            "from".to_string(),
            serde_json::json!(first_date.to_string()),
        );
    }
    if let Some(last_date) = dates.last() {
        query.insert("to".to_string(), serde_json::json!(last_date.to_string()));
    }

    let mut account_ids: Vec<_> = issues
        .iter()
        .filter_map(|i| i.account_id.as_ref())
        .collect();
    account_ids.sort();
    account_ids.dedup();
    if let [account_id] = account_ids.as_slice() {
        query.insert("account".to_string(), serde_json::json!(account_id));
    }

    serde_json::Value::Object(query)
}

/// Cash and holdings of a flagged day, judged by the rule that flagged it:
/// cash a fraction of a minor unit below zero counts as zero, and holdings
/// are the rest of the total, so a flagged total always has a negative part.
fn negative_balance_parts(cash: Decimal, total: Decimal, currency: &str) -> (Decimal, Decimal) {
    let without_dust = |amount: Decimal| {
        if amount < Decimal::ZERO && !is_below_zero_in_currency(amount, currency) {
            Decimal::ZERO
        } else {
            amount
        }
    };
    let cash = without_dust(cash);
    (cash, without_dust(total - cash))
}

/// An amount rounded half away from zero to the currency's minor unit, as
/// the negative-balance rule rounds it.
fn in_minor_units(amount: Decimal, currency: &str) -> Decimal {
    let digits = currency_fraction_digits(currency);
    let mut rounded =
        amount.round_dp_with_strategy(digits, rust_decimal::RoundingStrategy::MidpointAwayFromZero);
    rounded.rescale(digits);
    rounded
}

/// Activities on the day an account's balance first went negative.
fn negative_balance_activities_query(
    issue: &ConsistencyIssueInfo,
) -> serde_json::Map<String, serde_json::Value> {
    let mut query = serde_json::Map::new();
    if let Some(account_id) = issue.account_id.as_ref() {
        query.insert("account".to_string(), serde_json::json!(account_id));
    }
    if let Some(date) = issue.first_negative_date {
        let date = date.format("%Y-%m-%d").to_string();
        query.insert("from".to_string(), serde_json::json!(date.clone()));
        query.insert("to".to_string(), serde_json::json!(date));
    }
    query.insert("healthContext".to_string(), serde_json::json!("activity"));
    query
}

fn negative_balance_diagnostic(
    issue: &ConsistencyIssueInfo,
    severity: Severity,
) -> HealthDiagnostic {
    let query = negative_balance_activities_query(issue);
    let route = activity_route_from_query(&query);
    let (cash, holdings) = negative_balance_parts(
        issue.cash_balance.unwrap_or_default(),
        issue.total_value_at_date.unwrap_or_default(),
        issue.account_currency.as_deref().unwrap_or_default(),
    );

    let (code, message_key, title, explanation) = if issue.issue_type
        == ConsistencyIssueType::NegativeCashBalance
    {
        (
            "CASH_ACCOUNT_WENT_NEGATIVE",
            "cash_account_went_negative",
            "Balance went below zero",
            "This may be a normal overdraft. If not, add the missing deposit or transfer, dated on or before this day.",
        )
    } else if holdings >= Decimal::ZERO {
        (
            "CASH_WENT_NEGATIVE",
            "cash_went_negative",
            "Cash went below zero",
            "A buy or withdrawal used more cash than the account held, so returns for this account can be wrong. Add the deposit or transfer in that paid for it, dated on or before this day.",
        )
    } else if cash >= Decimal::ZERO {
        (
            "HOLDINGS_WENT_NEGATIVE",
            "holdings_went_negative",
            "Holdings went below zero",
            "A sell or transfer out has no matching buy, so the account holds a negative position. Add the missing buy or transfer in, dated on or before this day.",
        )
    } else {
        (
            "CASH_AND_HOLDINGS_WENT_NEGATIVE",
            "cash_and_holdings_went_negative",
            "Cash and holdings went below zero",
            "Activities on this day used cash and shares the account didn't have. Add the missing deposits, buys or transfers, dated on or before this day.",
        )
    };

    let mut diagnostic = HealthDiagnostic::new(code, title, explanation)
        .domain(DiagnosticDomain::Ledger)
        .level(DiagnosticLevel::Source)
        .message_key(message_key)
        .severity(severity)
        .entity(
            HealthEntityRef::new("account", issue.record_id.clone())
                .label(issue.description.clone())
                .route(route.clone()),
        )
        .evidence(Evidence::new("Account", issue.description.clone()).with_route(route));
    if let Some(date) = issue.first_negative_date {
        let date = date.format("%Y-%m-%d").to_string();
        diagnostic = diagnostic
            .date(date.clone())
            .evidence(Evidence::new("Date", date));
    }

    diagnostic.navigate(
        true,
        NavigateAction {
            route: "/activities".to_string(),
            query: Some(serde_json::Value::Object(query)),
            label: "Review activities".to_string(),
        },
    )
}

fn unknown_transfer_issue_query(
    issue: &ConsistencyIssueInfo,
) -> serde_json::Map<String, serde_json::Value> {
    let mut query = serde_json::Map::new();
    query.insert(
        "types".to_string(),
        serde_json::json!("TRANSFER_IN,TRANSFER_OUT"),
    );
    query.insert("healthContext".to_string(), serde_json::json!("activity"));
    if let Some(account_id) = issue.account_id.as_ref() {
        query.insert("account".to_string(), serde_json::json!(account_id));
    }
    if let Some(date) = issue.activity_date {
        let date = date.format("%Y-%m-%d").to_string();
        query.insert("from".to_string(), serde_json::json!(date.clone()));
        query.insert("to".to_string(), serde_json::json!(date));
    }
    query
}

fn activity_route_from_query(query: &serde_json::Map<String, serde_json::Value>) -> String {
    // Sort by key: serde_json keeps insertion order when a dependency enables
    // its `preserve_order` feature, and the route must not depend on that.
    let mut entries = query.iter().collect::<Vec<_>>();
    entries.sort_by_key(|(key, _)| *key);
    let params = entries
        .into_iter()
        .filter_map(|(key, value)| {
            let value = value.as_str()?;
            Some(format!(
                "{}={}",
                urlencoding::encode(key),
                urlencoding::encode(value)
            ))
        })
        .collect::<Vec<_>>();
    format!("/activities?{}", params.join("&"))
}

fn unknown_transfer_diagnostic(issue: &ConsistencyIssueInfo) -> HealthDiagnostic {
    let query = unknown_transfer_issue_query(issue);
    let route = activity_route_from_query(&query);
    let navigate = NavigateAction {
        route: "/activities".to_string(),
        query: Some(serde_json::Value::Object(query)),
        label: "Review Transactions".to_string(),
    };

    let mut diagnostic = HealthDiagnostic::new(
        "TRANSFER_DATE_NEEDS_REVIEW",
        "Transfer needs review",
        "Review the transfers on this date. Match the two transactions if money moved between your accounts, or mark it external if money entered or left your portfolio.",
    )
    .domain(DiagnosticDomain::Ledger)
    .level(DiagnosticLevel::Source)
    .message_key("transfer_date_needs_review")
    .entity(
        HealthEntityRef::new("transferDate", issue.record_id.clone())
            .label(issue.description.clone())
            .route(route.clone()),
    )
    .evidence(Evidence::new("Transfer", issue.description.clone()).with_route(route))
    .navigate(true, navigate);

    if let Some(date) = issue.activity_date {
        let date = date.format("%Y-%m-%d").to_string();
        diagnostic = diagnostic
            .date(date.clone())
            .evidence(Evidence::new("Date", date));
    }

    diagnostic
}

#[allow(clippy::too_many_arguments)]
fn build_valuation_quality_issue(
    id_prefix: &str,
    code: &str,
    issues: &[&ConsistencyIssueInfo],
    severity: Severity,
    title: &str,
    plural_title: &str,
    message: &str,
) -> HealthIssue {
    let mut data_keys: Vec<String> = issues
        .iter()
        .map(|i| {
            format!(
                "{}:{}",
                i.record_id,
                i.activity_date
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_default()
            )
        })
        .collect();
    data_keys.sort();
    let data_hash = compute_data_hash(&data_keys);

    let mut seen_items = std::collections::HashSet::new();
    let affected_items: Vec<AffectedItem> = issues
        .iter()
        .filter_map(|i| {
            if let Some(asset_id) = i.asset_id.as_ref() {
                if !seen_items.insert(format!("asset:{asset_id}")) {
                    return None;
                }
                let symbol = i.asset_symbol.clone().unwrap_or_else(|| asset_id.clone());
                return Some(AffectedItem::asset_with_name(
                    asset_id.clone(),
                    symbol,
                    i.asset_name.clone(),
                ));
            }

            let account_id = i.account_id.as_ref()?;
            if !seen_items.insert(format!("account:{account_id}")) {
                return None;
            }
            Some(AffectedItem::account(
                account_id.clone(),
                i.description.clone(),
            ))
        })
        .collect();

    let mut details = issues
        .iter()
        .take(MAX_VALUATION_DIAGNOSTICS)
        .map(|i| {
            let date = i
                .activity_date
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown date".to_string());
            format!("{}\nDate: {}", i.description, date)
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    if issues.len() > MAX_VALUATION_DIAGNOSTICS {
        details.push_str(&format!(
            "\n\n…and {} more. The affected count includes all records.",
            issues.len() - MAX_VALUATION_DIAGNOSTICS
        ));
    }

    let diagnostics: Vec<HealthDiagnostic> = issues
        .iter()
        .take(MAX_VALUATION_DIAGNOSTICS)
        .filter_map(|i| valuation_diagnostic(i, severity))
        .collect();

    let mut builder = HealthIssue::builder()
        .id(format!("{}:{}", id_prefix, data_hash))
        .severity(severity)
        .category(HealthCategory::DataConsistency)
        .code(code)
        .param("count", issues.len() as u32)
        .title(if issues.len() == 1 {
            title.to_string()
        } else {
            format!("{} {}", issues.len(), plural_title)
        })
        .message(message)
        .affected_count(issues.len() as u32)
        .navigate_action(NavigateAction::to_activities(None))
        .data_hash(data_hash);
    if !affected_items.is_empty() {
        builder = builder.affected_items(affected_items);
    }
    if !details.is_empty() {
        builder = builder.details(details);
    }
    if !diagnostics.is_empty() {
        builder = builder.diagnostics(diagnostics);
    }
    builder.build()
}

fn asset_quote_route(asset_id: &str, date: Option<&str>) -> String {
    let encoded_asset_id = urlencoding::encode(asset_id);
    match date {
        Some(date) => format!(
            "/holdings/{}?tab=quotes&healthContext=price&date={}",
            encoded_asset_id,
            urlencoding::encode(date)
        ),
        None => format!("/holdings/{encoded_asset_id}?tab=quotes&healthContext=price"),
    }
}

fn asset_quote_navigate_action(asset_id: String, date: Option<&str>) -> NavigateAction {
    let query = match date {
        Some(date) => {
            serde_json::json!({ "tab": "quotes", "healthContext": "price", "date": date })
        }
        None => serde_json::json!({ "tab": "quotes", "healthContext": "price" }),
    };

    NavigateAction {
        route: format!("/holdings/{}", urlencoding::encode(&asset_id)),
        query: Some(query),
        label: "Add Price".to_string(),
    }
}

/// Builds a structured diagnostic (root cause, evidence, ordered actions) for a
/// classified valuation-quality issue. Returns `None` for issues without a
/// classified `reason` so the UI falls back to the flat `details` rendering.
fn valuation_diagnostic(
    issue: &ConsistencyIssueInfo,
    severity: Severity,
) -> Option<HealthDiagnostic> {
    let reason = issue.reason?;

    let (message_key, title, explanation) = match reason {
        ValuationIssueReason::MissingMarketQuote => (
            "valuation_missing_market_quote",
            "No price to use",
            "There's no price to use on or before the affected dates, and prices of 0 don't count. \
             The symbol may be wrong, or the price may be too small for the provider to report. \
             On those dates, this holding is valued at its cost if possible. \
             It's left out if it's an option, or has no cost or no exchange rate for it. \
             Check the symbol and refetch prices on the asset page. If that doesn't help, switch to manual pricing and add a price.",
        ),
        ValuationIssueReason::MissingManualValuation => (
            "valuation_missing_manual_valuation",
            "No price to use",
            "There's no price to use on or before the affected dates, and prices of 0 don't count. \
             On those dates, this holding is valued at its cost if possible. \
             It's left out if it's an option, or has no cost or no exchange rate for it. \
             Add a price above 0 for the first affected date or an earlier one.",
        ),
        ValuationIssueReason::MissingFxRate => (
            "valuation_missing_fx_rate",
            "No exchange rate",
            "An exchange rate is missing, so this holding cannot be converted to your base currency.",
        ),
        ValuationIssueReason::Unavailable => (
            "unavailable_valuation",
            "Account value is missing",
            "This account could not be valued on the affected date. Wealthfolio hides returns for that period instead of showing a misleading number.",
        ),
        ValuationIssueReason::Unknown => (
            "incomplete_valuation",
            "Holding value needs review",
            "At least one holding could not be valued on the affected date. Add the missing price or value to restore complete returns.",
        ),
        ValuationIssueReason::IncompleteBasisActivity => (
            "incomplete_basis_activity",
            "Missing purchase price",
            "This transaction has no price, so Wealthfolio cannot calculate what you paid or your gain/loss. \
             Add the price you paid. If the shares were free, record them as a Transfer In.",
        ),
        ValuationIssueReason::IncompleteBasisSnapshot => (
            "incomplete_basis_snapshot",
            "Missing cost basis",
            "This holding has no cost basis, so Wealthfolio cannot calculate gain/loss. \
             Add what you paid in the holdings entry.",
        ),
    };

    let (domain, level) = match reason {
        ValuationIssueReason::MissingMarketQuote | ValuationIssueReason::MissingManualValuation => {
            (DiagnosticDomain::MarketData, DiagnosticLevel::Source)
        }
        ValuationIssueReason::MissingFxRate => (DiagnosticDomain::Fx, DiagnosticLevel::Source),
        ValuationIssueReason::Unavailable | ValuationIssueReason::Unknown => {
            (DiagnosticDomain::GeneratedData, DiagnosticLevel::Generated)
        }
        ValuationIssueReason::IncompleteBasisActivity
        | ValuationIssueReason::IncompleteBasisSnapshot => {
            (DiagnosticDomain::PerformanceInputs, DiagnosticLevel::Source)
        }
    };

    let mut diagnostic = HealthDiagnostic::new(reason.code(), title, explanation)
        .domain(domain)
        .level(level)
        .message_key(message_key);

    if let Some(asset_id) = issue.asset_id.as_ref() {
        let label = issue
            .asset_symbol
            .clone()
            .map(|symbol| match issue.asset_name.as_ref() {
                Some(name) => format!("{symbol} — {name}"),
                None => symbol,
            })
            .unwrap_or_else(|| asset_id.clone());
        let issue_date = issue
            .activity_date
            .map(|date| date.format("%Y-%m-%d").to_string());
        let asset_route = match reason {
            ValuationIssueReason::MissingMarketQuote
            | ValuationIssueReason::MissingManualValuation => {
                asset_quote_route(asset_id, issue_date.as_deref())
            }
            ValuationIssueReason::IncompleteBasisSnapshot => {
                format!(
                    "/holdings/{}?tab=snapshots&healthContext=basis",
                    urlencoding::encode(asset_id)
                )
            }
            ValuationIssueReason::IncompleteBasisActivity => {
                format!(
                    "/holdings/{}?tab=activities&healthContext=activity",
                    urlencoding::encode(asset_id)
                )
            }
            _ => format!("/holdings/{}", urlencoding::encode(asset_id)),
        };
        let evidence_label = match reason {
            ValuationIssueReason::IncompleteBasisActivity => "Transaction",
            _ => "Asset",
        };
        diagnostic = diagnostic
            .evidence(Evidence::new(evidence_label, label.clone()).with_route(asset_route.clone()));
        diagnostic = diagnostic.entity(
            HealthEntityRef::new("asset", asset_id.clone())
                .label(label)
                .route(asset_route),
        );
    } else {
        diagnostic = diagnostic.evidence(Evidence::new("Account", issue.description.clone()));
    }

    if let Some(account_id) = issue.account_id.as_ref() {
        diagnostic = diagnostic.entity(
            HealthEntityRef::new("account", account_id.clone()).label(issue.description.clone()),
        );
    }

    if let Some(activity_id) = issue.activity_id.as_ref() {
        diagnostic = diagnostic.entity(
            HealthEntityRef::new("activity", activity_id.clone()).route(format!(
                "/activities?activity={}&healthContext=activity",
                urlencoding::encode(activity_id)
            )),
        );
    }

    if let Some(date) = issue.activity_date {
        let label = match reason {
            ValuationIssueReason::IncompleteBasisActivity => "Trade date",
            _ => "Date",
        };
        let date = date.format("%Y-%m-%d").to_string();
        diagnostic = diagnostic
            .date(date.clone())
            .evidence(Evidence::new(label, date));
    }

    match reason {
        ValuationIssueReason::MissingMarketQuote => {
            if let Some(asset_id) = issue.asset_id.clone() {
                let issue_date = issue
                    .activity_date
                    .map(|date| date.format("%Y-%m-%d").to_string());
                diagnostic = diagnostic
                    .fix(true, FixAction::sync_prices(vec![asset_id.clone()]))
                    .navigate(
                        false,
                        asset_quote_navigate_action(asset_id, issue_date.as_deref()),
                    );
            } else {
                diagnostic = diagnostic.navigate(true, NavigateAction::to_market_data());
            }
        }
        ValuationIssueReason::MissingManualValuation => {
            if let Some(asset_id) = issue.asset_id.clone() {
                let issue_date = issue
                    .activity_date
                    .map(|date| date.format("%Y-%m-%d").to_string());
                diagnostic = diagnostic.navigate(
                    true,
                    asset_quote_navigate_action(asset_id, issue_date.as_deref()),
                );
            }
        }
        ValuationIssueReason::MissingFxRate => {
            diagnostic = diagnostic.navigate(true, NavigateAction::to_general_settings());
        }
        ValuationIssueReason::Unavailable | ValuationIssueReason::Unknown => {
            diagnostic = diagnostic.navigate(true, NavigateAction::to_activities(None));
            // Once the underlying prices/valuations are fixed, an account-scoped
            // rebuild regenerates the affected history rows.
            if let Some(account_id) = issue.account_id.clone() {
                diagnostic =
                    diagnostic.fix(false, FixAction::rebuild_account_history(vec![account_id]));
            }
        }
        ValuationIssueReason::IncompleteBasisActivity => {
            // Transaction-tracked: the acquiring activity lacks a cost basis.
            // Prefer an exact deep-link to that activity; otherwise fall back to
            // the asset's own activities tab (asset-scoped).
            if let Some(activity_id) = issue.activity_id.clone() {
                diagnostic = diagnostic.navigate(true, NavigateAction::to_activity(activity_id));
            } else if let Some(asset_id) = issue.asset_id.clone() {
                diagnostic =
                    diagnostic.navigate(true, NavigateAction::to_asset_activities(asset_id));
            } else {
                diagnostic = diagnostic.navigate(true, NavigateAction::to_activities(None));
            }
            if let Some(account_id) = issue.account_id.clone() {
                diagnostic =
                    diagnostic.fix(false, FixAction::rebuild_account_history(vec![account_id]));
            }
        }
        ValuationIssueReason::IncompleteBasisSnapshot => {
            // Holdings-tracked: there is no transaction; edit the holdings
            // snapshot's cost basis for the asset.
            if let Some(asset_id) = issue.asset_id.clone() {
                diagnostic =
                    diagnostic.navigate(true, NavigateAction::to_asset_snapshots(asset_id));
            }
            if let Some(account_id) = issue.account_id.clone() {
                diagnostic =
                    diagnostic.fix(false, FixAction::rebuild_account_history(vec![account_id]));
            }
        }
    }

    // The range is for readers, not identity: keep the fingerprint the
    // diagnostic had without it (with the severity the issue would give it), so
    // the issue id and any dismissal stay put as the gap grows by a day.
    if let (Some(start), Some(end)) = (issue.activity_date, issue.end_date) {
        diagnostic = diagnostic.severity(severity);
        let fingerprint = diagnostic.computed_fingerprint();
        diagnostic = diagnostic.fingerprint(fingerprint).date_range(
            start.format("%Y-%m-%d").to_string(),
            end.format("%Y-%m-%d").to_string(),
        );
    }

    Some(diagnostic)
}

impl Default for DataConsistencyCheck {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl HealthCheck for DataConsistencyCheck {
    fn id(&self) -> &'static str {
        "data_consistency"
    }

    fn category(&self) -> HealthCategory {
        HealthCategory::DataConsistency
    }

    async fn run(&self, _ctx: &HealthContext) -> Result<Vec<HealthIssue>> {
        // The service will call analyze() directly with consistency data
        Ok(Vec::new())
    }
}

/// Computes a data hash for issue identity and change detection.
fn compute_data_hash(record_ids: &[String]) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    let mut sorted_ids = record_ids.to_vec();
    sorted_ids.sort();
    for id in &sorted_ids {
        id.hash(&mut hasher);
    }

    format!("{:x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::model::{HealthConfig, HealthDateRange};

    fn engine_issue(issue_type: ConsistencyIssueType, activity: &str) -> ConsistencyIssueInfo {
        ConsistencyIssueInfo {
            issue_type,
            record_id: activity.to_string(),
            description: "Brokerage".to_string(),
            account_id: Some("acc-1".to_string()),
            asset_id: None,
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: None,
            activity_date: NaiveDate::from_ymd_opt(2025, 1, 6),
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: Some(activity.to_string()),
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }
    }

    #[test]
    fn engine_decisions_about_activities_are_one_issue_per_kind() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues = check.analyze(
            &[
                engine_issue(ConsistencyIssueType::RejectedActivity, "sell-early"),
                engine_issue(ConsistencyIssueType::OversoldActivity, "sell-1"),
                engine_issue(ConsistencyIssueType::OversoldActivity, "sell-2"),
                engine_issue(ConsistencyIssueType::MissingActivityAmount, "fee-1"),
            ],
            &ctx,
        );
        let by_code = |code: &str| {
            issues
                .iter()
                .find(|i| i.code.as_deref() == Some(code))
                .unwrap_or_else(|| panic!("{code}"))
        };
        let rejected = by_code("data_rejected_activity");
        assert_eq!(rejected.severity, Severity::Error);
        assert_eq!(rejected.affected_count, 1);
        let oversold = by_code("data_oversold_activity");
        assert_eq!(oversold.severity, Severity::Warning);
        assert_eq!(oversold.affected_count, 2);
        assert_eq!(oversold.params.get("count"), Some(&serde_json::json!(2)));
        let items = oversold.affected_items.as_ref().expect("items");
        assert_eq!(items[0].name, "Brokerage — 2025-01-06");
        assert_eq!(
            items[0].route.as_deref(),
            Some("/activities?activity=sell-1&healthContext=activity")
        );
        assert_eq!(by_code("data_missing_activity_amount").affected_count, 1);
    }

    // #2533: the Health Center and get_health_status say why each activity
    // was rejected and which activity it is.
    #[test]
    fn engine_activity_issue_details_carry_the_engine_issue_and_activity_id() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let mut rejected = engine_issue(ConsistencyIssueType::RejectedActivity, "buy-1");
        rejected.engine_issue = Some(crate::portfolio::projection::ActivityIssue {
            activity_id: "buy-1".to_string(),
            kind: crate::portfolio::projection::ActivityIssueKind::Rejected,
            message: "no USD/GBp rate on 2025-01-06".to_string(),
            reason: Some(
                wealthfolio_portfolio_engine::ActivityReason::MissingFxRate {
                    from: "USD".to_string(),
                    to: "GBp".to_string(),
                    date: NaiveDate::from_ymd_opt(2025, 1, 6).expect("valid test date"),
                },
            ),
        });
        let issues = check.analyze(&[rejected], &ctx);
        assert_eq!(
            issues[0].details.as_deref(),
            Some("Brokerage — 2025-01-06\nno USD/GBp rate on 2025-01-06\nActivity: buy-1")
        );
        // The issue sheet shows details only beside its single fallback
        // diagnostic (`isFallbackDiagnosticIssue` in issue-detail-sheet.tsx).
        let diagnostics = issues[0].diagnostics.as_deref().expect("diagnostics");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "REJECTED_ACTIVITY");
        assert_eq!(
            diagnostics[0].message_key.as_deref(),
            Some("issue:data_rejected_activity")
        );
        assert_eq!(diagnostics[0].params["count"], 1);
        assert_eq!(diagnostics[0].title, issues[0].title);
        assert_eq!(diagnostics[0].explanation, issues[0].message);
        let activity = diagnostics[0].evidence[0]
            .activity_issue
            .as_ref()
            .expect("activity evidence");
        assert_eq!(activity.activity_id, "buy-1");
        assert!(matches!(
            activity.reason,
            Some(wealthfolio_portfolio_engine::ActivityReason::MissingFxRate { .. })
        ));

        let mut changed = engine_issue(ConsistencyIssueType::RejectedActivity, "buy-1");
        changed.engine_issue = Some(crate::portfolio::projection::ActivityIssue {
            activity_id: "buy-1".to_string(),
            kind: crate::portfolio::projection::ActivityIssueKind::Rejected,
            message: "a different message".to_string(),
            reason: None,
        });
        let changed = check.analyze(&[changed], &ctx);
        assert_eq!(
            issues[0].id, changed[0].id,
            "reason and wording do not change dismissal identity"
        );
        assert_eq!(issues[0].data_hash, changed[0].data_hash);
    }

    #[test]
    fn test_orphan_activity_account() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues_data = vec![ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::OrphanActivityAccount,
            record_id: "act_123".to_string(),
            description: "Activity references deleted account".to_string(),
            account_id: Some("acc_deleted".to_string()),
            asset_id: None,
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: None,
            activity_date: None,
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: None,
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].category, HealthCategory::DataConsistency);
    }

    #[test]
    fn test_negative_position() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues_data = vec![ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::NegativePosition,
            record_id: "pos_123".to_string(),
            description: "Position has negative quantity".to_string(),
            account_id: Some("acc_1".to_string()),
            asset_id: Some("SEC:AAPL:XNAS".to_string()),
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: None,
            activity_date: None,
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: None,
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
    }

    #[test]
    fn invalid_snapshot_date_links_to_exact_snapshot() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let date = chrono::NaiveDate::from_ymd_opt(224, 7, 20).unwrap();
        let issues = check.analyze(
            &[ConsistencyIssueInfo {
                issue_type: ConsistencyIssueType::InvalidSnapshotDate,
                record_id: format!("acc-1:{}", date),
                description: "Brokerage".to_string(),
                account_id: Some("acc-1".to_string()),
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: Some(date),
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: None,
                snapshot_source: Some("CSV_IMPORT".to_string()),
                snapshot_min_date: chrono::NaiveDate::from_ymd_opt(1970, 1, 1),
                snapshot_max_date: chrono::NaiveDate::from_ymd_opt(2026, 8, 6),
                end_date: None,
                engine_issue: None,
            }],
            &ctx,
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].code.as_deref(), Some("INVALID_SNAPSHOT_DATE"));
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[0]
                .message_key
                .as_deref(),
            Some("invalid_holdings_date_unsupported")
        );
        assert!(issues[0]
            .details
            .as_deref()
            .unwrap()
            .contains("Dates you can use: 1970-01-01 to 2026-08-06"));
        let navigate = issues[0].navigate_action.as_ref().unwrap();
        assert_eq!(navigate.route, "/accounts/acc-1");
        assert_eq!(
            navigate.query.as_ref().unwrap().get("snapshotDate"),
            Some(&serde_json::json!("0224-07-20"))
        );
        assert_eq!(
            navigate.query.as_ref().unwrap().get("snapshotId"),
            Some(&serde_json::json!(format!("acc-1:{}", date)))
        );
    }

    #[test]
    fn malformed_snapshot_date_links_to_snapshot_id() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues = check.analyze(
            &[ConsistencyIssueInfo {
                issue_type: ConsistencyIssueType::InvalidSnapshotDate,
                record_id: "snapshot-1".to_string(),
                description: "Brokerage".to_string(),
                account_id: Some("acc-1".to_string()),
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: None,
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: Some("not-a-date".to_string()),
                snapshot_source: Some("CSV_IMPORT".to_string()),
                snapshot_min_date: chrono::NaiveDate::from_ymd_opt(1970, 1, 1),
                snapshot_max_date: chrono::NaiveDate::from_ymd_opt(2026, 8, 6),
                end_date: None,
                engine_issue: None,
            }],
            &ctx,
        );

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].title, "A holdings entry has a malformed date");
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[0]
                .message_key
                .as_deref(),
            Some("invalid_holdings_date_malformed")
        );
        let query = issues[0]
            .navigate_action
            .as_ref()
            .unwrap()
            .query
            .as_ref()
            .unwrap();
        assert_eq!(
            query.get("snapshotId"),
            Some(&serde_json::json!("snapshot-1"))
        );
        assert_eq!(
            query.get("snapshotDate"),
            Some(&serde_json::json!("not-a-date"))
        );
    }

    #[test]
    fn invalid_activities_on_same_date_are_counted_and_explained() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let date = chrono::NaiveDate::from_ymd_opt(1969, 12, 31).unwrap();
        let first = ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::InvalidSnapshotDate,
            record_id: "activity-1".to_string(),
            description: "TD Invest".to_string(),
            account_id: Some("acc-1".to_string()),
            asset_id: None,
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: None,
            activity_date: Some(date),
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: Some("activity-1".to_string()),
            snapshot_date_raw: None,
            snapshot_source: Some("ACCOUNT_ACTIVITY".to_string()),
            snapshot_min_date: chrono::NaiveDate::from_ymd_opt(1970, 1, 1),
            snapshot_max_date: chrono::NaiveDate::from_ymd_opt(2026, 8, 6),
            end_date: None,
            engine_issue: None,
        };
        let mut second = first.clone();
        second.record_id = "activity-2".to_string();
        second.activity_id = Some("activity-2".to_string());

        let issues = check.analyze(&[first, second], &ctx);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].affected_count, 2);
        assert_eq!(issues[0].title, "2 activities have unsupported dates");
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[0]
                .message_key
                .as_deref(),
            Some("invalid_activity_date")
        );
        assert!(issues[0]
            .message
            .contains("This account wasn't recalculated"));
        assert!(issues[0]
            .message
            .contains("Change their dates to January 1, 1970 or later"));
        let diagnostic = &issues[0].diagnostics.as_ref().unwrap()[0];
        assert_eq!(diagnostic.code, "INVALID_ACTIVITY_DATE");
        assert!(diagnostic
            .evidence
            .iter()
            .any(|evidence| evidence.label == "Affected activities" && evidence.value == "2"));
        assert_eq!(
            issues[0].navigate_action.as_ref().unwrap().label,
            "Review activities"
        );
    }

    #[test]
    fn test_legacy_classification() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues_data = vec![ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::LegacyClassification,
            record_id: "SEC:AAPL:XNAS".to_string(),
            description: "Asset has legacy sector data".to_string(),
            account_id: None,
            asset_id: Some("SEC:AAPL:XNAS".to_string()),
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: None,
            activity_date: None,
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: None,
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Info);
        // The legacy-classification finding routes to taxonomy settings rather
        // than offering the old unimplemented per-asset classification fix action;
        // the working migration lives on the ClassificationCheck finding.
        assert!(issues[0].fix_action.is_none());
        assert!(issues[0].navigate_action.is_some());
    }

    #[test]
    fn test_multiple_issue_types() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues_data = vec![
            ConsistencyIssueInfo {
                issue_type: ConsistencyIssueType::OrphanActivityAccount,
                record_id: "act_1".to_string(),
                description: "Orphan 1".to_string(),
                account_id: None,
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: None,
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            },
            ConsistencyIssueInfo {
                issue_type: ConsistencyIssueType::OrphanActivityAccount,
                record_id: "act_2".to_string(),
                description: "Orphan 2".to_string(),
                account_id: None,
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: None,
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            },
            ConsistencyIssueInfo {
                issue_type: ConsistencyIssueType::NegativePosition,
                record_id: "pos_1".to_string(),
                description: "Negative".to_string(),
                account_id: None,
                asset_id: None,
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: None,
                asset_symbol: None,
                asset_name: None,
                quantity: None,
                proceeds: None,
                reason: None,
                activity_id: None,
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            },
        ];

        let issues = check.analyze(&issues_data, &ctx);
        // Should have 2 issues: one for orphan accounts (2 records), one for negative (1 record)
        assert_eq!(issues.len(), 2);
    }

    fn negative_balance_info(
        issue_type: ConsistencyIssueType,
        account_id: &str,
        cash: Decimal,
        total: Decimal,
    ) -> ConsistencyIssueInfo {
        ConsistencyIssueInfo {
            issue_type,
            record_id: account_id.to_string(),
            description: format!("{account_id} name"),
            account_id: Some(account_id.to_string()),
            asset_id: None,
            first_negative_date: Some(chrono::NaiveDate::from_ymd_opt(2025, 1, 10).unwrap()),
            cash_balance: Some(cash),
            total_value_at_date: Some(total),
            account_currency: Some("EUR".to_string()),
            activity_date: None,
            asset_symbol: None,
            asset_name: None,
            quantity: None,
            proceeds: None,
            reason: None,
            activity_id: None,
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }
    }

    fn primary_navigate(diagnostic: &HealthDiagnostic) -> &NavigateAction {
        diagnostic
            .actions
            .iter()
            .find(|action| action.primary)
            .and_then(|action| match &action.action {
                crate::health::model::ActionRef::Navigate { action } => Some(action),
                _ => None,
            })
            .expect("primary navigate action")
    }

    #[test]
    fn missing_exchange_rate_history_diagnostic_opens_rate_settings() {
        let mut issue = engine_issue(ConsistencyIssueType::IncompleteValuationValue, "snapshot");
        issue.reason = Some(ValuationIssueReason::MissingFxRate);
        let diagnostic = valuation_diagnostic(&issue, Severity::Warning)
            .expect("missing exchange rate diagnostic");
        assert_eq!(
            primary_navigate(&diagnostic),
            &NavigateAction::to_general_settings()
        );
    }

    #[test]
    fn test_negative_account_balance() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        // A buy with no deposit: cash is negative while total value is not.
        let issues_data = vec![negative_balance_info(
            ConsistencyIssueType::NegativeAccountBalance,
            "acc_123",
            rust_decimal_macros::dec!(-1000),
            rust_decimal_macros::dec!(0),
        )];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        let issue = &issues[0];
        assert_eq!(issue.severity, Severity::Warning);
        assert_eq!(issue.category, HealthCategory::DataConsistency);
        assert_eq!(issue.title, "Account had a negative balance");
        assert!(issue
            .message
            .contains("a buy has no deposit or transfer in before it"));

        let diagnostics = issue.diagnostics.as_ref().unwrap();
        assert_eq!(diagnostics.len(), 1);
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.code, "CASH_WENT_NEGATIVE");
        assert_eq!(
            diagnostic.message_key.as_deref(),
            Some("cash_went_negative")
        );
        assert_eq!(diagnostic.date.as_deref(), Some("2025-01-10"));
        let evidence: Vec<(&str, &str)> = diagnostic
            .evidence
            .iter()
            .map(|row| (row.label.as_str(), row.value.as_str()))
            .collect();
        assert_eq!(
            evidence,
            vec![("Account", "acc_123 name"), ("Date", "2025-01-10")]
        );
        let review = primary_navigate(diagnostic);
        assert_eq!(review.route, "/activities");
        assert_eq!(
            review.query,
            Some(serde_json::json!({
                "account": "acc_123",
                "from": "2025-01-10",
                "to": "2025-01-10",
                "healthContext": "activity"
            }))
        );
        assert_eq!(
            diagnostic.evidence[0].route.as_deref(),
            Some(
                "/activities?account=acc_123&from=2025-01-10&healthContext=activity&to=2025-01-10"
            )
        );
        assert_eq!(issue.navigate_action.as_ref(), Some(review));
    }

    #[test]
    fn negative_balance_cause_counts_cash_as_the_negative_balance_check_does() {
        use rust_decimal_macros::dec;
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        for (cash, below_zero) in [(dec!(-0.00001), false), (dec!(-0.005), true)] {
            // A sell with no buy took total value to -50 on the same day.
            let mut info = negative_balance_info(
                ConsistencyIssueType::NegativeAccountBalance,
                "acc",
                cash,
                dec!(-50),
            );
            info.account_currency = Some("USD".to_string());
            let issues = check.analyze(&[info], &ctx);
            let diagnostic = &issues[0].diagnostics.as_ref().unwrap()[0];
            let details = issues[0].details.as_deref().unwrap_or_default();
            if below_zero {
                assert_eq!(diagnostic.code, "CASH_AND_HOLDINGS_WENT_NEGATIVE", "{cash}");
                assert!(details.contains("Cash: -0.01 USD"), "{cash}: {details}");
            } else {
                assert_eq!(diagnostic.code, "HOLDINGS_WENT_NEGATIVE", "{cash}");
                assert!(details.contains("missing Buy"), "{cash}: {details}");
                assert!(details.contains("Cash: 0.00 USD"), "{cash}: {details}");
            }
        }
        // Each part rounds to zero, but the total is flagged: the holdings
        // carry it, shown rounded away from zero.
        let issues = check.analyze(
            &[{
                let mut info = negative_balance_info(
                    ConsistencyIssueType::NegativeAccountBalance,
                    "acc",
                    dec!(-0.004),
                    dec!(-0.008),
                );
                info.account_currency = Some("USD".to_string());
                info
            }],
            &ctx,
        );
        let details = issues[0].details.as_deref().unwrap_or_default();
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[0].code,
            "HOLDINGS_WENT_NEGATIVE"
        );
        assert!(
            details.contains("Cash: 0.00 USD | Investments: -0.01 USD"),
            "{details}"
        );
        assert!(details.contains("missing Buy"), "{details}");
    }

    #[test]
    fn negative_account_balance_names_the_cause_and_links_each_account() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues_data = vec![
            negative_balance_info(
                ConsistencyIssueType::NegativeAccountBalance,
                "unfunded_buy",
                rust_decimal_macros::dec!(-1000),
                rust_decimal_macros::dec!(200),
            ),
            negative_balance_info(
                ConsistencyIssueType::NegativeAccountBalance,
                "sell_without_buy",
                rust_decimal_macros::dec!(300),
                rust_decimal_macros::dec!(-50),
            ),
            negative_balance_info(
                ConsistencyIssueType::NegativeAccountBalance,
                "both",
                rust_decimal_macros::dec!(-10),
                rust_decimal_macros::dec!(-30),
            ),
        ];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].title, "3 accounts had a negative balance");
        let causes: Vec<(&str, &str)> = issues[0]
            .diagnostics
            .as_ref()
            .unwrap()
            .iter()
            .map(|diagnostic| {
                let account = primary_navigate(diagnostic)
                    .query
                    .as_ref()
                    .and_then(|query| query.get("account"))
                    .and_then(|account| account.as_str())
                    .unwrap();
                (account, diagnostic.code.as_str())
            })
            .collect();
        assert_eq!(
            causes,
            vec![
                ("unfunded_buy", "CASH_WENT_NEGATIVE"),
                ("sell_without_buy", "HOLDINGS_WENT_NEGATIVE"),
                ("both", "CASH_AND_HOLDINGS_WENT_NEGATIVE"),
            ]
        );
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[1]
                .message_key
                .as_deref(),
            Some("holdings_went_negative")
        );
        assert_eq!(
            issues[0].diagnostics.as_ref().unwrap()[2]
                .message_key
                .as_deref(),
            Some("cash_and_holdings_went_negative")
        );
    }

    #[test]
    fn negative_cash_account_links_its_overdraft_day() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues_data = vec![negative_balance_info(
            ConsistencyIssueType::NegativeCashBalance,
            "bank",
            rust_decimal_macros::dec!(-100),
            rust_decimal_macros::dec!(-100),
        )];

        let issues = check.analyze(&issues_data, &ctx);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Info);
        let diagnostic = &issues[0].diagnostics.as_ref().unwrap()[0];
        assert_eq!(diagnostic.code, "CASH_ACCOUNT_WENT_NEGATIVE");
        assert_eq!(
            diagnostic.message_key.as_deref(),
            Some("cash_account_went_negative")
        );
        assert_eq!(diagnostic.severity, Severity::Info);
        assert_eq!(
            primary_navigate(diagnostic)
                .query
                .as_ref()
                .and_then(|query| query.get("account")),
            Some(&serde_json::json!("bank"))
        );
    }

    #[test]
    fn test_missing_lot_disposal_for_sell() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues_data = vec![ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::MissingLotDisposalForSell,
            record_id: "sell-aapl".to_string(),
            description: "Business Investment".to_string(),
            account_id: Some("business".to_string()),
            asset_id: Some("aapl".to_string()),
            first_negative_date: None,
            cash_balance: None,
            total_value_at_date: None,
            account_currency: Some("USD".to_string()),
            activity_date: Some(chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()),
            asset_symbol: Some("AAPL".to_string()),
            asset_name: Some("Apple Inc.".to_string()),
            quantity: Some(rust_decimal_macros::dec!(1)),
            proceeds: Some(rust_decimal_macros::dec!(291.10598755)),
            reason: None,
            activity_id: None,
            snapshot_date_raw: None,
            snapshot_source: None,
            snapshot_min_date: None,
            snapshot_max_date: None,
            end_date: None,
            engine_issue: None,
        }];

        let issues = check.analyze(&issues_data, &ctx);

        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
        assert_eq!(issues[0].category, HealthCategory::DataConsistency);
        assert_eq!(issues[0].title, "Sale missing cost-basis match");
        assert!(issues[0]
            .message
            .contains("realized gain/loss and performance attribution"));
        assert!(issues[0]
            .details
            .as_deref()
            .is_some_and(|details| details.contains("AAPL on 2026-06-01")));
        let navigate_action = issues[0].navigate_action.as_ref().unwrap();
        assert_eq!(navigate_action.route, "/activities");
        assert_eq!(
            navigate_action
                .query
                .as_ref()
                .and_then(|query| query.get("types")),
            Some(&serde_json::json!("SELL"))
        );
    }

    #[test]
    fn valuation_quality_plural_titles_are_specific() {
        fn valuation_issue(
            issue_type: ConsistencyIssueType,
            record_id: &str,
            reason: Option<ValuationIssueReason>,
        ) -> ConsistencyIssueInfo {
            let is_basis_activity = reason == Some(ValuationIssueReason::IncompleteBasisActivity);
            let activity_date = if record_id.ends_with("-2") {
                chrono::NaiveDate::from_ymd_opt(2026, 6, 2).unwrap()
            } else {
                chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()
            };
            ConsistencyIssueInfo {
                issue_type,
                record_id: record_id.to_string(),
                description: "TFSA".to_string(),
                account_id: Some("acc_tfsa".to_string()),
                asset_id: is_basis_activity.then(|| "asset_aapl".to_string()),
                first_negative_date: None,
                cash_balance: None,
                total_value_at_date: None,
                account_currency: None,
                activity_date: Some(activity_date),
                asset_symbol: is_basis_activity.then(|| "AAPL".to_string()),
                asset_name: is_basis_activity.then(|| "Apple Inc.".to_string()),
                quantity: None,
                proceeds: None,
                reason,
                activity_id: is_basis_activity.then(|| record_id.to_string()),
                snapshot_date_raw: None,
                snapshot_source: None,
                snapshot_min_date: None,
                snapshot_max_date: None,
                end_date: None,
                engine_issue: None,
            }
        }

        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues_data = vec![
            valuation_issue(
                ConsistencyIssueType::MissingGeneratedValuation,
                "missing-1",
                None,
            ),
            valuation_issue(
                ConsistencyIssueType::MissingGeneratedValuation,
                "missing-2",
                None,
            ),
            valuation_issue(
                ConsistencyIssueType::IncompleteValuationValue,
                "value-1",
                None,
            ),
            valuation_issue(
                ConsistencyIssueType::IncompleteValuationValue,
                "value-2",
                None,
            ),
            valuation_issue(
                ConsistencyIssueType::IncompleteValuationBasis,
                "basis-1",
                Some(ValuationIssueReason::IncompleteBasisActivity),
            ),
            valuation_issue(
                ConsistencyIssueType::IncompleteValuationBasis,
                "basis-2",
                Some(ValuationIssueReason::IncompleteBasisActivity),
            ),
            valuation_issue(
                ConsistencyIssueType::UnknownPerformanceFlowSource,
                "flow-1",
                None,
            ),
            valuation_issue(
                ConsistencyIssueType::UnknownPerformanceFlowSource,
                "flow-2",
                None,
            ),
        ];

        let issues = check.analyze(&issues_data, &ctx);
        let title_for = |prefix: &str| {
            issues
                .iter()
                .find(|issue| issue.id.starts_with(prefix))
                .map(|issue| issue.title.as_str())
        };

        assert_eq!(
            title_for("missing_generated_valuation:"),
            Some("2 daily account values are missing")
        );
        assert_eq!(
            title_for("incomplete_valuation_value:"),
            Some("2 prices or values are missing")
        );
        assert_eq!(
            title_for("incomplete_valuation_basis:"),
            Some("2 transactions are missing purchase prices")
        );
        assert_eq!(
            title_for("unknown_performance_flow_source:"),
            Some("2 transfer dates need review")
        );

        let unknown_flow_issue = issues
            .iter()
            .find(|issue| issue.id.starts_with("unknown_performance_flow_source:"))
            .expect("unknown flow issue");
        let navigate_query = unknown_flow_issue
            .navigate_action
            .as_ref()
            .and_then(|action| action.query.as_ref())
            .expect("unknown flow activity query");
        assert_eq!(
            navigate_query.get("types"),
            Some(&serde_json::json!("TRANSFER_IN,TRANSFER_OUT"))
        );
        assert!(navigate_query.get("q").is_none());
        assert_eq!(
            navigate_query.get("account"),
            Some(&serde_json::json!("acc_tfsa"))
        );
        assert_eq!(
            navigate_query.get("from"),
            Some(&serde_json::json!("2026-06-01"))
        );
        assert_eq!(
            navigate_query.get("to"),
            Some(&serde_json::json!("2026-06-01"))
        );
        assert_eq!(
            navigate_query.get("healthContext"),
            Some(&serde_json::json!("activity"))
        );
        let transfer_diagnostics = unknown_flow_issue
            .diagnostics
            .as_ref()
            .expect("transfer diagnostics");
        assert_eq!(transfer_diagnostics.len(), 2);
        assert!(transfer_diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code == "TRANSFER_DATE_NEEDS_REVIEW"));
        assert!(transfer_diagnostics
            .iter()
            .all(|diagnostic| diagnostic.message_key.as_deref()
                == Some("transfer_date_needs_review")));
        assert!(transfer_diagnostics.iter().all(|diagnostic| diagnostic
            .evidence
            .iter()
            .any(|evidence| evidence.label == "Transfer")));
        let transfer_dates: Vec<_> = transfer_diagnostics
            .iter()
            .flat_map(|diagnostic| diagnostic.evidence.iter())
            .filter(|evidence| evidence.label == "Date")
            .map(|evidence| evidence.value.as_str())
            .collect();
        assert!(transfer_dates.contains(&"2026-06-01"));
        assert!(transfer_dates.contains(&"2026-06-02"));
        assert!(transfer_diagnostics
            .iter()
            .flat_map(|diagnostic| diagnostic.evidence.iter())
            .filter(|evidence| evidence.label == "Transfer")
            .filter_map(|evidence| evidence.route.as_deref())
            .any(|route| route.contains("from=2026-06-02")));

        let basis_issue = issues
            .iter()
            .find(|issue| issue.id.starts_with("incomplete_valuation_basis:"))
            .expect("basis issue");
        let diagnostic = &basis_issue.diagnostics.as_ref().expect("basis diagnostics")[0];
        assert_eq!(diagnostic.evidence[0].label, "Transaction");
    }

    #[test]
    fn valuation_diagnostic_message_keys_distinguish_reasons() {
        for (reason, key) in [
            (
                ValuationIssueReason::MissingMarketQuote,
                "valuation_missing_market_quote",
            ),
            (
                ValuationIssueReason::MissingManualValuation,
                "valuation_missing_manual_valuation",
            ),
            (
                ValuationIssueReason::MissingFxRate,
                "valuation_missing_fx_rate",
            ),
            (ValuationIssueReason::Unavailable, "unavailable_valuation"),
            (ValuationIssueReason::Unknown, "incomplete_valuation"),
            (
                ValuationIssueReason::IncompleteBasisActivity,
                "incomplete_basis_activity",
            ),
            (
                ValuationIssueReason::IncompleteBasisSnapshot,
                "incomplete_basis_snapshot",
            ),
        ] {
            let mut issue = engine_issue(ConsistencyIssueType::IncompleteValuationValue, "record");
            issue.reason = Some(reason);
            let diagnostic = valuation_diagnostic(&issue, Severity::Warning).expect("diagnostic");
            assert_eq!(diagnostic.message_key.as_deref(), Some(key));
        }
    }

    #[test]
    fn fallback_diagnostic_reuses_missing_activity_currency_issue_copy() {
        let issue = engine_issue(ConsistencyIssueType::MissingActivityCurrency, "record");
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);
        let issues = DataConsistencyCheck::new().analyze(&[issue], &ctx);
        let diagnostic = &issues[0].diagnostics.as_ref().unwrap()[0];
        assert_eq!(
            diagnostic.message_key.as_deref(),
            Some("issue:data_missing_activity_currency")
        );
        assert_eq!(diagnostic.params["count"], 1);
    }

    #[test]
    fn missing_valuation_source_range_keeps_the_issue_id() {
        let gap = |end_date: Option<NaiveDate>| ConsistencyIssueInfo {
            issue_type: ConsistencyIssueType::IncompleteValuationValue,
            asset_id: Some("asset-xyz".to_string()),
            asset_symbol: Some("XYZ".to_string()),
            reason: Some(ValuationIssueReason::MissingMarketQuote),
            activity_id: None,
            end_date,
            ..engine_issue(ConsistencyIssueType::IncompleteValuationValue, "gap")
        };
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let without = check.analyze(&[gap(None)], &ctx);
        let with = check.analyze(&[gap(NaiveDate::from_ymd_opt(2025, 1, 9))], &ctx);

        let diagnostic = &with[0].diagnostics.as_ref().expect("diagnostics")[0];
        assert_eq!(
            diagnostic.date_range,
            Some(HealthDateRange::new("2025-01-06", "2025-01-09"))
        );
        assert_eq!(with[0].id, without[0].id);
        assert_eq!(with[0].data_hash, without[0].data_hash);
        assert_eq!(
            diagnostic.fingerprint,
            without[0].diagnostics.as_ref().expect("diagnostics")[0].fingerprint
        );
        assert_eq!(diagnostic.severity, Severity::Warning);
    }

    #[test]
    fn test_no_issues() {
        let check = DataConsistencyCheck::new();
        let ctx = HealthContext::new(HealthConfig::default(), "USD", 100_000.0);

        let issues = check.analyze(&[], &ctx);
        assert!(issues.is_empty());
    }
}
