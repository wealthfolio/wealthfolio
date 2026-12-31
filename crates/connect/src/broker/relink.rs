//! Broker account discovery, matching, and relink orchestration models.
//!
//! Keeps unresolved broker accounts out of `accounts` (and therefore out of
//! portfolio valuations) until the user decides whether to link them to an
//! existing permanent Wealthfolio account, create a separate account, or skip.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use wealthfolio_core::accounts::{Account, AccountOwnershipKind, TrackingMode};
use wealthfolio_core::activities::AmbiguousRelinkActivityResolution;

use super::models::{BrokerAccount, RAW_TYPE_META_KEY};
use crate::platform::Platform;

/// Confidence tier for a suggested existing-account relink match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerRelinkMatchConfidence {
    Low,
    Medium,
    High,
}

/// Reason a local Wealthfolio account was suggested as a relink candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerRelinkMatchReason {
    /// Exact match on stable `institution_account_id`.
    InstitutionAccountId,
    /// Same institution/platform and matching full or masked account number.
    InstitutionAndNumber,
    /// Previously broker-linked disconnected/orphaned account at the same
    /// institution with matching account type and currency.
    DisconnectedInstitutionAndType,
}

/// A local Wealthfolio account that may correspond to a newly discovered broker account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerRelinkCandidate {
    pub local_account_id: String,
    pub local_account_name: String,
    pub account_type: String,
    pub currency: String,
    pub tracking_mode: TrackingMode,
    pub platform_id: Option<String>,
    pub account_number: Option<String>,
    pub is_archived: bool,
    /// True when the local account is still actively bound to another live broker feed.
    pub is_currently_connected: bool,
    pub previous_provider_account_id: Option<String>,
    pub confidence: BrokerRelinkMatchConfidence,
    pub reason: BrokerRelinkMatchReason,
}

/// A newly discovered broker account held back from automatic creation because
/// one or more existing local Wealthfolio accounts may match it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingBrokerRelink {
    pub provider_account_id: String,
    pub institution_account_id: Option<String>,
    pub brokerage_authorization: Option<String>,
    pub name: String,
    pub account_type: String,
    pub raw_type: Option<String>,
    pub currency: String,
    pub institution_name: Option<String>,
    pub platform_id: Option<String>,
    pub account_number: Option<String>,
    pub is_paper: bool,
    pub candidates: Vec<BrokerRelinkCandidate>,
    /// Unambiguous recommended local account ID when there is a single clear
    /// high- or medium-confidence candidate that is not live-connected elsewhere.
    pub recommended_account_id: Option<String>,
}

/// User decision for resolving a pending broker account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrokerRelinkAction {
    LinkExisting,
    CreateNew,
    Skip,
}

/// Request to preview reconciling a broker account into an existing local account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewBrokerRelinkRequest {
    pub provider_account_id: String,
    pub target_account_id: String,
    #[serde(default)]
    pub start_date: Option<String>,
}

/// Sample of an ambiguous duplicate detected during relink preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconcileAmbiguousPreview {
    pub incoming_source_record_id: String,
    pub candidate_activity_id: String,
    pub activity_type: String,
    pub activity_date: String,
    pub currency: String,
    pub amount: Option<String>,
    pub quantity: Option<String>,
    pub reason: String,
}

/// Strictly read-only preview of linking a broker account to an existing local account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerRelinkPreview {
    pub provider_account_id: String,
    pub target_account_id: String,
    pub target_account_name: String,
    pub tracking_mode: TrackingMode,
    pub provider_ready: bool,
    pub readiness_message: Option<String>,
    pub is_archived_target: bool,
    pub replaces_active_connection: bool,
    pub fetched_activities_count: usize,
    pub matched_existing_count: usize,
    pub new_activities_count: usize,
    pub ambiguous_duplicates_count: usize,
    pub preserved_user_edits_count: usize,
    pub retained_older_history_count: usize,
    pub coverage_gap_warning: Option<String>,
    pub ambiguous_samples: Vec<ReconcileAmbiguousPreview>,
}

