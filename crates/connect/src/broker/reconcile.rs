//! Deterministic 5-tier 1-to-1 transaction reconciliation.
//!
//! Shared between read-only relink previews and live broker activity sync so
//! both paths always agree on how incoming broker records match local history.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate};
use rust_decimal::Decimal;
use wealthfolio_core::activities::{
    Activity, ActivityStatus, ActivityUpsert, RELINK_CANDIDATE_ACTIVITY_ID_META_KEY,
    RELINK_MATCH_REASON_META_KEY,
};

/// Maximum calendar-day difference allowed when pairing a reconnected broker
/// activity by external reference or staging a shifted-date ambiguous duplicate.
pub const MAX_RECONCILE_DATE_SHIFT_DAYS: i64 = 3;

pub const REASON_EXTERNAL_REFERENCE_CHANGED_DETAILS: &str = "external_reference_changed_details";
pub const REASON_SHIFTED_DATE_OR_FEE: &str = "shifted_date_or_fee";

/// Normalized view of an incoming broker activity for reconciliation.
#[derive(Debug, Clone)]
pub struct ReconcileIncomingActivity {
    pub id: String,
    pub account_id: String,
    pub asset_id: Option<String>,
    pub activity_type: String,
    pub activity_date_str: String,
    pub activity_date: Option<NaiveDate>,
    pub quantity: Option<Decimal>,
    pub unit_price: Option<Decimal>,
    pub amount: Option<Decimal>,
    pub fee: Option<Decimal>,
    pub currency: String,
    pub source_system: Option<String>,
    pub source_record_id: Option<String>,
    pub idempotency_key: Option<String>,
    pub external_reference_id: Option<String>,
}

impl ReconcileIncomingActivity {
    pub fn from_upsert(upsert: &ActivityUpsert) -> Self {
        Self {
            id: upsert.id.clone(),
            account_id: upsert.account_id.clone(),
            asset_id: upsert.asset_id.clone(),
            activity_type: upsert.activity_type.clone(),
            activity_date_str: upsert.activity_date.clone(),
            activity_date: parse_activity_date(&upsert.activity_date),
            quantity: upsert.quantity,
            unit_price: upsert.unit_price,
            amount: upsert.amount,
            fee: upsert.fee,
            currency: upsert.currency.clone(),
            source_system: upsert.source_system.clone(),
            source_record_id: upsert.source_record_id.clone(),
            idempotency_key: upsert.idempotency_key.clone(),
            external_reference_id: extract_external_reference_from_str(upsert.metadata.as_deref()),
        }
    }
}

/// Reconciliation outcome for a single incoming broker activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconcileDecision {
    /// Tier 1: matched an existing non-draft activity by `id` or `(source_system, source_record_id)`.
    KnownSourceId {
        existing_activity_id: String,
        existing_is_user_modified: bool,
    },
    /// Tier 1 (special guard): matched an already-staged `DRAFT` relink duplicate.
    /// Must NOT be overwritten by `bulk_upsert` so its `relink_candidate_activity_id`
    /// metadata stays intact until the user resolves it.
    KeepExistingRelinkDraft { existing_activity_id: String },
    /// Matched a previously `VOID`ed activity (by ID, source identity, or external reference).
    /// Must NOT be resurrected as a new `POSTED` activity.
    KeepExistingVoid { existing_activity_id: String },
    /// Tier 2: matched an existing local activity by stable `external_reference_id` +
    /// compatible type/asset/currency/date/economics (or sole match on a user-edited row).
    ReassociateExternalReference {
        existing_activity_id: String,
        existing_is_user_modified: bool,
    },
    /// Tier 3: matched an existing local activity by exact normalized financial fingerprint.
    ReassociateExactFingerprint {
        existing_activity_id: String,
        existing_is_user_modified: bool,
    },
    /// Tier 4: potential duplicate with differing details or shifted date; stage as `DRAFT`.
    AmbiguousDuplicate {
        candidate_activity_id: String,
        reason: &'static str,
    },
    /// Tier 5: genuinely new activity to import normally.
    New,
}

/// Aggregate counts produced by [`reconcile_activities`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconciliationCounts {
    pub matched_existing: usize,
    pub reassociated_existing: usize,
    pub new_activities: usize,
    pub ambiguous_duplicates: usize,
    pub preserved_user_edits: usize,
    pub retained_older_history: usize,
}

/// Full deterministic plan for a batch of incoming broker activities.
#[derive(Debug, Clone)]
pub struct ReconciliationPlan {
    /// Decision per incoming activity, in the exact order of `incoming`.
    pub decisions: Vec<ReconcileDecision>,
    pub counts: ReconciliationCounts,
}

