//! Local account valuation projection and in-memory recipient FX aggregation
//! for encrypted household balance sharing (v1).

use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use wealthfolio_core::{
    accounts::{
        account_supports_purpose, is_liability_account_type, Account, AccountOwnershipKind,
        AccountPurpose, AccountServiceTrait,
    },
    assets::AssetServiceTrait,
    constants::DECIMAL_PRECISION,
    fx::{currency::normalize_amount, FxServiceTrait},
    portfolio::{
        snapshot::{AccountStateSnapshot, SnapshotServiceTrait},
        valuation::{CurrentAccountValuationService, ValuationStatus},
    },
    quotes::QuoteServiceTrait,
    utils::time_utils::{parse_user_timezone_or_default, user_date_from_utc},
};
use wealthfolio_device_sync::{
    HouseholdSharedAccountSnapshot, HouseholdSnapshotPayload, SharedAccountOwnership,
    SharedAccountValuationStatus, HOUSEHOLD_MAX_SHARED_ACCOUNTS, HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
};

use super::types::{
    EligibleShareAccountDto, HouseholdConvertedAccountView, HouseholdGrantDirection,
    PublisherAccountConfig, STALE_SNAPSHOT_HOURS,
};

/// Computed native-currency valuation for a single local account.
#[derive(Debug, Clone)]
pub struct LocalAccountBalanceProjection {
    pub account: Account,
    pub net_value: Option<Decimal>,
    pub valuation_status: SharedAccountValuationStatus,
    pub valued_at: DateTime<Utc>,
    pub source_as_of: Option<DateTime<Utc>>,
}

/// Returns `true` if a local account is eligible for household balance sharing.
pub fn is_account_share_eligible(account: &Account) -> bool {
    !account.is_archived
        && account.is_active
        && account.ownership_kind() != AccountOwnershipKind::LegacyPartner
        && account_supports_purpose(&account.account_type, AccountPurpose::NetWorth)
}

fn map_valuation_status(status: ValuationStatus) -> SharedAccountValuationStatus {
    match status {
        ValuationStatus::Complete => SharedAccountValuationStatus::Complete,
        ValuationStatus::PartialUnpriced => SharedAccountValuationStatus::Partial,
        ValuationStatus::Unavailable => SharedAccountValuationStatus::Unavailable,
    }
}

fn format_decimal(value: Decimal) -> String {
    value.round_dp(DECIMAL_PRECISION).normalize().to_string()
}