fn default_sync_after_resolve() -> bool {
    true
}

/// Request to resolve a pending broker account (link, create separate, or skip).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveBrokerRelinkRequest {
    pub provider_account_id: String,
    pub action: BrokerRelinkAction,
    #[serde(default)]
    pub target_account_id: Option<String>,
    #[serde(default)]
    pub reactivate_if_archived: bool,
    #[serde(default)]
    pub replace_existing_binding: bool,
    #[serde(default)]
    pub start_date: Option<String>,
    #[serde(default = "default_sync_after_resolve")]
    pub sync_after_resolve: bool,
}

/// Summary of the reconciliation sync run immediately after resolving a relink.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrokerAccountReconcileSummary {
    pub provider_ready: bool,
    pub fetched: usize,
    pub matched_existing: usize,
    pub new_inserted: usize,
    pub ambiguous_staged: usize,
    pub preserved_user_edits: usize,
    pub holdings_updated: bool,
    pub warning: Option<String>,
}

/// Result of resolving a pending broker account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveBrokerRelinkResponse {
    pub action: BrokerRelinkAction,
    pub provider_account_id: String,
    pub local_account_id: Option<String>,
    pub reconciliation: Option<BrokerAccountReconcileSummary>,
}

/// Request to resolve an ambiguous broker-relink `DRAFT` activity.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAmbiguousRelinkActivityRequest {
    pub activity_id: String,
    pub resolution: AmbiguousRelinkActivityResolution,
}

/// Finds ranked local Wealthfolio account candidates for a newly discovered broker account.
///
/// Accounts already bound to `broker_account.id` and `LegacyPartner` accounts are excluded.
/// Cross-currency accounts are never matched to prevent colliding multi-currency sub-accounts.
pub fn find_relink_candidates(
    broker_account: &BrokerAccount,
    resolved_platform_id: Option<&str>,
    resolved_currency: &str,
    local_accounts: &[Account],
    platforms: &[Platform],
    active_provider_account_ids: &HashSet<String>,
) -> Vec<BrokerRelinkCandidate> {
    let Some(provider_account_id) = broker_account
        .id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Vec::new();
    };

    let broker_currency = resolved_currency.trim().to_ascii_uppercase();
    if broker_currency.is_empty() {
        return Vec::new();
    }

    let broker_inst_account_id = broker_account
        .institution_account_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let broker_account_type = broker_account.get_account_type();
    let broker_raw_type = broker_account
        .raw_type
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let broker_institution_labels =
        broker_institution_labels(broker_account, resolved_platform_id, platforms);
    let platform_map: HashMap<&str, &Platform> = platforms
        .iter()
        .map(|platform| (platform.id.as_str(), platform))
        .collect();

    let mut candidates = Vec::new();

    for local in local_accounts {
        // Already bound to this exact broker account.
        if local.provider_account_id.as_deref().map(str::trim) == Some(provider_account_id) {
            continue;
        }
        // Never relink personal broker accounts onto legacy v1 partner accounts.
        if local.ownership_kind() == AccountOwnershipKind::LegacyPartner {
            continue;
        }
        // Require currency match across all tiers so CAD/USD sub-accounts never collide.
        if !local.currency.trim().eq_ignore_ascii_case(&broker_currency) {
            continue;
        }

        let is_currently_connected = local
            .provider_account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .is_some_and(|bound_id| active_provider_account_ids.contains(bound_id));

        let local_inst_account_id = local.institution_account_id();

        // Tier 1: exact stable institution_account_id match.
        if let (Some(broker_iid), Some(local_iid)) =
            (broker_inst_account_id, local_inst_account_id.as_deref())
        {
            if broker_iid == local_iid {
                candidates.push(build_candidate(
                    local,
                    is_currently_connected,
                    BrokerRelinkMatchConfidence::High,
                    BrokerRelinkMatchReason::InstitutionAccountId,
                ));
                continue;
            }
        }

        // Tiers 2 and 3 only consider accounts that are NOT actively live-connected elsewhere,
        // preventing false positives when a user opens a second account at the same broker.
        if is_currently_connected {
            continue;
        }

        let same_inst = same_institution(
            local,
            resolved_platform_id,
            &broker_institution_labels,
            &platform_map,
        );
        if !same_inst {
            continue;
        }

        // Tier 2: same institution + matching account number (full or masked suffix).
        if account_numbers_match(
            broker_account.account_number.as_deref(),
            local.account_number.as_deref(),
        ) {
            candidates.push(build_candidate(
                local,
                false,
                BrokerRelinkMatchConfidence::Medium,
                BrokerRelinkMatchReason::InstitutionAndNumber,
            ));
            continue;
        }

        // Tier 3: previously broker-linked orphaned/detached account at same institution + type.
        let previously_broker_linked = local
            .provider
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty())
            || local
                .provider_account_id
                .as_deref()
                .map(str::trim)
                .is_some_and(|value| !value.is_empty());

        if previously_broker_linked
            && local
                .account_type
                .trim()
                .eq_ignore_ascii_case(&broker_account_type)
            && raw_types_compatible(broker_raw_type, extract_account_raw_type(local).as_deref())
        {
            candidates.push(build_candidate(
                local,
                false,
                BrokerRelinkMatchConfidence::Low,
                BrokerRelinkMatchReason::DisconnectedInstitutionAndType,
            ));
        }
    }

    // Rank highest confidence first, preferring non-connected active accounts with deterministic name tie-break.
    candidates.sort_by(|a, b| {
        b.confidence
            .cmp(&a.confidence)
            .then_with(|| a.is_currently_connected.cmp(&b.is_currently_connected))
            .then_with(|| a.is_archived.cmp(&b.is_archived))
            .then_with(|| {
                a.local_account_name
                    .to_ascii_lowercase()
                    .cmp(&b.local_account_name.to_ascii_lowercase())
            })
            .then_with(|| a.local_account_id.cmp(&b.local_account_id))
    });

    candidates
}