/// Runs deterministic 5-tier 1-to-1 reconciliation of `incoming` broker activities
/// against `existing` local activities in the same account.
pub fn reconcile_activities(
    existing: &[Activity],
    incoming: &[ReconcileIncomingActivity],
) -> ReconciliationPlan {
    let existing_ext_refs: Vec<Option<String>> = existing
        .iter()
        .map(extract_external_reference_from_activity)
        .collect();
    let existing_is_relink_draft: Vec<bool> = existing
        .iter()
        .map(is_staged_relink_draft_activity)
        .collect();

    let mut all_by_id: HashMap<&str, usize> = HashMap::new();
    let mut all_by_source: HashMap<(String, String), usize> = HashMap::new();
    let mut void_indices: Vec<usize> = Vec::new();
    let mut eligible_indices: Vec<usize> = Vec::new();

    for (idx, act) in existing.iter().enumerate() {
        all_by_id.insert(act.id.as_str(), idx);
        if let (Some(src_sys), Some(src_rec)) = (
            normalize_source_system(act.source_system.as_deref()),
            normalize_non_empty(act.source_record_id.as_deref()),
        ) {
            all_by_source.insert((src_sys, src_rec.to_string()), idx);
        }
        if act.status == ActivityStatus::Void {
            void_indices.push(idx);
            continue;
        }
        // Keep staged relink drafts excluded from Tiers 2-4, while allowing normal
        // non-relink drafts (e.g. incomplete-cash broker drafts) to reassociate cleanly.
        if !existing_is_relink_draft[idx] {
            eligible_indices.push(idx);
        }
    }
    // Deterministic candidate ordering by existing activity ID.
    void_indices.sort_by(|&a, &b| existing[a].id.cmp(&existing[b].id));
    eligible_indices.sort_by(|&a, &b| existing[a].id.cmp(&existing[b].id));

    let mut consumed_existing: HashSet<usize> = HashSet::new();
    let mut decisions: Vec<Option<ReconcileDecision>> = vec![None; incoming.len()];

    // ── Pass 1: Tier 1 (KnownSourceId / staged relink draft / VOID guard) ────
    for (inc_idx, inc) in incoming.iter().enumerate() {
        let matched_idx = all_by_id.get(inc.id.as_str()).copied().or_else(|| {
            let src_sys = normalize_source_system(inc.source_system.as_deref())?;
            let src_rec = normalize_non_empty(inc.source_record_id.as_deref())?;
            all_by_source.get(&(src_sys, src_rec.to_string())).copied()
        });

        if let Some(ex_idx) = matched_idx {
            if !consumed_existing.insert(ex_idx) {
                continue;
            }
            let ex = &existing[ex_idx];
            if ex.status == ActivityStatus::Void {
                decisions[inc_idx] = Some(ReconcileDecision::KeepExistingVoid {
                    existing_activity_id: ex.id.clone(),
                });
            } else if existing_is_relink_draft[ex_idx] {
                decisions[inc_idx] = Some(ReconcileDecision::KeepExistingRelinkDraft {
                    existing_activity_id: ex.id.clone(),
                });
            } else {
                decisions[inc_idx] = Some(ReconcileDecision::KnownSourceId {
                    existing_activity_id: ex.id.clone(),
                    existing_is_user_modified: ex.is_user_modified,
                });
            }
        }
    }

    // Also guard against resurrecting VOIDed broker rows that return under a new
    // provider ID with the same `external_reference_id`.
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        let Some(inc_ext) = normalize_non_empty(inc.external_reference_id.as_deref()) else {
            continue;
        };
        let Some(inc_date) = inc.activity_date else {
            continue;
        };
        let matched_void = void_indices.iter().copied().find(|&ex_idx| {
            !consumed_existing.contains(&ex_idx)
                && existing_ext_refs[ex_idx].as_deref() == Some(inc_ext)
                && compatible_identity(&existing[ex_idx], inc)
                && within_date_shift(
                    existing[ex_idx].activity_date.date_naive(),
                    inc_date,
                    MAX_RECONCILE_DATE_SHIFT_DAYS,
                )
        });
        if let Some(ex_idx) = matched_void {
            consumed_existing.insert(ex_idx);
            decisions[inc_idx] = Some(ReconcileDecision::KeepExistingVoid {
                existing_activity_id: existing[ex_idx].id.clone(),
            });
        }
    }

    // ── Pass 2: Tier 2 (ExternalReference) ───────────────────────────────────
    // Sub-pass 2a: exact economics match with matching external_reference_id.
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        let Some(inc_ext) = normalize_non_empty(inc.external_reference_id.as_deref()) else {
            continue;
        };
        let Some(inc_date) = inc.activity_date else {
            continue;
        };

        let best = eligible_indices
            .iter()
            .copied()
            .filter(|&ex_idx| !consumed_existing.contains(&ex_idx))
            .filter(|&ex_idx| {
                existing_ext_refs[ex_idx].as_deref() == Some(inc_ext)
                    && compatible_identity(&existing[ex_idx], inc)
                    && within_date_shift(
                        existing[ex_idx].activity_date.date_naive(),
                        inc_date,
                        MAX_RECONCILE_DATE_SHIFT_DAYS,
                    )
                    && economics_equal(&existing[ex_idx], inc)
            })
            .min_by_key(|&ex_idx| {
                (
                    (existing[ex_idx].activity_date.date_naive() - inc_date)
                        .num_days()
                        .abs(),
                    existing[ex_idx].id.as_str(),
                )
            });

        if let Some(ex_idx) = best {
            consumed_existing.insert(ex_idx);
            let ex = &existing[ex_idx];
            decisions[inc_idx] = Some(ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: ex.id.clone(),
                existing_is_user_modified: ex.is_user_modified,
            });
        }
    }

    // Count remaining unmatched incoming rows AFTER Sub-pass 2a so a 2-leg partial fill
    // whose first leg matched cleanly in 2a still allows a sole remaining user-edited leg
    // to pair cleanly in 2b.
    let mut incoming_ext_group_counts: HashMap<(String, String, Option<String>, String), usize> =
        HashMap::new();
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        if let Some(ext) = normalize_non_empty(inc.external_reference_id.as_deref()) {
            let key = (
                ext.to_string(),
                inc.activity_type.to_ascii_uppercase(),
                inc.asset_id.clone(),
                inc.currency.trim().to_ascii_uppercase(),
            );
            *incoming_ext_group_counts.entry(key).or_insert(0) += 1;
        }
    }

    // Sub-pass 2b: sole match on a user-modified local row sharing external_reference_id
    // (user edited amount/qty/fee locally, so economics no longer match raw broker payload).
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        let Some(inc_ext) = normalize_non_empty(inc.external_reference_id.as_deref()) else {
            continue;
        };
        let Some(inc_date) = inc.activity_date else {
            continue;
        };
        let group_key = (
            inc_ext.to_string(),
            inc.activity_type.to_ascii_uppercase(),
            inc.asset_id.clone(),
            inc.currency.trim().to_ascii_uppercase(),
        );
        if incoming_ext_group_counts
            .get(&group_key)
            .copied()
            .unwrap_or(0)
            != 1
        {
            continue;
        }

        let candidates: Vec<usize> = eligible_indices
            .iter()
            .copied()
            .filter(|&ex_idx| !consumed_existing.contains(&ex_idx))
            .filter(|&ex_idx| {
                existing_ext_refs[ex_idx].as_deref() == Some(inc_ext)
                    && compatible_identity(&existing[ex_idx], inc)
                    && within_date_shift(
                        existing[ex_idx].activity_date.date_naive(),
                        inc_date,
                        MAX_RECONCILE_DATE_SHIFT_DAYS,
                    )
            })
            .collect();

        if candidates.len() == 1 && existing[candidates[0]].is_user_modified {
            let ex_idx = candidates[0];
            consumed_existing.insert(ex_idx);
            decisions[inc_idx] = Some(ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: existing[ex_idx].id.clone(),
                existing_is_user_modified: true,
            });
        }
    }

    // ── Pass 3: Tier 3 (ExactFingerprint) ────────────────────────────────────
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        let Some(inc_date) = inc.activity_date else {
            continue;
        };
        let inc_ext = normalize_non_empty(inc.external_reference_id.as_deref());

        let matched = eligible_indices.iter().copied().find(|&ex_idx| {
            !consumed_existing.contains(&ex_idx)
                && !conflicting_external_references(existing_ext_refs[ex_idx].as_deref(), inc_ext)
                && existing[ex_idx].activity_date.date_naive() == inc_date
                && compatible_identity(&existing[ex_idx], inc)
                && economics_equal(&existing[ex_idx], inc)
        });

        if let Some(ex_idx) = matched {
            consumed_existing.insert(ex_idx);
            let ex = &existing[ex_idx];
            decisions[inc_idx] = Some(ReconcileDecision::ReassociateExactFingerprint {
                existing_activity_id: ex.id.clone(),
                existing_is_user_modified: ex.is_user_modified,
            });
        }
    }

    // ── Pass 4: Tier 4 (AmbiguousDuplicate) ──────────────────────────────────
    for (inc_idx, inc) in incoming.iter().enumerate() {
        if decisions[inc_idx].is_some() {
            continue;
        }
        let Some(inc_date) = inc.activity_date else {
            continue;
        };
        let inc_ext = normalize_non_empty(inc.external_reference_id.as_deref());

        // Case 4a: same external_reference_id + type + asset + currency within ±3 days,
        // but differing economics or multi-row tie.
        if let Some(ext) = inc_ext {
            let best = eligible_indices
                .iter()
                .copied()
                .filter(|&ex_idx| !consumed_existing.contains(&ex_idx))
                .filter(|&ex_idx| {
                    existing_ext_refs[ex_idx].as_deref() == Some(ext)
                        && compatible_identity(&existing[ex_idx], inc)
                        && within_date_shift(
                            existing[ex_idx].activity_date.date_naive(),
                            inc_date,
                            MAX_RECONCILE_DATE_SHIFT_DAYS,
                        )
                })
                .min_by_key(|&ex_idx| {
                    (
                        (existing[ex_idx].activity_date.date_naive() - inc_date)
                            .num_days()
                            .abs(),
                        existing[ex_idx].id.as_str(),
                    )
                });

            if let Some(ex_idx) = best {
                consumed_existing.insert(ex_idx);
                decisions[inc_idx] = Some(ReconcileDecision::AmbiguousDuplicate {
                    candidate_activity_id: existing[ex_idx].id.clone(),
                    reason: REASON_EXTERNAL_REFERENCE_CHANGED_DETAILS,
                });
                continue;
            }
        }

        // Case 4b: shifted date (±1..=3 days) or changed fee with identical core economics
        // and no conflicting external references.
        if has_non_zero_core_economics(inc) {
            let best = eligible_indices
                .iter()
                .copied()
                .filter(|&ex_idx| !consumed_existing.contains(&ex_idx))
                .filter(|&ex_idx| {
                    !conflicting_external_references(existing_ext_refs[ex_idx].as_deref(), inc_ext)
                        && compatible_identity(&existing[ex_idx], inc)
                        && within_date_shift(
                            existing[ex_idx].activity_date.date_naive(),
                            inc_date,
                            MAX_RECONCILE_DATE_SHIFT_DAYS,
                        )
                        && core_economics_match(&existing[ex_idx], inc)
                })
                .min_by_key(|&ex_idx| {
                    (
                        (existing[ex_idx].activity_date.date_naive() - inc_date)
                            .num_days()
                            .abs(),
                        existing[ex_idx].id.as_str(),
                    )
                });

            if let Some(ex_idx) = best {
                consumed_existing.insert(ex_idx);
                decisions[inc_idx] = Some(ReconcileDecision::AmbiguousDuplicate {
                    candidate_activity_id: existing[ex_idx].id.clone(),
                    reason: REASON_SHIFTED_DATE_OR_FEE,
                });
            }
        }
    }

    // ── Pass 5: Tier 5 (New) + Summary Counts ────────────────────────────────
    let mut counts = ReconciliationCounts::default();
    let final_decisions: Vec<ReconcileDecision> = decisions
        .into_iter()
        .map(|decision| {
            let decision = decision.unwrap_or(ReconcileDecision::New);
            match &decision {
                ReconcileDecision::KnownSourceId {
                    existing_is_user_modified,
                    ..
                } => {
                    counts.matched_existing += 1;
                    if *existing_is_user_modified {
                        counts.preserved_user_edits += 1;
                    }
                }
                ReconcileDecision::ReassociateExternalReference {
                    existing_is_user_modified,
                    ..
                }
                | ReconcileDecision::ReassociateExactFingerprint {
                    existing_is_user_modified,
                    ..
                } => {
                    counts.matched_existing += 1;
                    counts.reassociated_existing += 1;
                    if *existing_is_user_modified {
                        counts.preserved_user_edits += 1;
                    }
                }
                ReconcileDecision::KeepExistingVoid { .. } => {
                    counts.matched_existing += 1;
                }
                ReconcileDecision::KeepExistingRelinkDraft { .. }
                | ReconcileDecision::AmbiguousDuplicate { .. } => {
                    counts.ambiguous_duplicates += 1;
                }
                ReconcileDecision::New => {
                    counts.new_activities += 1;
                }
            }
            decision
        })
        .collect();

    counts.retained_older_history = eligible_indices
        .iter()
        .filter(|idx| !consumed_existing.contains(idx))
        .count();

    ReconciliationPlan {
        decisions: final_decisions,
        counts,
    }
}