/// Project current native-currency net values for all share-eligible local accounts.
///
/// - Non-liability accounts (`SECURITIES`, `CASH`, `CRYPTOCURRENCY`) reuse
///   `CurrentAccountValuationService` directly.
/// - Liability accounts (`CREDIT_CARD`) compute signed cash balance in the account's
///   own currency from the latest `AccountStateSnapshot` (matching `NetWorthService`:
///   negative owed balance reduces net worth; missing FX yields `Unavailable` with `None`
///   rather than publishing a wrong sign).
#[allow(clippy::too_many_arguments)]
pub async fn value_eligible_local_accounts(
    account_service: &dyn AccountServiceTrait,
    snapshot_service: &dyn SnapshotServiceTrait,
    asset_service: &dyn AssetServiceTrait,
    quote_service: Arc<dyn QuoteServiceTrait>,
    fx_service: &dyn FxServiceTrait,
    base_currency: &str,
    timezone_str: &str,
    now: DateTime<Utc>,
) -> Result<Vec<LocalAccountBalanceProjection>, String> {
    let all_accounts = account_service
        .get_active_non_archived_accounts()
        .map_err(|e| format!("Failed to load accounts: {e}"))?;

    let eligible: Vec<Account> = all_accounts
        .into_iter()
        .filter(is_account_share_eligible)
        .collect();

    if eligible.is_empty() {
        return Ok(Vec::new());
    }

    let tz = parse_user_timezone_or_default(timezone_str);
    let user_today = user_date_from_utc(now, tz);

    let mut non_liability_ids = Vec::new();
    let mut liability_ids = Vec::new();
    for account in &eligible {
        if is_liability_account_type(&account.account_type) {
            liability_ids.push(account.id.clone());
        } else {
            non_liability_ids.push(account.id.clone());
        }
    }

    // 1. Value non-liability accounts via CurrentAccountValuationService.
    let mut valuation_by_account = HashMap::new();
    if !non_liability_ids.is_empty() {
        let current_service = CurrentAccountValuationService::new(
            account_service,
            snapshot_service,
            asset_service,
            quote_service,
            fx_service,
        );
        let response = current_service
            .get_current_valuation_for_scope_at(
                "household_share_projection",
                &non_liability_ids,
                base_currency,
                user_today,
                true,
                now,
            )
            .await
            .map_err(|e| format!("Failed to value accounts: {e}"))?;

        for account_val in response.accounts {
            valuation_by_account.insert(account_val.account_id.clone(), account_val);
        }
    }

    // 2. Value liability accounts (CREDIT_CARD) directly from latest snapshots.
    let liability_snapshots: HashMap<String, AccountStateSnapshot> = if liability_ids.is_empty() {
        HashMap::new()
    } else {
        snapshot_service
            .get_latest_snapshots_as_of(&liability_ids, user_today)
            .map_err(|e| format!("Failed to load credit card snapshots: {e}"))?
    };

    let mut projections = Vec::with_capacity(eligible.len());
    for account in eligible {
        if is_liability_account_type(&account.account_type) {
            let (net_value, status, source_as_of) = match liability_snapshots.get(&account.id) {
                Some(snapshot) => value_liability_snapshot(&account, snapshot, fx_service),
                None => (
                    Some(Decimal::ZERO),
                    SharedAccountValuationStatus::Complete,
                    None,
                ),
            };
            projections.push(LocalAccountBalanceProjection {
                account,
                net_value,
                valuation_status: status,
                valued_at: now,
                source_as_of,
            });
        } else if let Some(val) = valuation_by_account.get(&account.id) {
            let status = map_valuation_status(val.account_value_status);
            let net_value = if status == SharedAccountValuationStatus::Unavailable {
                None
            } else {
                Some(val.total_value.round_dp(DECIMAL_PRECISION))
            };
            projections.push(LocalAccountBalanceProjection {
                account,
                net_value,
                valuation_status: status,
                valued_at: val.calculated_at,
                source_as_of: val.source_data_as_of,
            });
        } else {
            projections.push(LocalAccountBalanceProjection {
                account,
                net_value: None,
                valuation_status: SharedAccountValuationStatus::Unavailable,
                valued_at: now,
                source_as_of: None,
            });
        }
    }

    Ok(projections)
}

fn value_liability_snapshot(
    account: &Account,
    snapshot: &AccountStateSnapshot,
    fx_service: &dyn FxServiceTrait,
) -> (
    Option<Decimal>,
    SharedAccountValuationStatus,
    Option<DateTime<Utc>>,
) {
    let source_as_of = snapshot
        .snapshot_date
        .and_hms_opt(0, 0, 0)
        .map(|dt| DateTime::<Utc>::from_naive_utc_and_offset(dt, Utc));

    let mut total = Decimal::ZERO;
    for (currency, &raw_amount) in &snapshot.cash_balances {
        let (amount, normalized_currency) = normalize_amount(raw_amount, currency);
        if amount.is_zero() {
            continue;
        }
        if normalized_currency.eq_ignore_ascii_case(&account.currency) {
            total += amount;
        } else {
            match fx_service.get_latest_exchange_rate(normalized_currency, &account.currency) {
                Ok(rate) if rate > Decimal::ZERO => {
                    total += amount * rate;
                }
                _ => {
                    // Missing FX on a liability prevents confirming the net sign.
                    return (
                        None,
                        SharedAccountValuationStatus::Unavailable,
                        source_as_of,
                    );
                }
            }
        }
    }

    (
        Some(total.round_dp(DECIMAL_PRECISION)),
        SharedAccountValuationStatus::Complete,
        source_as_of,
    )
}