/// Selects an unambiguous recommended account ID when there is a single clear best match
/// that is not currently connected to another live broker feed.
pub fn recommended_candidate_id(candidates: &[BrokerRelinkCandidate]) -> Option<String> {
    let high_free: Vec<&BrokerRelinkCandidate> = candidates
        .iter()
        .filter(|c| c.confidence == BrokerRelinkMatchConfidence::High && !c.is_currently_connected)
        .collect();
    if high_free.len() == 1 {
        return Some(high_free[0].local_account_id.clone());
    }
    if !high_free.is_empty()
        || candidates
            .iter()
            .any(|c| c.confidence == BrokerRelinkMatchConfidence::High)
    {
        return None;
    }

    let medium_free: Vec<&BrokerRelinkCandidate> = candidates
        .iter()
        .filter(|c| {
            c.confidence == BrokerRelinkMatchConfidence::Medium && !c.is_currently_connected
        })
        .collect();
    if medium_free.len() == 1 {
        return Some(medium_free[0].local_account_id.clone());
    }

    None
}

/// Builds a `PendingBrokerRelink` record from a broker account and its matched local candidates.
pub fn build_pending_broker_relink(
    broker_account: &BrokerAccount,
    provider_account_id: String,
    resolved_platform_id: Option<String>,
    resolved_currency: String,
    candidates: Vec<BrokerRelinkCandidate>,
) -> PendingBrokerRelink {
    let recommended_account_id = recommended_candidate_id(&candidates);
    PendingBrokerRelink {
        provider_account_id,
        institution_account_id: broker_account
            .institution_account_id
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        brokerage_authorization: broker_account
            .brokerage_authorization
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        name: broker_account.display_name(),
        account_type: broker_account.get_account_type(),
        raw_type: broker_account
            .raw_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        currency: resolved_currency,
        institution_name: broker_institution_display_name(broker_account),
        platform_id: resolved_platform_id,
        account_number: broker_account
            .account_number
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        is_paper: broker_account.is_paper,
        candidates,
        recommended_account_id,
    }
}