/// Attaches `relink_candidate_activity_id` and `relink_match_reason` to an activity's
/// metadata JSON string without discarding existing provider metadata keys.
pub fn attach_relink_candidate_metadata(
    existing_metadata: Option<String>,
    candidate_activity_id: &str,
    reason: &str,
) -> String {
    let mut map = existing_metadata
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    map.insert(
        RELINK_CANDIDATE_ACTIVITY_ID_META_KEY.to_string(),
        serde_json::json!(candidate_activity_id),
    );
    map.insert(
        RELINK_MATCH_REASON_META_KEY.to_string(),
        serde_json::json!(reason),
    );
    serde_json::Value::Object(map).to_string()
}

/// Detects whether a reconnected broker returns a truncated history window that leaves
/// a gap after the existing local account's latest recorded activity.
pub fn compute_coverage_gap_warning(
    existing: &[Activity],
    incoming: &[ReconcileIncomingActivity],
    broker_first_transaction_date: Option<&str>,
    requested_start_date: Option<NaiveDate>,
) -> Option<String> {
    let latest_local_date = existing
        .iter()
        .filter(|act| act.status != ActivityStatus::Void && act.status != ActivityStatus::Draft)
        .map(|act| act.activity_date.date_naive())
        .max()?;

    let earliest_broker_date = incoming
        .iter()
        .filter_map(|act| act.activity_date)
        .min()
        .or_else(|| broker_first_transaction_date.and_then(parse_activity_date))?;

    // If the user intentionally requested a start_date after latest_local_date, don't flag
    // the explicit user cutoff as a surprise provider gap unless the broker starts even later.
    let reference_date = match requested_start_date {
        Some(start) if start > latest_local_date => start,
        _ => latest_local_date,
    };

    if earliest_broker_date > reference_date + chrono::Days::new(1) {
        Some(format!(
            "Broker history starts on {}, leaving a potential gap after local history ending {}. Existing local history will be preserved.",
            earliest_broker_date.format("%Y-%m-%d"),
            latest_local_date.format("%Y-%m-%d"),
        ))
    } else {
        None
    }
}