/// Convert local projections into frontend-facing eligible account DTOs,
/// flagging accounts that were previously shared under legacy `sharedWithHousehold`.
pub fn to_eligible_account_dtos(
    projections: &[LocalAccountBalanceProjection],
    legacy_shared_broker_account_ids: &[String],
) -> Vec<EligibleShareAccountDto> {
    let legacy_set: HashSet<&str> = legacy_shared_broker_account_ids
        .iter()
        .map(String::as_str)
        .collect();

    projections
        .iter()
        .map(|p| {
            let suggested_from_legacy = p
                .account
                .provider_account_id
                .as_deref()
                .is_some_and(|id| legacy_set.contains(id));
            EligibleShareAccountDto {
                id: p.account.id.clone(),
                name: p.account.name.clone(),
                account_type: p.account.account_type.clone(),
                currency: p.account.currency.clone(),
                group: p.account.group.clone(),
                is_broker_connected: p.account.provider_account_id.is_some(),
                suggested_from_legacy,
                current_net_value: p.net_value.map(format_decimal),
                valuation_status: p.valuation_status,
                valued_at: p.valued_at.to_rfc3339(),
                source_as_of: p.source_as_of.map(|dt| dt.to_rfc3339()),
            }
        })
        .collect()
}

/// Build an encrypted-ready v1 `HouseholdSnapshotPayload` from selected publisher accounts
/// and their current local projections.
///
/// Only opaque `shared_account_id`, user-chosen `label`, `account_type`, `ownership`,
/// `currency`, `net_value`, `valuation_status`, `valued_at`, and `source_as_of` are emitted.
pub fn build_snapshot_payload(
    selected: &[PublisherAccountConfig],
    projections: &[LocalAccountBalanceProjection],
    now: DateTime<Utc>,
) -> Result<HouseholdSnapshotPayload, String> {
    if selected.len() > HOUSEHOLD_MAX_SHARED_ACCOUNTS {
        return Err(format!(
            "Cannot share more than {HOUSEHOLD_MAX_SHARED_ACCOUNTS} accounts per grant"
        ));
    }

    let by_local_id: HashMap<&str, &LocalAccountBalanceProjection> = projections
        .iter()
        .map(|p| (p.account.id.as_str(), p))
        .collect();

    let mut accounts = Vec::with_capacity(selected.len());
    for cfg in selected {
        let Some(proj) = by_local_id.get(cfg.local_account_id.as_str()) else {
            // Skip archived, inactive, or deleted accounts so they are dropped from the snapshot.
            continue;
        };
        let label = cfg.label.trim();
        let effective_label = if label.is_empty() {
            proj.account.name.clone()
        } else {
            label.chars().take(120).collect()
        };
        accounts.push(HouseholdSharedAccountSnapshot {
            shared_account_id: cfg.shared_account_id.clone(),
            label: effective_label,
            account_type: proj.account.account_type.clone(),
            ownership: cfg.ownership,
            currency: proj.account.currency.clone(),
            net_value: proj.net_value.map(format_decimal),
            valuation_status: proj.valuation_status,
            valued_at: proj.valued_at.to_rfc3339(),
            source_as_of: proj.source_as_of.map(|dt| dt.to_rfc3339()),
        });
    }

    Ok(HouseholdSnapshotPayload {
        format_version: HOUSEHOLD_SNAPSHOT_FORMAT_VERSION,
        published_at: now.to_rfc3339(),
        accounts,
    })
}