fn build_candidate(
    local: &Account,
    is_currently_connected: bool,
    confidence: BrokerRelinkMatchConfidence,
    reason: BrokerRelinkMatchReason,
) -> BrokerRelinkCandidate {
    BrokerRelinkCandidate {
        local_account_id: local.id.clone(),
        local_account_name: local.name.clone(),
        account_type: local.account_type.clone(),
        currency: local.currency.clone(),
        tracking_mode: local.tracking_mode,
        platform_id: local.platform_id.clone(),
        account_number: local.account_number.clone(),
        is_archived: local.is_archived,
        is_currently_connected,
        previous_provider_account_id: local.provider_account_id.clone(),
        confidence,
        reason,
    }
}

fn broker_institution_display_name(broker_account: &BrokerAccount) -> Option<String> {
    if let Some(name) = broker_account
        .institution_name
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(name.to_string());
    }
    let meta = broker_account.meta.as_ref()?;
    for key in ["institution_name", "institutionName", "brokerage_name"] {
        if let Some(name) = meta
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(name.to_string());
        }
    }
    None
}

fn broker_institution_labels(
    broker_account: &BrokerAccount,
    resolved_platform_id: Option<&str>,
    platforms: &[Platform],
) -> HashSet<String> {
    let mut labels = HashSet::new();
    if let Some(pid) = resolved_platform_id {
        if let Some(norm) = normalize_institution_label(pid) {
            labels.insert(norm);
        }
        if let Some(platform) = platforms.iter().find(|p| p.id.eq_ignore_ascii_case(pid)) {
            if let Some(name) = platform
                .name
                .as_deref()
                .and_then(normalize_institution_label)
            {
                labels.insert(name);
            }
        }
    }
    if let Some(name) = broker_account
        .institution_name
        .as_deref()
        .and_then(normalize_institution_label)
    {
        labels.insert(name);
    }
    if let Some(meta) = broker_account.meta.as_ref() {
        for key in [
            "institution_name",
            "institutionName",
            "brokerage_name",
            "brokerageName",
        ] {
            if let Some(name) = meta
                .get(key)
                .and_then(serde_json::Value::as_str)
                .and_then(normalize_institution_label)
            {
                labels.insert(name);
            }
        }
    }
    labels
}

fn same_institution(
    local: &Account,
    resolved_platform_id: Option<&str>,
    broker_labels: &HashSet<String>,
    platform_map: &HashMap<&str, &Platform>,
) -> bool {
    if let (Some(local_pid), Some(broker_pid)) =
        (local.platform_id.as_deref(), resolved_platform_id)
    {
        if local_pid.trim().eq_ignore_ascii_case(broker_pid.trim()) {
            return true;
        }
    }

    if broker_labels.is_empty() {
        return false;
    }

    if let Some(local_pid) = local.platform_id.as_deref() {
        if let Some(norm) = normalize_institution_label(local_pid) {
            if broker_labels.contains(&norm) {
                return true;
            }
        }
        if let Some(platform) = platform_map.get(local_pid) {
            if let Some(name) = platform
                .name
                .as_deref()
                .and_then(normalize_institution_label)
            {
                if broker_labels.contains(&name) {
                    return true;
                }
            }
        }
    }

    if let Some(meta_raw) = local.meta.as_deref() {
        if let Ok(meta) = serde_json::from_str::<serde_json::Value>(meta_raw) {
            for key in ["institution_name", "institutionName", "brokerage_name"] {
                if let Some(name) = meta
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .and_then(normalize_institution_label)
                {
                    if broker_labels.contains(&name) {
                        return true;
                    }
                }
            }
        }
    }

    false
}

fn normalize_institution_label(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut last_underscore = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn extract_account_raw_type(account: &Account) -> Option<String> {
    let meta: serde_json::Value = serde_json::from_str(account.meta.as_deref()?.trim()).ok()?;
    for key in [RAW_TYPE_META_KEY, "broker_raw_type"] {
        if let Some(value) = meta
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            return Some(value.to_string());
        }
    }
    None
}