pub fn parse_activity_date(raw: &str) -> Option<NaiveDate> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.date_naive())
        .ok()
        .or_else(|| NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok())
        .or_else(|| {
            trimmed
                .get(..10)
                .and_then(|prefix| NaiveDate::parse_from_str(prefix, "%Y-%m-%d").ok())
        })
}

pub fn is_staged_relink_draft_activity(activity: &Activity) -> bool {
    if activity.status != ActivityStatus::Draft {
        return false;
    }
    activity
        .metadata
        .as_ref()
        .and_then(|meta| meta.get(RELINK_CANDIDATE_ACTIVITY_ID_META_KEY))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .is_some_and(|value| !value.is_empty())
}

fn extract_external_reference_from_activity(activity: &Activity) -> Option<String> {
    activity
        .metadata
        .as_ref()
        .and_then(|meta| meta.get("external_reference_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn extract_external_reference_from_str(raw: Option<&str>) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(raw?.trim()).ok()?;
    parsed
        .get("external_reference_id")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn normalize_non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

fn normalize_source_system(value: Option<&str>) -> Option<String> {
    normalize_non_empty(value).map(|v| v.to_ascii_uppercase())
}

fn compatible_identity(existing: &Activity, incoming: &ReconcileIncomingActivity) -> bool {
    existing
        .activity_type
        .trim()
        .eq_ignore_ascii_case(incoming.activity_type.trim())
        && existing.asset_id == incoming.asset_id
        && existing
            .currency
            .trim()
            .eq_ignore_ascii_case(incoming.currency.trim())
}

fn within_date_shift(a: NaiveDate, b: NaiveDate, max_days: i64) -> bool {
    (a - b).num_days().abs() <= max_days
}

fn conflicting_external_references(existing_ext: Option<&str>, incoming_ext: Option<&str>) -> bool {
    matches!((existing_ext, incoming_ext), (Some(a), Some(b)) if a != b)
}

fn opt_decimal_eq(a: Option<Decimal>, b: Option<Decimal>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.normalize() == y.normalize(),
        _ => false,
    }
}

fn zero_equivalent_decimal_eq(a: Option<Decimal>, b: Option<Decimal>) -> bool {
    let norm_a = a.unwrap_or(Decimal::ZERO).normalize();
    let norm_b = b.unwrap_or(Decimal::ZERO).normalize();
    norm_a == norm_b
}

fn economics_equal(existing: &Activity, incoming: &ReconcileIncomingActivity) -> bool {
    zero_equivalent_decimal_eq(existing.quantity, incoming.quantity)
        && zero_equivalent_decimal_eq(existing.unit_price, incoming.unit_price)
        && opt_decimal_eq(existing.amount, incoming.amount)
        && zero_equivalent_decimal_eq(existing.fee, incoming.fee)
}

fn has_non_zero_core_economics(incoming: &ReconcileIncomingActivity) -> bool {
    incoming.quantity.is_some_and(|qty| !qty.is_zero())
        || incoming.amount.is_some_and(|amt| !amt.is_zero())
}

fn core_economics_match(existing: &Activity, incoming: &ReconcileIncomingActivity) -> bool {
    if !zero_equivalent_decimal_eq(existing.quantity, incoming.quantity) {
        return false;
    }
    if (incoming.amount.is_some() || existing.amount.is_some())
        && opt_decimal_eq(existing.amount, incoming.amount)
    {
        return true;
    }
    incoming.quantity.is_some_and(|qty| !qty.is_zero())
        && existing.unit_price.is_some()
        && incoming.unit_price.is_some()
        && opt_decimal_eq(existing.unit_price, incoming.unit_price)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn dec(s: &str) -> Decimal {
        s.parse().expect("decimal")
    }

    fn dt(date: &str) -> DateTime<Utc> {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
    }

    #[allow(clippy::too_many_arguments)]
    fn existing_act(
        id: &str,
        src_rec: Option<&str>,
        ext_ref: Option<&str>,
        act_type: &str,
        asset_id: Option<&str>,
        date: &str,
        qty: Option<&str>,
        price: Option<&str>,
        amount: Option<&str>,
        fee: Option<&str>,
        is_user_modified: bool,
    ) -> Activity {
        Activity {
            id: id.to_string(),
            account_id: "acc-1".to_string(),
            asset_id: asset_id.map(str::to_string),
            activity_type: act_type.to_string(),
            activity_type_override: None,
            source_type: None,
            subtype: None,
            status: ActivityStatus::Posted,
            activity_date: dt(date),
            settlement_date: None,
            quantity: qty.map(dec),
            unit_price: price.map(dec),
            amount: amount.map(dec),
            fee: fee.map(dec),
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            notes: None,
            description: None,
            metadata: ext_ref.map(|r| serde_json::json!({ "external_reference_id": r })),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: src_rec.map(str::to_string),
            source_group_id: None,
            idempotency_key: None,
            import_run_id: None,
            is_user_modified,
            needs_review: false,
            created_at: dt(date),
            updated_at: dt(date),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn incoming_act(
        id: &str,
        ext_ref: Option<&str>,
        act_type: &str,
        asset_id: Option<&str>,
        date: &str,
        qty: Option<&str>,
        price: Option<&str>,
        amount: Option<&str>,
        fee: Option<&str>,
    ) -> ReconcileIncomingActivity {
        ReconcileIncomingActivity {
            id: id.to_string(),
            account_id: "acc-1".to_string(),
            asset_id: asset_id.map(str::to_string),
            activity_type: act_type.to_string(),
            activity_date_str: format!("{date}T00:00:00Z"),
            activity_date: parse_activity_date(date),
            quantity: qty.map(dec),
            unit_price: price.map(dec),
            amount: amount.map(dec),
            fee: fee.map(dec),
            currency: "USD".to_string(),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some(id.to_string()),
            idempotency_key: Some(format!("key-{id}")),
            external_reference_id: ext_ref.map(str::to_string),
        }
    }

    #[test]
    fn qa_r2_35_reconnected_activities_with_new_ids_and_one_day_shift_zero_duplicates() {
        let mut existing = Vec::new();
        let mut incoming = Vec::new();
        let base = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        for i in 0..35usize {
            let d1 = (base + chrono::Days::new(i as u64))
                .format("%Y-%m-%d")
                .to_string();
            let d2 = (base + chrono::Days::new(i as u64 + 1))
                .format("%Y-%m-%d")
                .to_string();
            let ext = format!("ext-ref-{i}");
            existing.push(existing_act(
                &format!("perm-{i}"),
                Some(&format!("old-st-{i}")),
                Some(&ext),
                "BUY",
                Some("asset-aapl"),
                &d1,
                Some("1"),
                Some("150"),
                Some("150"),
                Some("0"),
                false,
            ));
            incoming.push(incoming_act(
                &format!("new-st-{i}"),
                Some(&ext),
                "BUY",
                Some("asset-aapl"),
                &d2,
                Some("1"),
                Some("150"),
                Some("150"),
                Some("0"),
            ));
        }

        let plan = reconcile_activities(&existing, &incoming);
        assert_eq!(plan.counts.matched_existing, 35);
        assert_eq!(plan.counts.reassociated_existing, 35);
        assert_eq!(plan.counts.new_activities, 0);
        assert_eq!(plan.counts.ambiguous_duplicates, 0);
        assert_eq!(plan.counts.retained_older_history, 0);
        for (i, decision) in plan.decisions.iter().enumerate() {
            assert_eq!(
                decision,
                &ReconcileDecision::ReassociateExternalReference {
                    existing_activity_id: format!("perm-{i}"),
                    existing_is_user_modified: false,
                }
            );
        }
    }

    #[test]
    fn preserves_two_identical_same_day_purchases_via_one_to_one_consumption() {
        let local_one = vec![existing_act(
            "perm-1",
            Some("old-1"),
            None,
            "BUY",
            Some("asset-vti"),
            "2026-03-10",
            Some("5"),
            Some("250"),
            Some("1250"),
            None,
            false,
        )];
        let incoming_two = vec![
            incoming_act(
                "new-1",
                None,
                "BUY",
                Some("asset-vti"),
                "2026-03-10",
                Some("5"),
                Some("250"),
                Some("1250"),
                Some("0"),
            ),
            incoming_act(
                "new-2",
                None,
                "BUY",
                Some("asset-vti"),
                "2026-03-10",
                Some("5"),
                Some("250"),
                Some("1250"),
                Some("0"),
            ),
        ];

        let plan = reconcile_activities(&local_one, &incoming_two);
        assert_eq!(plan.counts.reassociated_existing, 1);
        assert_eq!(plan.counts.new_activities, 1);
        assert_eq!(plan.counts.ambiguous_duplicates, 0);
        assert!(matches!(
            plan.decisions[0],
            ReconcileDecision::ReassociateExactFingerprint { .. }
        ));
        assert_eq!(plan.decisions[1], ReconcileDecision::New);
    }

    #[test]
    fn preserves_trade_and_fee_sharing_external_ref_and_distinct_partial_fills() {
        let existing = vec![
            existing_act(
                "perm-buy",
                Some("old-buy"),
                Some("order-77"),
                "BUY",
                Some("asset-aapl"),
                "2026-04-01",
                Some("10"),
                Some("100"),
                Some("1000"),
                Some("0"),
                false,
            ),
            existing_act(
                "perm-fee",
                Some("old-fee"),
                Some("order-77"),
                "FEE",
                None,
                "2026-04-01",
                None,
                None,
                Some("4.95"),
                None,
                false,
            ),
            existing_act(
                "perm-fill-1",
                Some("old-fill-1"),
                Some("fill-A"),
                "BUY",
                Some("asset-msft"),
                "2026-04-01",
                Some("2"),
                Some("400"),
                Some("800"),
                None,
                false,
            ),
        ];
        let incoming = vec![
            incoming_act(
                "new-buy",
                Some("order-77"),
                "BUY",
                Some("asset-aapl"),
                "2026-04-01",
                Some("10"),
                Some("100"),
                Some("1000"),
                Some("0"),
            ),
            incoming_act(
                "new-fee",
                Some("order-77"),
                "FEE",
                None,
                "2026-04-01",
                None,
                None,
                Some("4.95"),
                None,
            ),
            // Same day/qty/price/asset as perm-fill-1, but DIFFERENT external_reference_id -> must import as New!
            incoming_act(
                "new-fill-2",
                Some("fill-B"),
                "BUY",
                Some("asset-msft"),
                "2026-04-01",
                Some("2"),
                Some("400"),
                Some("800"),
                None,
            ),
        ];

        let plan = reconcile_activities(&existing, &incoming);
        assert_eq!(plan.counts.reassociated_existing, 2);
        assert_eq!(plan.counts.new_activities, 1);
        assert_eq!(plan.counts.ambiguous_duplicates, 0);
        assert_eq!(plan.counts.retained_older_history, 1);
        assert_eq!(plan.decisions[2], ReconcileDecision::New);
    }

    #[test]
    fn reassociates_user_modified_row_by_external_ref_and_stages_untouched_fee_change_as_ambiguous()
    {
        let existing = vec![
            existing_act(
                "perm-edited",
                Some("old-edited"),
                Some("ext-edited"),
                "BUY",
                Some("asset-aapl"),
                "2026-05-01",
                Some("10"),
                Some("151"), // user corrected price
                Some("1510"),
                Some("0"),
                true,
            ),
            existing_act(
                "perm-untouched",
                Some("old-untouched"),
                Some("ext-untouched"),
                "BUY",
                Some("asset-msft"),
                "2026-05-01",
                Some("5"),
                Some("400"),
                Some("2000"),
                Some("1.00"),
                false,
            ),
            existing_act(
                "perm-shifted",
                Some("old-shifted"),
                None,
                "DEPOSIT",
                None,
                "2026-05-01",
                None,
                None,
                Some("500"),
                None,
                false,
            ),
        ];

        let incoming = vec![
            incoming_act(
                "new-edited",
                Some("ext-edited"),
                "BUY",
                Some("asset-aapl"),
                "2026-05-02",
                Some("10"),
                Some("150"),
                Some("1500"),
                Some("0"),
            ),
            incoming_act(
                "new-untouched",
                Some("ext-untouched"),
                "BUY",
                Some("asset-msft"),
                "2026-05-01",
                Some("5"),
                Some("400"),
                Some("2000"),
                Some("2.50"), // broker changed fee
            ),
            incoming_act(
                "new-shifted",
                None,
                "DEPOSIT",
                None,
                "2026-05-03", // +2 days, no external_reference_id
                None,
                None,
                Some("500"),
                None,
            ),
        ];

        let plan = reconcile_activities(&existing, &incoming);
        assert_eq!(plan.counts.reassociated_existing, 1);
        assert_eq!(plan.counts.preserved_user_edits, 1);
        assert_eq!(plan.counts.ambiguous_duplicates, 2);
        assert_eq!(
            plan.decisions[0],
            ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: "perm-edited".to_string(),
                existing_is_user_modified: true,
            }
        );
        assert_eq!(
            plan.decisions[1],
            ReconcileDecision::AmbiguousDuplicate {
                candidate_activity_id: "perm-untouched".to_string(),
                reason: REASON_EXTERNAL_REFERENCE_CHANGED_DETAILS,
            }
        );
        assert_eq!(
            plan.decisions[2],
            ReconcileDecision::AmbiguousDuplicate {
                candidate_activity_id: "perm-shifted".to_string(),
                reason: REASON_SHIFTED_DATE_OR_FEE,
            }
        );
    }

    #[test]
    fn protects_already_staged_relink_draft_and_detects_coverage_gap() {
        let mut staged = existing_act(
            "new-st-draft",
            Some("new-st-draft"),
            None,
            "DEPOSIT",
            None,
            "2026-06-05",
            None,
            None,
            Some("300"),
            None,
            false,
        );
        staged.status = ActivityStatus::Draft;
        staged.needs_review = true;
        staged.metadata = Some(serde_json::json!({
            RELINK_CANDIDATE_ACTIVITY_ID_META_KEY: "perm-old",
            RELINK_MATCH_REASON_META_KEY: REASON_SHIFTED_DATE_OR_FEE
        }));

        let older = existing_act(
            "perm-old",
            Some("old-st-1"),
            None,
            "DEPOSIT",
            None,
            "2026-01-10",
            None,
            None,
            Some("300"),
            None,
            false,
        );

        let incoming = vec![incoming_act(
            "new-st-draft",
            None,
            "DEPOSIT",
            None,
            "2026-06-05",
            None,
            None,
            Some("300"),
            None,
        )];

        let plan = reconcile_activities(&[older.clone(), staged], &incoming);
        assert_eq!(
            plan.decisions[0],
            ReconcileDecision::KeepExistingRelinkDraft {
                existing_activity_id: "new-st-draft".to_string(),
            }
        );
        assert_eq!(plan.counts.retained_older_history, 1);

        let warning = compute_coverage_gap_warning(&[older], &incoming, None, None);
        assert!(warning.is_some());
    }

    #[test]
    fn matches_none_vs_zero_qty_price_protects_void_and_non_relink_draft_and_partial_fill_user_edit(
    ) {
        let manual_dep = existing_act(
            "perm-dep",
            None,
            None,
            "DEPOSIT",
            None,
            "2026-07-01",
            None,
            None,
            Some("1000"),
            None,
            false,
        );
        let mut voided = existing_act(
            "perm-void",
            Some("old-void"),
            Some("ext-void"),
            "FEE",
            None,
            "2026-07-02",
            None,
            None,
            Some("10"),
            None,
            false,
        );
        voided.status = ActivityStatus::Void;
        let mut broker_draft = existing_act(
            "perm-draft",
            Some("old-draft"),
            Some("ext-draft"),
            "BUY",
            Some("asset-aapl"),
            "2026-07-03",
            Some("1"),
            Some("150"),
            None,
            None,
            false,
        );
        broker_draft.status = ActivityStatus::Draft;
        broker_draft.needs_review = true;
        let leg1 = existing_act(
            "perm-leg1",
            Some("old-leg1"),
            Some("order-split"),
            "BUY",
            Some("asset-msft"),
            "2026-07-04",
            Some("2"),
            Some("400"),
            Some("800"),
            Some("0"),
            false,
        );
        let leg2_edited = existing_act(
            "perm-leg2",
            Some("old-leg2"),
            Some("order-split"),
            "BUY",
            Some("asset-msft"),
            "2026-07-04",
            Some("3"),
            Some("401"),
            Some("1203"),
            Some("0"),
            true,
        );

        let incoming = vec![
            incoming_act(
                "st-dep",
                None,
                "DEPOSIT",
                None,
                "2026-07-01",
                Some("0"),
                Some("0"),
                Some("1000"),
                Some("0"),
            ),
            incoming_act(
                "st-void-new",
                Some("ext-void"),
                "FEE",
                None,
                "2026-07-02",
                Some("0"),
                Some("0"),
                Some("10"),
                Some("0"),
            ),
            incoming_act(
                "st-draft-new",
                Some("ext-draft"),
                "BUY",
                Some("asset-aapl"),
                "2026-07-03",
                Some("1"),
                Some("150"),
                None,
                Some("0"),
            ),
            incoming_act(
                "st-leg1-new",
                Some("order-split"),
                "BUY",
                Some("asset-msft"),
                "2026-07-04",
                Some("2"),
                Some("400"),
                Some("800"),
                Some("0"),
            ),
            incoming_act(
                "st-leg2-new",
                Some("order-split"),
                "BUY",
                Some("asset-msft"),
                "2026-07-04",
                Some("3"),
                Some("400"),
                Some("1200"),
                Some("0"),
            ),
        ];

        let plan = reconcile_activities(
            &[manual_dep, voided, broker_draft, leg1, leg2_edited],
            &incoming,
        );
        assert_eq!(
            plan.decisions[0],
            ReconcileDecision::ReassociateExactFingerprint {
                existing_activity_id: "perm-dep".to_string(),
                existing_is_user_modified: false,
            }
        );
        assert_eq!(
            plan.decisions[1],
            ReconcileDecision::KeepExistingVoid {
                existing_activity_id: "perm-void".to_string(),
            }
        );
        assert_eq!(
            plan.decisions[2],
            ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: "perm-draft".to_string(),
                existing_is_user_modified: false,
            }
        );
        assert_eq!(
            plan.decisions[3],
            ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: "perm-leg1".to_string(),
                existing_is_user_modified: false,
            }
        );
        assert_eq!(
            plan.decisions[4],
            ReconcileDecision::ReassociateExternalReference {
                existing_activity_id: "perm-leg2".to_string(),
                existing_is_user_modified: true,
            }
        );
        assert_eq!(plan.counts.new_activities, 0);
        assert_eq!(plan.counts.ambiguous_duplicates, 0);
    }
}