/// Returns `true` if a snapshot timestamp is older than `STALE_SNAPSHOT_HOURS`.
pub fn is_timestamp_stale(timestamp: Option<&str>, now: DateTime<Utc>) -> bool {
    let Some(raw) = timestamp else {
        return false;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(raw) else {
        return false;
    };
    now.signed_duration_since(parsed.with_timezone(&Utc)) > Duration::hours(STALE_SNAPSHOT_HOURS)
}

/// Convert a decrypted snapshot's accounts into the viewer's display currency using local FX.
#[allow(clippy::too_many_arguments)]
pub fn convert_snapshot_accounts_for_view(
    grant_id: &str,
    direction: HouseholdGrantDirection,
    owner_user_id: &str,
    owner_name: Option<&str>,
    payload: &HouseholdSnapshotPayload,
    display_currency: &str,
    fx_service: &dyn FxServiceTrait,
    is_stale: bool,
) -> Vec<HouseholdConvertedAccountView> {
    payload
        .accounts
        .iter()
        .map(|item| {
            let parsed_native = item
                .net_value
                .as_deref()
                .and_then(|s| Decimal::from_str(s.trim()).ok());

            let (converted, fx_unavailable) = match parsed_native {
                None => (None, false),
                Some(native_amount) => {
                    if item.currency.eq_ignore_ascii_case(display_currency)
                        || native_amount.is_zero()
                    {
                        (Some(format_decimal(native_amount)), false)
                    } else {
                        match fx_service.get_latest_exchange_rate(&item.currency, display_currency)
                        {
                            Ok(rate) if rate > Decimal::ZERO => {
                                (Some(format_decimal(native_amount * rate)), false)
                            }
                            _ => (None, true),
                        }
                    }
                }
            };

            HouseholdConvertedAccountView {
                grant_id: grant_id.to_string(),
                direction,
                owner_user_id: owner_user_id.to_string(),
                owner_name: owner_name.map(str::to_string),
                shared_account_id: item.shared_account_id.clone(),
                label: item.label.clone(),
                account_type: item.account_type.clone(),
                ownership: item.ownership,
                currency: item.currency.clone(),
                native_net_value: item.net_value.clone(),
                converted_net_value: converted,
                display_currency: display_currency.to_string(),
                fx_unavailable,
                valuation_status: item.valuation_status,
                valued_at: item.valued_at.clone(),
                source_as_of: item.source_as_of.clone(),
                is_stale,
            }
        })
        .collect()
}

/// Aggregated subtotals for Shared Net Worth in the viewer's display currency.
#[derive(Debug, Clone, Default)]
pub struct SharedNetWorthSubtotals {
    pub total_shared_net_worth: Option<String>,
    pub own_shared_subtotal: Option<String>,
    pub partner_shared_subtotal: Option<String>,
    pub joint_shared_subtotal: Option<String>,
    pub has_partial_values: bool,
    pub has_missing_fx: bool,
}

/// Aggregate converted shared accounts into total + own + partner + joint subtotals.
pub fn aggregate_shared_net_worth(
    accounts: &[HouseholdConvertedAccountView],
) -> SharedNetWorthSubtotals {
    if accounts.is_empty() {
        return SharedNetWorthSubtotals::default();
    }

    let mut own_sum = Decimal::ZERO;
    let mut own_has_any = false;
    let mut partner_sum = Decimal::ZERO;
    let mut partner_has_any = false;
    let mut joint_sum = Decimal::ZERO;
    let mut joint_has_any = false;
    let mut total_has_any = false;
    let mut has_partial_values = false;
    let mut has_missing_fx = false;

    for account in accounts {
        if account.fx_unavailable {
            has_missing_fx = true;
            has_partial_values = true;
        }
        if account.valuation_status != SharedAccountValuationStatus::Complete {
            has_partial_values = true;
        }

        let Some(val) = account
            .converted_net_value
            .as_deref()
            .and_then(|s| Decimal::from_str(s).ok())
        else {
            has_partial_values = true;
            continue;
        };

        total_has_any = true;
        match (account.direction, account.ownership) {
            (_, SharedAccountOwnership::Joint) => {
                joint_sum += val;
                joint_has_any = true;
            }
            (HouseholdGrantDirection::Outgoing, SharedAccountOwnership::Owner) => {
                own_sum += val;
                own_has_any = true;
            }
            (HouseholdGrantDirection::Incoming, SharedAccountOwnership::Owner) => {
                partner_sum += val;
                partner_has_any = true;
            }
        }
    }

    let total_sum = own_sum + partner_sum + joint_sum;
    SharedNetWorthSubtotals {
        total_shared_net_worth: total_has_any.then(|| format_decimal(total_sum)),
        own_shared_subtotal: own_has_any.then(|| format_decimal(own_sum)),
        partner_shared_subtotal: partner_has_any.then(|| format_decimal(partner_sum)),
        joint_shared_subtotal: joint_has_any.then(|| format_decimal(joint_sum)),
        has_partial_values,
        has_missing_fx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use wealthfolio_core::fx::{ExchangeRate, FxError};

    struct StubFxService {
        rates: HashMap<(String, String), Decimal>,
    }

    #[async_trait::async_trait]
    impl FxServiceTrait for StubFxService {
        fn initialize(&self) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn add_exchange_rate(
            &self,
            _: wealthfolio_core::fx::NewExchangeRate,
        ) -> wealthfolio_core::Result<ExchangeRate> {
            unimplemented!()
        }
        async fn update_exchange_rate(
            &self,
            _: &str,
            _: &str,
            _: Decimal,
        ) -> wealthfolio_core::Result<ExchangeRate> {
            unimplemented!()
        }
        fn get_historical_rates(
            &self,
            _: &str,
            _: &str,
            _: i64,
        ) -> wealthfolio_core::Result<Vec<ExchangeRate>> {
            Ok(vec![])
        }
        fn get_latest_exchange_rate(
            &self,
            from_currency: &str,
            to_currency: &str,
        ) -> wealthfolio_core::Result<Decimal> {
            if from_currency == to_currency {
                return Ok(Decimal::ONE);
            }
            self.rates
                .get(&(from_currency.to_string(), to_currency.to_string()))
                .copied()
                .ok_or_else(|| {
                    wealthfolio_core::Error::Fx(FxError::RateNotFound(format!(
                        "{from_currency}->{to_currency}"
                    )))
                })
        }
        fn get_exchange_rate_for_date(
            &self,
            from: &str,
            to: &str,
            _: NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            self.get_latest_exchange_rate(from, to)
        }
        fn get_latest_exchange_rates(&self) -> wealthfolio_core::Result<Vec<ExchangeRate>> {
            Ok(vec![])
        }
        fn convert_currency(
            &self,
            amount: Decimal,
            from: &str,
            to: &str,
        ) -> wealthfolio_core::Result<Decimal> {
            Ok(amount * self.get_latest_exchange_rate(from, to)?)
        }
        fn convert_currency_for_date(
            &self,
            amount: Decimal,
            from: &str,
            to: &str,
            date: NaiveDate,
        ) -> wealthfolio_core::Result<Decimal> {
            Ok(amount * self.get_exchange_rate_for_date(from, to, date)?)
        }
        async fn register_currency_pair(&self, _: &str, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn register_currency_pair_manual(
            &self,
            _: &str,
            _: &str,
        ) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn delete_exchange_rate(&self, _: &str) -> wealthfolio_core::Result<()> {
            Ok(())
        }
        async fn ensure_fx_pairs(&self, _: Vec<(String, String)>) -> wealthfolio_core::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn aggregate_handles_credit_cards_joint_multi_currency_and_missing_fx() {
        let mut rates = HashMap::new();
        rates.insert(("CAD".to_string(), "USD".to_string()), Decimal::new(75, 2));
        let fx = StubFxService { rates };

        let outgoing_payload = HouseholdSnapshotPayload {
            format_version: 1,
            published_at: "2027-01-02T05:00:00Z".to_string(),
            accounts: vec![
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "a1".to_string(),
                    label: "My Checking".to_string(),
                    account_type: "CASH".to_string(),
                    ownership: SharedAccountOwnership::Owner,
                    currency: "USD".to_string(),
                    net_value: Some("1000".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: None,
                },
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "a2".to_string(),
                    label: "Joint Mortgage Reserve".to_string(),
                    account_type: "CASH".to_string(),
                    ownership: SharedAccountOwnership::Joint,
                    currency: "CAD".to_string(),
                    net_value: Some("2000".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: None,
                },
            ],
        };

        let incoming_payload = HouseholdSnapshotPayload {
            format_version: 1,
            published_at: "2027-01-02T05:00:00Z".to_string(),
            accounts: vec![
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "b1".to_string(),
                    label: "Partner Card".to_string(),
                    account_type: "CREDIT_CARD".to_string(),
                    ownership: SharedAccountOwnership::Owner,
                    currency: "USD".to_string(),
                    net_value: Some("-250".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: None,
                },
                HouseholdSharedAccountSnapshot {
                    shared_account_id: "b2".to_string(),
                    label: "Partner EUR Account".to_string(),
                    account_type: "CASH".to_string(),
                    ownership: SharedAccountOwnership::Owner,
                    currency: "EUR".to_string(),
                    net_value: Some("500".to_string()),
                    valuation_status: SharedAccountValuationStatus::Complete,
                    valued_at: "2027-01-02T05:00:00Z".to_string(),
                    source_as_of: None,
                },
            ],
        };

        let mut all = convert_snapshot_accounts_for_view(
            "g-out",
            HouseholdGrantDirection::Outgoing,
            "u-alice",
            Some("Alice"),
            &outgoing_payload,
            "USD",
            &fx,
            false,
        );
        all.extend(convert_snapshot_accounts_for_view(
            "g-in",
            HouseholdGrantDirection::Incoming,
            "u-bob",
            Some("Bob"),
            &incoming_payload,
            "USD",
            &fx,
            false,
        ));

        let totals = aggregate_shared_net_worth(&all);
        // Own: +1000, Joint: 2000 * 0.75 = +1500, Partner: -250 (EUR skipped due to missing FX).
        // Total: 1000 + 1500 - 250 = 2250.
        assert_eq!(totals.own_shared_subtotal.as_deref(), Some("1000"));
        assert_eq!(totals.joint_shared_subtotal.as_deref(), Some("1500"));
        assert_eq!(totals.partner_shared_subtotal.as_deref(), Some("-250"));
        assert_eq!(totals.total_shared_net_worth.as_deref(), Some("2250"));
        assert!(totals.has_missing_fx);
        assert!(totals.has_partial_values);
        // Native amount preserved for EUR account even without FX.
        let eur = all.iter().find(|a| a.shared_account_id == "b2").unwrap();
        assert_eq!(eur.native_net_value.as_deref(), Some("500"));
        assert_eq!(eur.converted_net_value, None);
        assert!(eur.fx_unavailable);
    }

    #[test]
    fn liability_snapshot_missing_fx_returns_unavailable_none() {
        let fx = StubFxService {
            rates: HashMap::new(),
        };
        let account = Account {
            id: "card-1".to_string(),
            account_type: "CREDIT_CARD".to_string(),
            currency: "USD".to_string(),
            ..Default::default()
        };

        let mut cash_balances = HashMap::new();
        cash_balances.insert("EUR".to_string(), Decimal::from(-100));
        let snapshot = AccountStateSnapshot {
            id: "snap-1".to_string(),
            account_id: "card-1".to_string(),
            snapshot_date: NaiveDate::from_ymd_opt(2027, 1, 2).unwrap(),
            currency: "USD".to_string(),
            base_currency: Some("USD".to_string()),
            positions: HashMap::new(),
            cash_balances,
            cash_total_account_currency: Decimal::ZERO,
            cash_total_base_currency: Decimal::ZERO,
            cost_basis: Decimal::ZERO,
            net_contribution: Decimal::ZERO,
            net_contribution_base: Decimal::ZERO,
            calculated_at: Utc::now().naive_utc(),
            source: wealthfolio_core::portfolio::snapshot::SnapshotSource::Calculated,
        };

        let (net_val, status, _) = value_liability_snapshot(&account, &snapshot, &fx);
        assert_eq!(net_val, None);
        assert_eq!(status, SharedAccountValuationStatus::Unavailable);
    }
}