fn raw_types_compatible(broker_raw_type: Option<&str>, local_raw_type: Option<&str>) -> bool {
    match (broker_raw_type, local_raw_type) {
        (Some(a), Some(b)) => normalize_institution_label(a) == normalize_institution_label(b),
        _ => true,
    }
}

/// Matches full or masked brokerage account numbers.
///
/// Two full unmasked numbers must match completely (preventing coincidental last-4 collisions).
/// When at least one side is masked (contains `*`, `X`/`x`, `•`, `·`) or is a 4-char suffix,
/// its trailing unmasked suffix of >= 4 alphanumeric chars must match the other number's suffix.
pub fn account_numbers_match(broker_num: Option<&str>, local_num: Option<&str>) -> bool {
    let (Some(raw_a), Some(raw_b)) = (
        broker_num.map(str::trim).filter(|s| !s.is_empty()),
        local_num.map(str::trim).filter(|s| !s.is_empty()),
    ) else {
        return false;
    };

    let (norm_a, masked_a) = normalize_account_number(raw_a);
    let (norm_b, masked_b) = normalize_account_number(raw_b);
    if norm_a.len() < 4 || norm_b.len() < 4 {
        return false;
    }

    if norm_a == norm_b {
        return true;
    }

    let suffix_a = masked_suffix(&norm_a, masked_a);
    let suffix_b = masked_suffix(&norm_b, masked_b);

    match (suffix_a, suffix_b) {
        (Some(s), None) => norm_b.ends_with(s),
        (None, Some(s)) => norm_a.ends_with(s),
        (Some(sa), Some(sb)) => sa == sb || sa.ends_with(sb) || sb.ends_with(sa),
        (None, None) => false,
    }
}

fn normalize_account_number(raw: &str) -> (String, bool) {
    let has_mask_char = raw
        .chars()
        .any(|c| matches!(c, '*' | '•' | '·' | 'x' | 'X'));
    let alnum: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (alnum, has_mask_char)
}

fn masked_suffix(norm: &str, has_mask_char: bool) -> Option<&str> {
    if has_mask_char {
        let trimmed = norm.trim_start_matches('X');
        if trimmed.len() >= 4 {
            return Some(trimmed);
        }
        return None;
    }
    if norm.len() == 4 {
        return Some(norm);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use wealthfolio_core::accounts::INSTITUTION_ACCOUNT_ID_META_KEY;

    fn platform(id: &str, name: &str) -> Platform {
        Platform {
            id: id.to_string(),
            name: Some(name.to_string()),
            url: format!("https://{id}.example.com"),
            external_id: None,
            kind: "BROKERAGE".to_string(),
            website_url: None,
            logo_url: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn local_account(
        id: &str,
        name: &str,
        account_type: &str,
        currency: &str,
        platform_id: Option<&str>,
        account_number: Option<&str>,
        provider: Option<&str>,
        provider_account_id: Option<&str>,
        meta: Option<serde_json::Value>,
    ) -> Account {
        Account {
            id: id.to_string(),
            name: name.to_string(),
            account_type: account_type.to_string(),
            currency: currency.to_string(),
            platform_id: platform_id.map(str::to_string),
            account_number: account_number.map(str::to_string),
            provider: provider.map(str::to_string),
            provider_account_id: provider_account_id.map(str::to_string),
            meta: meta.map(|v| v.to_string()),
            tracking_mode: TrackingMode::Transactions,
            ..Account::default()
        }
    }

    fn broker_acc(
        id: &str,
        inst_acc_id: Option<&str>,
        inst_name: &str,
        account_type: &str,
        raw_type: Option<&str>,
        currency: &str,
        number: Option<&str>,
    ) -> BrokerAccount {
        BrokerAccount {
            id: Some(id.to_string()),
            institution_account_id: inst_acc_id.map(str::to_string),
            name: Some("Broker Account".to_string()),
            institution_name: Some(inst_name.to_string()),
            account_type: Some(account_type.to_string()),
            raw_type: raw_type.map(str::to_string),
            currency: Some(currency.to_string()),
            account_number: number.map(str::to_string),
            sync_enabled: true,
            ..BrokerAccount::default()
        }
    }

    #[test]
    fn tier1_institution_account_id_matches_detached_and_archived_and_flags_live_conflicts() {
        let platforms = vec![platform("QUESTRADE", "Questrade")];
        let mut archived = local_account(
            "acc-archived",
            "Old TFSA",
            "SECURITIES",
            "CAD",
            Some("QUESTRADE"),
            None,
            Some("SNAPTRADE"),
            None,
            Some(serde_json::json!({ INSTITUTION_ACCOUNT_ID_META_KEY: "qt-inst-42" })),
        );
        archived.is_archived = true;

        let incoming = broker_acc(
            "st-new-1",
            Some("qt-inst-42"),
            "Questrade",
            "SECURITIES",
            Some("TFSA"),
            "CAD",
            None,
        );
        let active = HashSet::from(["st-new-1".to_string()]);
        let candidates = find_relink_candidates(
            &incoming,
            Some("QUESTRADE"),
            "CAD",
            &[archived],
            &platforms,
            &active,
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].local_account_id, "acc-archived");
        assert_eq!(candidates[0].confidence, BrokerRelinkMatchConfidence::High);
        assert_eq!(
            candidates[0].reason,
            BrokerRelinkMatchReason::InstitutionAccountId
        );
        assert!(candidates[0].is_archived);
        assert!(!candidates[0].is_currently_connected);
        assert_eq!(
            recommended_candidate_id(&candidates).as_deref(),
            Some("acc-archived")
        );

        // When the local account is still actively bound to another live broker feed,
        // flag is_currently_connected = true and withhold automatic recommendation.
        let live_bound = local_account(
            "acc-live",
            "Live TFSA",
            "SECURITIES",
            "CAD",
            Some("QUESTRADE"),
            None,
            Some("SNAPTRADE"),
            Some("st-other-live"),
            Some(serde_json::json!({ INSTITUTION_ACCOUNT_ID_META_KEY: "qt-inst-42" })),
        );
        let active_with_other =
            HashSet::from(["st-new-1".to_string(), "st-other-live".to_string()]);
        let conflict_candidates = find_relink_candidates(
            &incoming,
            Some("QUESTRADE"),
            "CAD",
            &[live_bound],
            &platforms,
            &active_with_other,
        );
        assert_eq!(conflict_candidates.len(), 1);
        assert!(conflict_candidates[0].is_currently_connected);
        assert_eq!(recommended_candidate_id(&conflict_candidates), None);
    }

    #[test]
    fn tier2_matches_masked_and_full_numbers_but_rejects_unmasked_last4_coincidence() {
        assert!(account_numbers_match(Some("****4567"), Some("51234567")));
        assert!(account_numbers_match(Some("XXXX4567"), Some("5123-4567")));
        assert!(account_numbers_match(Some("51234567"), Some("4567")));
        assert!(!account_numbers_match(Some("51234567"), Some("99994567")));
        assert!(!account_numbers_match(Some("123"), Some("123")));

        let platforms = vec![platform("QUESTRADE", "Questrade")];
        let manual_csv = local_account(
            "acc-csv",
            "Questrade CSV",
            "SECURITIES",
            "CAD",
            Some("QUESTRADE"),
            Some("51234567"),
            None,
            None,
            None,
        );
        let incoming = broker_acc(
            "st-new-2",
            None,
            "Questrade",
            "SECURITIES",
            Some("TFSA"),
            "CAD",
            Some("****4567"),
        );
        let candidates = find_relink_candidates(
            &incoming,
            Some("QUESTRADE"),
            "CAD",
            &[manual_csv],
            &platforms,
            &HashSet::from(["st-new-2".to_string()]),
        );
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            candidates[0].confidence,
            BrokerRelinkMatchConfidence::Medium
        );
        assert_eq!(
            candidates[0].reason,
            BrokerRelinkMatchReason::InstitutionAndNumber
        );
        assert_eq!(
            recommended_candidate_id(&candidates).as_deref(),
            Some("acc-csv")
        );
    }

    #[test]
    fn tier3_catches_emergency_disconnect_orphan_without_false_positive_on_second_new_tfsa() {
        let platforms = vec![platform("QUESTRADE", "Questrade")];
        let existing_tfsa = local_account(
            "acc-tfsa-1",
            "My TFSA",
            "SECURITIES",
            "CAD",
            Some("QUESTRADE"),
            None,
            Some("SNAPTRADE"),
            Some("st-old-1"),
            Some(serde_json::json!({ "raw_type": "TFSA" })),
        );
        let incoming_tfsa = broker_acc(
            "st-new-1",
            None,
            "Questrade",
            "SECURITIES",
            Some("TFSA"),
            "CAD",
            None,
        );

        // Case A: Emergency Disconnect / Delete+Reconnect -> "st-old-1" is NOT in live feed.
        let orphan_candidates = find_relink_candidates(
            &incoming_tfsa,
            Some("QUESTRADE"),
            "CAD",
            std::slice::from_ref(&existing_tfsa),
            &platforms,
            &HashSet::from(["st-new-1".to_string()]),
        );
        assert_eq!(orphan_candidates.len(), 1);
        assert_eq!(
            orphan_candidates[0].confidence,
            BrokerRelinkMatchConfidence::Low
        );
        assert_eq!(
            orphan_candidates[0].reason,
            BrokerRelinkMatchReason::DisconnectedInstitutionAndType
        );
        // Low confidence never auto-recommends.
        assert_eq!(recommended_candidate_id(&orphan_candidates), None);

        // Case B: User opens a second brand-new TFSA while "st-old-1" is still live (even if sync_enabled=false).
        let second_tfsa_candidates = find_relink_candidates(
            &incoming_tfsa,
            Some("QUESTRADE"),
            "CAD",
            std::slice::from_ref(&existing_tfsa),
            &platforms,
            &HashSet::from(["st-old-1".to_string(), "st-new-1".to_string()]),
        );
        assert!(second_tfsa_candidates.is_empty());

        // Case C: Orphaned TFSA does NOT falsely match a newly discovered RRSP.
        let incoming_rrsp = broker_acc(
            "st-new-rrsp",
            None,
            "Questrade",
            "SECURITIES",
            Some("RRSP"),
            "CAD",
            None,
        );
        let rrsp_candidates = find_relink_candidates(
            &incoming_rrsp,
            Some("QUESTRADE"),
            "CAD",
            &[existing_tfsa],
            &platforms,
            &HashSet::from(["st-new-rrsp".to_string()]),
        );
        assert!(rrsp_candidates.is_empty());
    }

    #[test]
    fn excludes_legacy_partner_and_cross_currency_accounts_across_all_tiers() {
        let platforms = vec![platform("QUESTRADE", "Questrade")];
        let legacy_partner = local_account(
            "acc-partner",
            "Partner TFSA",
            "SECURITIES",
            "CAD",
            Some("QUESTRADE"),
            Some("51234567"),
            Some("SNAPTRADE"),
            None,
            Some(serde_json::json!({
                INSTITUTION_ACCOUNT_ID_META_KEY: "qt-inst-99",
                "owner": { "is_own_account": false }
            })),
        );
        let usd_subaccount = local_account(
            "acc-usd",
            "Questrade USD",
            "SECURITIES",
            "USD",
            Some("QUESTRADE"),
            Some("51234567"),
            Some("SNAPTRADE"),
            None,
            Some(serde_json::json!({ INSTITUTION_ACCOUNT_ID_META_KEY: "qt-inst-99" })),
        );

        let incoming_cad = broker_acc(
            "st-cad-1",
            Some("qt-inst-99"),
            "Questrade",
            "SECURITIES",
            Some("TFSA"),
            "CAD",
            Some("51234567"),
        );
        let candidates = find_relink_candidates(
            &incoming_cad,
            Some("QUESTRADE"),
            "CAD",
            &[legacy_partner, usd_subaccount],
            &platforms,
            &HashSet::from(["st-cad-1".to_string()]),
        );
        assert!(candidates.is_empty());
    }
}
