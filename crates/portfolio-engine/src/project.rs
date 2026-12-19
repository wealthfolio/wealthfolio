//! Stage 4: fold economic events into daily account state — a pure port of
//! the legacy holdings calculator (positions, FIFO lots, shorts, transfers
//! with lot carry-over, splits, net contribution, cash totals).
//!
//! Incremental = the same fold with a prior `ProjectionState` as input.
//! Accounts are folded together so same-day transfer pairs run source before
//! destination and share the transfer cache. Every event is applied on a
//! scratch copy of the account state; a rejected event contributes a
//! diagnostic and no mutation.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::arith;
use crate::compile::CompiledLedger;
use crate::diagnostics::{ActivityReason, ActivityRejection, Diagnostic, DiagnosticCode};
use crate::error::EngineError;
use crate::model::*;
use crate::resolve::{FxResolver, ResolvedSurfaces};
use crate::scope::transfer_closure;
use crate::value::Resolved;

/// Positions below this effective quantity are treated as closed.
pub(crate) const QUANTITY_THRESHOLD: Decimal = Decimal::from_parts(1, 0, 0, false, 8);

/// Significant digits HIFO ranks costs per unit at (`relief_order`): enough to
/// tell any two prices apart, few enough that a division's last digits do not.
const UNIT_COST_DIGITS: u32 = 15;

/// A value outside the kernel range rejects the event (architecture §4.3):
/// the fold keeps the scratch state from before it and reports why.
fn checked(value: Option<Decimal>, what: &str) -> Result<Decimal, ActivityRejection> {
    value.ok_or_else(|| format!("{what} is outside the kernel range").into())
}

/// A conversion can also fail on range checks. Classify missing FX only when
/// the resolver has no rate, preserving the existing message for other failures.
fn conversion_failure(
    fx: &FxResolver<'_>,
    from: &str,
    to: &str,
    date: NaiveDate,
    message: String,
) -> ActivityRejection {
    let reason = fx
        .rate(from, to, date)
        .is_none()
        .then(|| ActivityReason::MissingFxRate {
            from: from.to_string(),
            to: to.to_string(),
            date,
        });
    ActivityRejection {
        message,
        reason: reason.map(Box::new),
    }
}

pub fn project(
    ledger: &CompiledLedger,
    facts: &CanonicalFacts,
    fx: &FxResolver<'_>,
    start: Option<ProjectionState>,
    range: DateRange,
) -> Result<ProjectionBundle, EngineError> {
    project_accounts(ledger, facts, fx, start, range, None)
}

/// [`project`] of `accounts` and every account they share a transfer pair
/// with, transitively (a pair's lots and flows need both legs); `None` folds
/// every account. A later window must be folded with the same accounts.
pub fn project_accounts(
    ledger: &CompiledLedger,
    facts: &CanonicalFacts,
    fx: &FxResolver<'_>,
    start: Option<ProjectionState>,
    range: DateRange,
    accounts: Option<&BTreeSet<AccountId>>,
) -> Result<ProjectionBundle, EngineError> {
    if range.start > range.end {
        return Err(EngineError::InvertedRange {
            start: range.start,
            end: range.end,
        });
    }
    if let Some(state) = &start {
        let expected = range.start.pred_opt().unwrap_or(range.start);
        if state.date != expected {
            return Err(EngineError::StateRangeMismatch {
                state: state.date,
                start: range.start,
            });
        }
    }

    let projector = Projector {
        facts,
        fx,
        event_dates: ledger
            .events
            .iter()
            .map(|e| (e.source.as_str(), e.date))
            .collect(),
        split_days: ledger
            .events
            .iter()
            .filter_map(|e| match &e.action {
                Action::Split { asset, .. } => Some((e.account.clone(), asset.clone(), e.date)),
                _ => None,
            })
            .collect(),
        transfers_in: ledger
            .events
            .iter()
            .filter_map(|e| match &e.action {
                Action::SecurityTransfer {
                    direction: Direction::In,
                    ..
                } => Some(e.id.clone()),
                // The lots a conversion opens belong to its arriving row.
                Action::Conversion { arriving, .. } => Some(EventId::new(arriving.as_str())),
                _ => None,
            })
            .collect(),
    };
    let mut state = start.unwrap_or_else(|| ProjectionState {
        date: range.start,
        accounts: BTreeMap::new(),
        transfer_cache: BTreeMap::new(),
    });
    let mut run = RunLog::default();

    // Events by account and local date, restricted to the range.
    let mut by_account_day: BTreeMap<&AccountId, BTreeMap<NaiveDate, Vec<&EconomicEvent>>> =
        BTreeMap::new();
    for event in &ledger.events {
        if event.date < range.start || event.date > range.end {
            continue;
        }
        by_account_day
            .entry(&event.account)
            .or_default()
            .entry(event.date)
            .or_default()
            .push(event);
    }

    // Accounts in scope: transactions-mode, not archived. An account already
    // in the checkpoint continues from the range start without a resume-day
    // keyframe; a fresh account starts on its first event day (a keyframe is
    // emitted there). An account with no events in the range gets no
    // keyframe: chunking must not move or duplicate keyframes (I2).
    let mut eligible_from: BTreeMap<&AccountId, NaiveDate> = BTreeMap::new();
    let mut fresh_first_day: BTreeMap<&AccountId, NaiveDate> = BTreeMap::new();
    let scope = accounts.map(|requested| transfer_closure(facts, requested.iter().cloned()));
    for (id, account) in &facts.accounts {
        if account.archived || account.tracking == TrackingMode::Holdings {
            continue;
        }
        if scope.as_ref().is_some_and(|scope| !scope.contains(id)) {
            continue;
        }
        if state.accounts.contains_key(id) {
            eligible_from.insert(id, range.start);
        } else if let Some(first) = by_account_day
            .get(id)
            .and_then(|days| days.keys().next().copied())
        {
            eligible_from.insert(id, first);
            fresh_first_day.insert(id, first);
        }
        state
            .accounts
            .entry(id.clone())
            .or_insert_with(|| AccountState::empty(id.clone(), account.currency.clone()));
    }

    let mut keyframes: BTreeMap<AccountId, Vec<Keyframe>> = BTreeMap::new();
    for day in range.days() {
        let eligible: Vec<&AccountId> = eligible_from
            .iter()
            .filter(|(_, start)| **start <= day)
            .map(|(id, _)| *id)
            .collect();
        // Each account folding today, with how far its activities got. The
        // account is taken out and put back once its day is closed: a day's
        // fold reads only its own account, so there is no need to copy it.
        let mut folds: Vec<(&AccountId, Vec<&EconomicEvent>, usize, Option<AccountState>)> =
            Vec::new();
        for account_id in
            order_by_transfer_dependencies(&eligible, &by_account_day, &facts.transfer_pairs, day)
        {
            let is_first_day = fresh_first_day.get(account_id) == Some(&day);
            let events = by_account_day
                .get(account_id)
                .and_then(|days| days.get(&day))
                .cloned()
                .unwrap_or_default();
            if !is_first_day && events.is_empty() {
                continue;
            }
            let account = state
                .accounts
                .remove(account_id)
                .expect("scoped account has state");
            folds.push((account_id, events, 0, Some(account)));
        }
        // Accounts fold in that order, except that one waits at an incoming
        // security transfer whose outgoing leg another account folds later
        // today: transfers both ways on one day make the order a cycle, and
        // lots must leave before they arrive. When every account waits, first
        // promote an independent same-timestamp activity (e.g. an outgoing
        // transfer of a different asset) ahead of a blocked incoming leg, then
        // funded outgoing transfers for reciprocal same-security cycles; only
        // if no such work exists (an unfunded cycle or legs dated against each
        // other) does the first account go on regardless.
        let today: BTreeSet<&ActivityId> = folds
            .iter()
            .flat_map(|(_, events, _, _)| events.iter().map(|e| &e.source))
            .collect();
        let mut applied: BTreeSet<&ActivityId> = BTreeSet::new();
        let mut force = false;
        while folds.iter().any(|(_, _, _, account)| account.is_some()) {
            let mut moved = false;
            for (account_id, events, next, slot) in folds.iter_mut() {
                let Some(mut account) = slot.take() else {
                    continue;
                };
                loop {
                    if *next >= events.len() {
                        break;
                    }
                    let end = if std::mem::take(&mut force) {
                        let source = &events[*next].source;
                        *next
                            + events[*next..]
                                .iter()
                                .take_while(|e| e.source == *source)
                                .count()
                    } else {
                        while promote_same_instant_reversal(&mut events[*next..], &account) {}
                        let tail = &events[*next..];
                        tail.iter()
                            .enumerate()
                            .position(|(offset, e)| {
                                projector.awaits_outgoing_leg(e, &today, &applied)
                                    || (offset > 0
                                        && tail[offset].source != tail[offset - 1].source
                                        && group_has_same_instant_reversal_leg(tail, offset))
                            })
                            .map_or(events.len(), |offset| *next + offset)
                    };
                    if end == *next {
                        break;
                    }
                    account = projector.apply_activities(
                        account,
                        &events[*next..end],
                        &mut state.transfer_cache,
                        &mut run,
                    );
                    applied.extend(events[*next..end].iter().map(|e| &e.source));
                    *next = end;
                    moved = true;
                }
                if *next < events.len() {
                    *slot = Some(account);
                    continue;
                }
                moved = true;
                let closed = if events.is_empty() {
                    account
                } else {
                    projector.close_day(account, events.as_slice(), day, &mut run)
                };
                keyframes
                    .entry((*account_id).clone())
                    .or_default()
                    .push(Keyframe {
                        date: day,
                        state: closed.without_lots(),
                    });
                state.accounts.insert((*account_id).clone(), closed);
            }
            force = if moved {
                false
            } else {
                let promoted_independent = folds.iter_mut().any(|(_, events, next, slot)| {
                    slot.is_some()
                        && promote_independent_same_instant(
                            &mut events[*next..],
                            &projector,
                            &today,
                            &applied,
                        )
                });
                if promoted_independent {
                    false
                } else {
                    let mut promoted_reciprocal = false;
                    for (_, events, next, slot) in folds.iter_mut() {
                        if let Some(account) = slot.as_ref() {
                            if promote_funded_same_instant_outgoing_transfer(
                                &mut events[*next..],
                                account,
                                &projector,
                                &today,
                                &applied,
                            ) {
                                promoted_reciprocal = true;
                            }
                        }
                    }
                    !promoted_reciprocal
                }
            };
        }
    }
    state.date = range.end;

    Ok(ProjectionBundle {
        keyframes,
        final_state: state,
        disposals: run.disposals,
        closures: run.closures,
        diagnostics: run.diagnostics,
    })
}

/// A projection for accounts sharing a reporting currency. Reuse the compiled
/// ledger and price surfaces. Fold linked senders too, since a receiver needs
/// the original basis adjustments and execution rates of transferred lots.
pub struct AccountCurrency {
    facts: CanonicalFacts,
    accounts: BTreeSet<AccountId>,
}

impl AccountCurrency {
    /// Accounts in portfolio currency already have all the required facts.
    pub fn groups(facts: &CanonicalFacts, requested: &BTreeSet<AccountId>) -> Vec<Self> {
        let mut groups = BTreeMap::<Currency, BTreeSet<AccountId>>::new();
        for id in requested {
            let Some(account) = facts.accounts.get(id) else {
                continue;
            };
            if !account.archived && account.currency != facts.policy.base_currency {
                groups
                    .entry(account.currency.clone())
                    .or_default()
                    .insert(id.clone());
            }
        }
        groups
            .into_iter()
            .map(|(currency, accounts)| {
                // The compiled ledger and resolved price surfaces stay shared. Only
                // retain activity metadata for the requested transfer closure.
                let scope = transfer_closure(facts, accounts.iter().cloned());
                let mut facts = CanonicalFacts {
                    policy: facts.policy.clone(),
                    accounts: facts.accounts.clone(),
                    assets: facts.assets.clone(),
                    activities: facts
                        .activities
                        .iter()
                        .filter(|a| scope.contains(&a.account))
                        .cloned()
                        .collect(),
                    transfer_pairs: facts.transfer_pairs.clone(),
                    conversions: facts.conversions.clone(),
                    quotes: Vec::new(),
                    fx_rates: Vec::new(),
                    observed_snapshots: facts
                        .observed_snapshots
                        .iter()
                        .filter(|s| accounts.contains(&s.account))
                        .cloned()
                        .collect(),
                };
                facts.policy.base_currency = currency;
                // Observations are inputs, not recalculated lots. Their original
                // base amounts belong to the portfolio, even on a fresh rebuild.
                for snapshot in &mut facts.observed_snapshots {
                    snapshot.net_contribution_base = snapshot.net_contribution;
                    snapshot.cash_total_base_currency = snapshot.cash_total_account_currency;
                    for position in snapshot.positions.values_mut() {
                        position.cost_basis_base = position.cost_basis_account;
                    }
                }
                Self { facts, accounts }
            })
            .collect()
    }

    pub fn accounts(&self) -> &BTreeSet<AccountId> {
        &self.accounts
    }

    pub fn resolved<'a>(
        &'a self,
        ledger: &'a CompiledLedger,
        surfaces: &'a ResolvedSurfaces,
        range: DateRange,
    ) -> Resolved<'a> {
        Resolved {
            facts: &self.facts,
            ledger,
            surfaces,
            range,
        }
    }

    /// Reuse the ordinary fold, including in-flight transfers between windows.
    pub fn project(
        &self,
        ledger: &CompiledLedger,
        surfaces: &ResolvedSurfaces,
        state: Option<ProjectionState>,
        range: DateRange,
    ) -> Result<ProjectionBundle, EngineError> {
        let fx = FxResolver {
            surface: &surfaces.fx,
            policy: self.facts.policy(),
        };
        project_accounts(ledger, &self.facts, &fx, state, range, Some(&self.accounts))
    }
}

/// Returns whether the complete source-activity group starting at `offset` in
/// `tail` contains an opening trade that has a later same-timestamp closing leg
/// on the opposite side of the same asset (so pausing before this source group
/// lets `promote_same_instant_reversal` inspect live position state without
/// ever splitting a multi-leg activity such as a DRIP).
fn group_has_same_instant_reversal_leg(tail: &[&EconomicEvent], offset: usize) -> bool {
    let source = &tail[offset].source;
    let group_len = tail[offset..]
        .iter()
        .take_while(|e| e.source == *source)
        .count();
    let head_ts = tail[offset].timestamp;
    let rest = &tail[offset + group_len..];
    tail[offset..offset + group_len]
        .iter()
        .any(|event| match &event.action {
            Action::Trade {
                side: Side::Sell,
                asset,
                intent: Some(Intent::Open),
                ..
            } => rest
                .iter()
                .take_while(|e| e.timestamp == head_ts)
                .any(|e| is_long_close_for(e, asset)),
            Action::Trade {
                side: Side::Buy,
                asset,
                intent,
                ..
            } if *intent != Some(Intent::Close) => rest
                .iter()
                .take_while(|e| e.timestamp == head_ts)
                .any(|e| is_short_close_for(e, asset)),
            _ => false,
        })
}

fn is_long_close_for(event: &EconomicEvent, asset: &AssetId) -> bool {
    match &event.action {
        Action::Trade {
            side: Side::Sell,
            asset: a,
            intent,
            ..
        } => a == asset && *intent != Some(Intent::Open),
        Action::SecurityTransfer {
            direction: Direction::Out,
            asset: a,
            ..
        }
        | Action::OptionExpiry { asset: a, .. } => a == asset,
        _ => false,
    }
}

fn is_short_close_for(event: &EconomicEvent, asset: &AssetId) -> bool {
    match &event.action {
        Action::Trade {
            side: Side::Buy,
            asset: a,
            intent: Some(Intent::Close),
            ..
        } => a == asset,
        Action::SecurityTransfer {
            direction: Direction::In,
            asset: a,
            ..
        }
        | Action::OptionExpiry { asset: a, .. } => a == asset,
        _ => false,
    }
}

fn is_opposite_opening_for(event: &EconomicEvent, asset: &AssetId, is_long_held: bool) -> bool {
    match &event.action {
        Action::Trade {
            side: Side::Sell,
            asset: a,
            intent: Some(Intent::Open),
            ..
        } => is_long_held && a == asset,
        Action::Trade {
            side: Side::Buy,
            asset: a,
            intent,
            ..
        } => !is_long_held && a == asset && *intent != Some(Intent::Close),
        _ => false,
    }
}

/// Preserves valid same-timestamp position reversals (`long -> short` and
/// `short -> long`): when the head activity opens a position on the opposite
/// side of an existing holding (which would otherwise be rejected), rotates
/// the first same-timestamp same-side increase or closing leg for that asset
/// ahead of it.
fn promote_same_instant_reversal(events: &mut [&EconomicEvent], account: &AccountState) -> bool {
    let Some(first) = events.first() else {
        return false;
    };
    let head_ts = first.timestamp;
    let head_source = &first.source;
    let head_len = events
        .iter()
        .take_while(|e| e.source == *head_source)
        .count();
    let head_group = &events[..head_len];

    // Check whether the head activity opens opposite to the currently held side.
    let target = head_group.iter().find_map(|e| match &e.action {
        Action::Trade {
            side: Side::Sell,
            asset,
            intent: Some(Intent::Open),
            ..
        } => {
            let qty = account
                .positions
                .get(asset)
                .map(|p| p.quantity)
                .unwrap_or(Decimal::ZERO);
            (qty > Decimal::ZERO).then_some((asset, true))
        }
        Action::Trade {
            side: Side::Buy,
            asset,
            intent,
            ..
        } if *intent != Some(Intent::Close) => {
            let qty = account
                .positions
                .get(asset)
                .map(|p| p.quantity)
                .unwrap_or(Decimal::ZERO);
            (qty < Decimal::ZERO).then_some((asset, false))
        }
        _ => None,
    });
    let Some((asset, is_long_held)) = target else {
        return false;
    };

    // Find the first same-side closing leg at this timestamp (plus the first
    // opposite-side closing leg for `asset`, if one happens to sort before it
    // within rank 3).
    let mut first_close: Option<(usize, usize)> = None;
    let mut first_opposite_close: Option<usize> = None;
    let mut i = head_len;
    while i < events.len() && events[i].timestamp == head_ts {
        let source = &events[i].source;
        let group_len = events[i..]
            .iter()
            .take_while(|e| e.source == *source)
            .count();
        let group = &events[i..i + group_len];
        let is_same_side_close = if is_long_held {
            group.iter().any(|e| is_long_close_for(e, asset))
        } else {
            group.iter().any(|e| is_short_close_for(e, asset))
        };
        let is_opposite_close = if is_long_held {
            group.iter().any(|e| is_short_close_for(e, asset))
        } else {
            group.iter().any(|e| is_long_close_for(e, asset))
        };
        if is_same_side_close {
            first_close = Some((i, group_len));
            break;
        }
        if first_opposite_close.is_none() && is_opposite_close {
            first_opposite_close = Some(i);
        }
        i += group_len;
    }

    // Only reorder when a closing leg actually exists at this timestamp; if no
    // close exists, let the opposite-side opening execute and reject as usual.
    let Some((close_pos, close_len)) = first_close else {
        return false;
    };

    // Keep same-side increases and rank-2 adjustments (return of capital,
    // notional distribution) ahead of the closing leg, and keep any opposite-side
    // close (which closes the *new* position) after the opposite-side opening.
    let mut insert_end = if let Some(opp_pos) = first_opposite_close {
        events[opp_pos..close_pos + close_len].rotate_right(close_len);
        opp_pos + close_len
    } else {
        close_pos + close_len
    };
    // Preserve relative order when multiple opposite-side openings are deferred
    // behind the same closing leg (e.g. split short fills `open 4`, `open 6`).
    while insert_end < events.len() && events[insert_end].timestamp == head_ts {
        let source = &events[insert_end].source;
        let group_len = events[insert_end..]
            .iter()
            .take_while(|e| e.source == *source)
            .count();
        let is_deferred_opening = events[insert_end..insert_end + group_len]
            .iter()
            .any(|e| is_opposite_opening_for(e, asset, is_long_held));
        if !is_deferred_opening {
            break;
        }
        insert_end += group_len;
    }
    events[..insert_end].rotate_left(head_len);
    true
}

/// Breaks reciprocal same-security transfer deadlocks (e.g. `A -> B` and
/// `B -> A` of the same asset at the same timestamp): promotes an unblocked
/// same-timestamp outgoing transfer when the account already holds enough
/// quantity to fund it from pre-existing lots.
fn promote_funded_same_instant_outgoing_transfer(
    events: &mut [&EconomicEvent],
    account: &AccountState,
    projector: &Projector<'_>,
    today: &BTreeSet<&ActivityId>,
    applied: &BTreeSet<&ActivityId>,
) -> bool {
    let Some(first) = events.first() else {
        return false;
    };
    let head_ts = first.timestamp;
    let mut i = 0;
    while i < events.len() && events[i].timestamp == head_ts {
        let source = &events[i].source;
        let group_len = events[i..]
            .iter()
            .take_while(|e| e.source == *source)
            .count();
        let group = &events[i..i + group_len];
        if i > 0
            && group_len == 1
            && !projector.awaits_outgoing_leg(group[0], today, applied)
            && matches!(
                &group[0].action,
                Action::SecurityTransfer {
                    direction: Direction::Out,
                    asset,
                    quantity,
                    ..
                } if !quantity.is_zero()
                    && account
                        .positions
                        .get(asset)
                        .map(|p| p.quantity.abs())
                        .unwrap_or(Decimal::ZERO)
                        >= *quantity
            )
        {
            events[..i + group_len].rotate_right(group_len);
            return true;
        }
        i += group_len;
    }
    false
}

/// When every account is waiting at a blocked incoming security transfer,
/// promotes the first unblocked same-timestamp activity whose asset footprint
/// does not overlap any earlier pending event at that timestamp. This breaks
/// bidirectional same-timestamp security-transfer cycles without dropping
/// carried-over lots or reordering events on the same asset.
fn promote_independent_same_instant(
    events: &mut [&EconomicEvent],
    projector: &Projector<'_>,
    today: &BTreeSet<&ActivityId>,
    applied: &BTreeSet<&ActivityId>,
) -> bool {
    let Some(first) = events.first() else {
        return false;
    };
    let head_ts = first.timestamp;
    let mut blocked_assets: BTreeSet<&AssetId> = BTreeSet::new();
    let mut i = 0;
    while i < events.len() && events[i].timestamp == head_ts {
        let source = &events[i].source;
        let group_len = events[i..]
            .iter()
            .take_while(|e| e.source == *source)
            .count();
        let group = &events[i..i + group_len];
        if i > 0 {
            let blocked = group
                .iter()
                .any(|e| projector.awaits_outgoing_leg(e, today, applied));
            let overlaps = group
                .iter()
                .flat_map(|e| footprint(e))
                .any(|asset| blocked_assets.contains(asset));
            if !blocked && !overlaps {
                events[..i + group_len].rotate_right(group_len);
                return true;
            }
        }
        blocked_assets.extend(group.iter().flat_map(|e| footprint(e)));
        i += group_len;
    }
    false
}

/// Kahn topological order: transfer sources before their paired destinations
/// on the same day (edges from the pair table, so overrides and cash
/// transfers count); otherwise account id order.
fn order_by_transfer_dependencies<'a>(
    eligible: &[&'a AccountId],
    by_account_day: &BTreeMap<&AccountId, BTreeMap<NaiveDate, Vec<&EconomicEvent>>>,
    pairs: &TransferPairs,
    day: NaiveDate,
) -> Vec<&'a AccountId> {
    if eligible.len() <= 1 {
        return eligible.to_vec();
    }
    let index: BTreeMap<&AccountId, usize> = eligible
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let n = eligible.len();
    let mut successors = vec![Vec::new(); n];
    let mut in_degree = vec![0usize; n];
    let mut has_edges = false;
    let mut seen_groups: BTreeSet<&str> = BTreeSet::new();
    for account in eligible {
        let Some(events) = by_account_day.get(account).and_then(|d| d.get(&day)) else {
            continue;
        };
        for event in events {
            let Some(pair) = pairs.pair_for(&event.source) else {
                continue;
            };
            if !seen_groups.insert(pair.group_id.as_str()) {
                continue;
            }
            let (Some(&out_idx), Some(&in_idx)) =
                (index.get(&pair.out_account), index.get(&pair.in_account))
            else {
                continue;
            };
            if out_idx != in_idx {
                successors[out_idx].push(in_idx);
                in_degree[in_idx] += 1;
                has_edges = true;
            }
        }
    }
    if !has_edges {
        return eligible.to_vec();
    }
    let mut queue: VecDeque<usize> = (0..n).filter(|i| in_degree[*i] == 0).collect();
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    while let Some(i) = queue.pop_front() {
        order.push(eligible[i]);
        seen[i] = true;
        for &successor in &successors[i] {
            in_degree[successor] -= 1;
            if in_degree[successor] == 0 {
                queue.push_back(successor);
            }
        }
    }
    for (i, id) in eligible.iter().enumerate() {
        if !seen[i] {
            order.push(id);
        }
    }
    order
}

/// Side effects staged while applying one event; committed only on success.
#[derive(Default)]
struct SideEffects {
    disposals: Vec<LotDisposal>,
    closures: Vec<LotClosure>,
    cache_inserts: Vec<(String, StagedLots)>,
    cache_removals: Vec<String>,
}

#[derive(Default)]
struct RunLog {
    disposals: Vec<LotDisposal>,
    closures: Vec<LotClosure>,
    diagnostics: Vec<Diagnostic>,
}

impl RunLog {
    fn rejected(&self, source: &ActivityId) -> bool {
        self.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == DiagnosticCode::ActivityRejected
                && diagnostic.source == source.as_str()
        })
    }

    /// A conversion the fold went without: "no FROM->TO rate on DAY", then
    /// what the missing rate cost.
    fn no_rate(
        &mut self,
        source: impl Into<String>,
        from: &str,
        to: &str,
        on: impl std::fmt::Display,
        then: &str,
    ) {
        self.diagnostics.push(Diagnostic::warning(
            DiagnosticCode::FxUnavailable,
            source,
            format!("no {from}->{to} rate on {on}{then}"),
        ));
    }
}

struct Projector<'a> {
    facts: &'a CanonicalFacts,
    fx: &'a FxResolver<'a>,
    /// Business date of every event's source activity (transfer staging).
    event_dates: HashMap<&'a str, NaiveDate>,
    /// The days each account records a split of an asset (`pool_lots`).
    split_days: BTreeSet<(AccountId, AssetId, NaiveDate)>,
    /// Incoming security transfer legs and conversions' arriving rows, whose
    /// lots never pool (`pool_lots`).
    transfers_in: BTreeSet<EventId>,
}

struct Reduction {
    quantity_reduced: Decimal,
    removed_lots: Vec<Lot>,
    fully_consumed: Vec<Lot>,
}

/// Everything one activity may change: the cash balances, the account totals
/// and the positions of its legs' assets (every handler writes only its
/// event's own position). Debug builds check the footprint on every activity.
struct Savepoint {
    cash: BTreeMap<Currency, Decimal>,
    totals: [Decimal; 5],
    positions: Vec<(AssetId, Option<Position>)>,
}

/// The book-cost rule, one for the fold's account totals and valuation: a
/// position's cost at acquisition FX when it has one (`at_acquisition`),
/// else its total at `day`'s rate. Alternative assets and positions without a
/// cost carry none. When it does not convert, the diagnostic code and why:
/// no rate, or a converted total outside the kernel range.
pub(crate) fn position_book_cost(
    fx: &FxResolver<'_>,
    alternative: bool,
    currency: &str,
    total_cost_basis: Decimal,
    at_acquisition: Option<Decimal>,
    target: &str,
    day: NaiveDate,
) -> Result<Decimal, (DiagnosticCode, String)> {
    if alternative {
        return Ok(Decimal::ZERO);
    }
    if let Some(cost) = at_acquisition {
        return Ok(cost);
    }
    if total_cost_basis.is_zero() {
        return Ok(Decimal::ZERO);
    }
    let rate = fx.rate(currency, target, day).ok_or_else(|| {
        (
            DiagnosticCode::FxUnavailable,
            format!("no {currency}->{target} rate on {day}"),
        )
    })?;
    arith::mul(total_cost_basis, rate).ok_or_else(|| {
        (
            DiagnosticCode::ValueOutOfRange,
            format!("the book cost in {target} on {day} is outside the kernel range"),
        )
    })
}

/// The positions an event may change besides cash and the account totals
/// (checked in debug builds): the asset its action names, or a conversion's
/// two.
fn footprint(event: &EconomicEvent) -> impl Iterator<Item = &AssetId> {
    let (first, second) = match &event.action {
        Action::None => (None, None),
        Action::Trade { asset, .. }
        | Action::SecurityTransfer { asset, .. }
        | Action::Split { asset, .. }
        | Action::OptionExpiry { asset, .. }
        | Action::ReturnOfCapital { asset, .. }
        | Action::NotionalDistribution { asset, .. } => (Some(asset), None),
        Action::Conversion {
            from_asset,
            to_asset,
            ..
        } => (Some(from_asset), Some(to_asset)),
    };
    first.into_iter().chain(second)
}

impl Savepoint {
    fn take<'e>(account: &AccountState, legs: impl Iterator<Item = &'e EconomicEvent>) -> Self {
        // Exhaustive, so a new field has to be placed in or out of the savepoint.
        let AccountState {
            account: _,
            currency: _,
            positions,
            cash,
            cost_basis,
            net_contribution,
            net_contribution_base,
            cash_total_account,
            cash_total_base,
        } = account;
        let mut assets: Vec<&AssetId> = legs.flat_map(footprint).collect();
        assets.sort();
        assets.dedup();
        Self {
            cash: cash.clone(),
            totals: [
                *cost_basis,
                *net_contribution,
                *net_contribution_base,
                *cash_total_account,
                *cash_total_base,
            ],
            positions: assets
                .into_iter()
                .map(|asset| (asset.clone(), positions.get(asset).cloned()))
                .collect(),
        }
    }

    fn restore(self, account: &mut AccountState) {
        account.cash = self.cash;
        [
            account.cost_basis,
            account.net_contribution,
            account.net_contribution_base,
            account.cash_total_account,
            account.cash_total_base,
        ] = self.totals;
        for (asset, position) in self.positions {
            match position {
                Some(position) => account.positions.insert(asset, position),
                None => account.positions.remove(&asset),
            };
        }
    }

    /// Every other position is untouched, whether the activity applied or not.
    #[cfg(debug_assertions)]
    fn check_footprint(&self, before: &AccountState, after: &AccountState) {
        let own: Vec<&AssetId> = self.positions.iter().map(|(asset, _)| asset).collect();
        let others = |state: &AccountState| {
            state
                .positions
                .iter()
                .filter(|(asset, _)| !own.contains(asset))
                .map(|(asset, position)| (asset.clone(), position.clone()))
                .collect::<Vec<_>>()
        };
        debug_assert_eq!(before.account, after.account);
        debug_assert_eq!(before.currency, after.currency);
        debug_assert_eq!(
            others(before),
            others(after),
            "an activity changed another position"
        );
    }
}

impl Projector<'_> {
    fn base(&self) -> &str {
        self.facts.policy.base_currency.as_str()
    }

    /// The account's cost basis method (rules §7).
    fn method(&self, account: &AccountId) -> CostBasisMethod {
        self.facts
            .accounts
            .get(account)
            .map(|facts| facts.cost_basis_method)
            .unwrap_or_default()
    }

    /// Relieves `requested` units of a position's long (or `negative`) lots
    /// as the account's method chooses them (`relieve`); under WAC the lots
    /// pool first (`pool_lots`).
    fn relieve_lots(
        &self,
        account: &AccountId,
        account_currency: &str,
        event: &EconomicEvent,
        position: &mut Position,
        requested: Decimal,
        negative: bool,
    ) -> Result<Reduction, ActivityRejection> {
        let method = self.method(account);
        if method == CostBasisMethod::Wac {
            self.pool_lots(account, account_currency, event, position, negative)?;
        }
        relieve(position, requested, negative, method)
    }

    /// A WAC position's lots on one side are one pool (rules R7.2). Before a
    /// disposal, the lots no disposal has relieved merge into the one a
    /// disposal has (the pool), or into the earliest when none has; the pool
    /// keeps that lot's id, so the disposals naming it stay valid, and each
    /// disposal relieves one lot however many purchases built it. The pool
    /// holds the members' units after their splits, cost, charges, and book
    /// cost in the account and base currency (its rates are their book cost
    /// over its cost); it keeps their earliest acquisition and no source, and
    /// what it holds when it forms is its original. A
    /// lot stays apart when merging would change what it is worth or what
    /// reads it: one whose book cost has no rate, one bought on the day of a
    /// split the account records (that split must not reach it), one a
    /// transfer delivered (the transfer is valued from the lots it opened),
    /// or a second relieved lot.
    fn pool_lots(
        &self,
        account: &AccountId,
        account_currency: &str,
        event: &EconomicEvent,
        position: &mut Position,
        negative: bool,
    ) -> Result<(), ActivityRejection> {
        sort_lots(position);
        let position_currency = position.currency.clone();
        let base = self.facts.policy.base_currency.clone();
        let split_today =
            self.split_days
                .contains(&(account.clone(), position.asset.clone(), event.date));
        // Members in book order, with their book cost in the account and
        // base currency.
        let mut members: Vec<(usize, Decimal, Decimal)> = Vec::new();
        let mut anchor = None;
        for (index, lot) in position.lots.iter().enumerate() {
            let on_side = if negative {
                lot.quantity < Decimal::ZERO
            } else {
                lot.quantity > Decimal::ZERO
            };
            let delivered = lot
                .source_event
                .as_ref()
                .is_some_and(|source| self.transfers_in.contains(source));
            if !on_side || delivered || (split_today && lot.acquisition_date == event.date) {
                continue;
            }
            let book = |target: &str| self.lot_book_cost(lot, position_currency.as_str(), target);
            let (Some(in_account), Some(in_base)) = (book(account_currency), book(base.as_str()))
            else {
                continue;
            };
            if lot.quantity != lot.original_quantity {
                if anchor.is_some() {
                    continue;
                }
                anchor = Some(index);
            }
            members.push((index, in_account, in_base));
        }
        if members.len() < 2 {
            return Ok(());
        }
        let anchor = anchor.unwrap_or(members[0].0);

        let mut quantity = Decimal::ZERO;
        let mut cost_basis = Decimal::ZERO;
        let mut fees = Decimal::ZERO;
        let mut taxes = Decimal::ZERO;
        let (mut in_account, mut in_base) = (Decimal::ZERO, Decimal::ZERO);
        let mut acquisition = position.lots[anchor].acquisition;
        let mut acquisition_date = position.lots[anchor].acquisition_date;
        for (index, account_cost, base_cost) in &members {
            let lot = &position.lots[*index];
            quantity += checked(arith::mul(lot.quantity, lot.split_ratio), "pooled units")?;
            cost_basis += lot.cost_basis;
            fees += lot.fees;
            taxes += lot.taxes;
            in_account += account_cost;
            in_base += base_cost;
            acquisition = acquisition.min(lot.acquisition);
            acquisition_date = acquisition_date.min(lot.acquisition_date);
        }
        let rate = |book: Decimal, stored: Option<Decimal>| {
            if cost_basis.is_zero() {
                Ok(stored)
            } else {
                checked(arith::div(book, cost_basis), "pooled rate").map(Some)
            }
        };
        // A lot's cost is its price times its units plus its charges, and a
        // disposal scales all four alike: the pool's price is its cost less
        // charges per unit, and what it holds now is its original, so the
        // slices it gives carry their cost.
        let kept = &position.lots[anchor];
        // Its rates carry the members' book cost; it keeps the amounts too
        // when an adjustment stored any, so a cost a return of capital took
        // to zero keeps its book cost.
        let adjusted = members.iter().any(|(index, ..)| {
            let lot = &position.lots[*index];
            lot.book_cost_account.is_some() || lot.book_cost_base.is_some()
        });
        let pool = Lot {
            id: kept.id.clone(),
            acquisition,
            acquisition_date,
            quantity,
            original_quantity: quantity,
            cost_basis,
            acquisition_price: if quantity.is_zero() {
                kept.acquisition_price
            } else {
                checked(
                    arith::div(cost_basis - fees - taxes, quantity),
                    "pooled price",
                )?
            },
            fees,
            original_fees: fees,
            taxes,
            original_taxes: taxes,
            fx_rate_to_position: None,
            fx_rate_to_account: rate(in_account, kept.fx_rate_to_account)?,
            account_currency: Currency::parse(account_currency).or(kept.account_currency.clone()),
            fx_rate_to_base: rate(in_base, kept.fx_rate_to_base)?,
            base_currency: Some(base),
            source_event: None,
            split_ratio: Decimal::ONE,
            book_cost_account: adjusted.then_some(in_account),
            book_cost_base: adjusted.then_some(in_base),
            opening_cost_basis: None,
            opening_cost_basis_base: None,
        };
        let pooled: BTreeSet<usize> = members.iter().map(|(index, ..)| *index).collect();
        let lots = std::mem::take(&mut position.lots);
        position.lots = lots
            .into_iter()
            .enumerate()
            .filter_map(|(index, lot)| {
                if index == anchor {
                    Some(pool.clone())
                } else if pooled.contains(&index) {
                    None
                } else {
                    Some(lot)
                }
            })
            .collect();
        sort_lots(position);
        Ok(())
    }

    fn asset_facts(&self, asset: &AssetId, currency: &Currency) -> AssetFacts {
        self.facts
            .assets
            .get(asset)
            .cloned()
            .unwrap_or_else(|| AssetFacts::fallback(asset.clone(), currency.clone()))
    }

    /// Whether `event` is an incoming security transfer whose outgoing leg
    /// another account folds today and has not folded yet.
    fn awaits_outgoing_leg(
        &self,
        event: &EconomicEvent,
        today: &BTreeSet<&ActivityId>,
        applied: &BTreeSet<&ActivityId>,
    ) -> bool {
        matches!(
            event.action,
            Action::SecurityTransfer {
                direction: Direction::In,
                ..
            }
        ) && self.pair(event).is_some_and(|pair| {
            pair.security
                && pair.out_account != event.account
                && today.contains(&pair.transfer_out)
                && !applied.contains(&pair.transfer_out)
        })
    }

    /// Applies the day's activities in order (see [`Self::close_day`]).
    fn apply_activities(
        &self,
        mut account: AccountState,
        events: &[&EconomicEvent],
        cache: &mut BTreeMap<String, StagedLots>,
        run: &mut RunLog,
    ) -> AccountState {
        // An activity applies whole or not at all: a composite's legs (DRIP:
        // income then buy) are consecutive events of one source, and a rejected
        // leg rejects the activity. Save only what its legs can change instead
        // of copying every position's lots.
        for legs in events.chunk_by(|a, b| a.source == b.source) {
            let savepoint = Savepoint::take(&account, legs.iter().copied());
            let reported = run.diagnostics.len();
            #[cfg(debug_assertions)]
            let before = account.clone();
            let mut effects = SideEffects::default();
            let applied = legs
                .iter()
                .try_for_each(|leg| self.apply(leg, &mut account, cache, &mut effects, run));
            #[cfg(debug_assertions)]
            savepoint.check_footprint(&before, &account);
            match applied {
                Ok(()) => {
                    run.disposals.extend(effects.disposals);
                    run.closures.extend(effects.closures);
                    for (group, lots) in effects.cache_inserts {
                        cache.insert(group, lots);
                    }
                    for group in effects.cache_removals {
                        cache.remove(&group);
                    }
                }
                Err(rejection) => {
                    // Nothing the attempt did stays, its warnings included:
                    // only the rejection is reported.
                    savepoint.restore(&mut account);
                    run.diagnostics.truncate(reported);
                    let activity = &legs[0].source;
                    #[cfg(debug_assertions)]
                    debug_assert_eq!(account, before, "rejected {activity} left a trace");
                    // A conversion's arriving row is rejected with it.
                    let arriving = legs.iter().find_map(|leg| match &leg.action {
                        Action::Conversion { arriving, .. } => Some(arriving),
                        _ => None,
                    });
                    run.diagnostics.push(
                        Diagnostic::error(
                            DiagnosticCode::ActivityRejected,
                            activity.as_str(),
                            rejection.message.clone(),
                        )
                        .with_reason(rejection.reason.as_deref().cloned()),
                    );
                    if let Some(arriving) = arriving {
                        run.diagnostics.push(
                            Diagnostic::error(
                                DiagnosticCode::ActivityRejected,
                                arriving.as_str(),
                                rejection.message,
                            )
                            .with_reason(rejection.reason.map(|reason| *reason)),
                        );
                    }
                }
            }
        }
        account
    }

    /// Closes the day once all its activities are applied.
    fn close_day(
        &self,
        mut account: AccountState,
        events: &[&EconomicEvent],
        day: NaiveDate,
        run: &mut RunLog,
    ) -> AccountState {
        // A rejected activity restores its account savepoint, so a day on
        // which every activity was rejected has no state change to close.
        // Recomputing totals here would report diagnostics for pre-existing
        // cash or positions on the rejected activity's date, leaving a trace
        // that does not exist when the activity is absent altogether.
        if events.iter().all(|event| run.rejected(&event.source)) {
            return account;
        }
        // Book costs at acquisition FX of the positions the day's events
        // touched (the others keep theirs: acquisition FX does not move with
        // the day), then the account's total by the same rule as valuation,
        // then cash totals (once per day).
        let touched: BTreeSet<&AssetId> = events
            .iter()
            .filter(|event| !run.rejected(&event.source))
            .flat_map(|event| footprint(event))
            .collect();
        let account_currency = account.currency.as_str().to_string();
        let base = self.base().to_string();
        for (asset, position) in account.positions.iter_mut() {
            if !touched.contains(asset) {
                continue;
            }
            position.cost_basis_account = self.book_cost(position, &account_currency);
            position.cost_basis_base = self.book_cost(position, &base);
        }
        let mut cost_basis = Decimal::ZERO;
        for (asset, position) in &account.positions {
            if position.quantity.is_zero() {
                continue;
            }
            match position_book_cost(
                self.fx,
                position.alternative,
                position.currency.as_str(),
                position.total_cost_basis,
                position.cost_basis_account,
                &account_currency,
                day,
            ) {
                Ok(cost) => cost_basis += cost,
                Err((code, reason)) => run.diagnostics.push(Diagnostic::warning(
                    code,
                    asset.as_str(),
                    format!("{reason}; book cost excluded"),
                )),
            }
        }
        account.cost_basis = cost_basis;
        self.compute_cash_totals(&mut account, day, run);
        account
    }

    fn apply(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        cache: &BTreeMap<String, StagedLots>,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        // A conversion row that does not form a pair changes nothing (rules
        // R7.5).
        if let Some(invalid) = event
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == DiagnosticCode::InvalidConversion)
        {
            return Err(invalid.message.clone().into());
        }
        match &event.action {
            Action::None => {
                if event.kind == ActivityKind::Adjustment {
                    if let Some(diagnostic) = event
                        .diagnostics
                        .iter()
                        .find(|diagnostic| diagnostic.code == DiagnosticCode::UnknownAsset)
                    {
                        return Err(diagnostic.message.clone().into());
                    }
                }
                self.apply_cash_only(event, state, run)
            }
            Action::Trade {
                asset,
                side,
                quantity,
                unit_price,
                intent,
            } => match side {
                Side::Buy => self.buy(
                    event,
                    state,
                    asset,
                    *quantity,
                    *unit_price,
                    *intent,
                    effects,
                    run,
                ),
                Side::Sell => self.sell(
                    event,
                    state,
                    asset,
                    *quantity,
                    *unit_price,
                    *intent,
                    effects,
                    run,
                ),
            },
            Action::SecurityTransfer {
                asset,
                direction,
                quantity,
                unit_price,
                legacy_amount,
                ..
            } => match direction {
                Direction::In => self.transfer_in(
                    event,
                    state,
                    asset,
                    *quantity,
                    *unit_price,
                    *legacy_amount,
                    cache,
                    effects,
                    run,
                ),
                Direction::Out => self.transfer_out(event, state, asset, *quantity, effects, run),
            },
            Action::Split { asset, ratio } => self.split(event, state, asset, *ratio),
            Action::OptionExpiry { asset, quantity } => {
                self.option_expiry(event, state, asset, *quantity, effects, run)
            }
            Action::ReturnOfCapital { asset, amount } => {
                // A cash distribution of capital books its cash first.
                self.apply_cash_only(event, state, run)?;
                self.return_of_capital(event, state, asset, *amount, effects, run)
            }
            Action::NotionalDistribution { asset, amount } => {
                self.notional_distribution(event, state, asset, *amount)
            }
            Action::Conversion {
                from_asset,
                from_quantity,
                to_asset,
                to_quantity,
                arriving,
            } => self.convert(
                event,
                state,
                from_asset,
                *from_quantity,
                to_asset,
                *to_quantity,
                arriving,
                effects,
                run,
            ),
        }
    }

    // ----------------------------------------------------------------- cash

    /// DEPOSIT / WITHDRAWAL / income / charges / cash transfers.
    fn apply_cash_only(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        let Some(cash) = &event.cash else {
            return Ok(());
        };
        if cash.amount.is_zero() && event.contribution == Contribution::None {
            // Charges of zero: no cash change (legacy warns and returns).
            return Ok(());
        }
        self.book_cash(state, event, cash)?;
        if event.contribution == Contribution::CashGross {
            let gross = cash.gross.unwrap_or(Decimal::ZERO);
            let account_currency = state.currency.clone();
            let amount_account =
                self.to_account_currency(gross, event, account_currency.as_str(), run)?;
            let amount_base = self.gross_to_base(gross, event, run);
            state.net_contribution += amount_account;
            state.net_contribution_base += amount_base;
        }
        Ok(())
    }

    fn book_cash(
        &self,
        state: &mut AccountState,
        event: &EconomicEvent,
        cash: &CashEffect,
    ) -> Result<(), ActivityRejection> {
        let (currency, amount) = cash
            .booked(&event.currency, &state.currency)
            .ok_or_else(|| "cash at the supplied rate is outside the kernel range".to_string())?;
        *state.cash.entry(currency.clone()).or_insert(Decimal::ZERO) += amount;
        Ok(())
    }

    /// Legacy `convert_to_account_currency`: explicit rate, else FX on the
    /// activity date, else nothing: an amount in another currency is never
    /// added as if it were the account's (architecture §4.3), only diagnosed.
    fn to_account_currency(
        &self,
        amount: Decimal,
        event: &EconomicEvent,
        account_currency: &str,
        run: &mut RunLog,
    ) -> Result<Decimal, ActivityRejection> {
        let from = event.currency.as_str();
        if from == account_currency {
            return Ok(amount);
        }
        if let Some(rate) = self.explicit_rate(event) {
            return checked(arith::mul(amount, rate), "amount at the supplied rate");
        }
        Ok(
            match self.fx.convert(amount, from, account_currency, event.date) {
                Some(converted) => converted,
                None => {
                    run.no_rate(
                        event.source.as_str(),
                        from,
                        account_currency,
                        event.date,
                        "; net contribution not updated",
                    );
                    Decimal::ZERO
                }
            },
        )
    }

    /// Net-contribution base leg: FX on the activity date, else zero (legacy).
    fn gross_to_base(&self, gross: Decimal, event: &EconomicEvent, run: &mut RunLog) -> Decimal {
        match self
            .fx
            .convert(gross, event.currency.as_str(), self.base(), event.date)
        {
            Some(converted) => converted,
            None => {
                run.no_rate(
                    event.source.as_str(),
                    event.currency.as_str(),
                    self.base(),
                    event.date,
                    "; base contribution not updated",
                );
                Decimal::ZERO
            }
        }
    }

    fn explicit_rate(&self, event: &EconomicEvent) -> Option<Decimal> {
        event.fx_rate
    }

    /// The resolved pair of a transfer leg: only a valid pair moves lots.
    fn pair(&self, event: &EconomicEvent) -> Option<&TransferPair> {
        self.facts.transfer_pairs.pair_for(&event.source)
    }

    /// Whether the fold will still apply the pair's incoming leg, so lots
    /// staged for it are consumed rather than left in every later checkpoint:
    /// its account is projected and it is not dated before the outgoing leg.
    fn incoming_leg_pending(&self, pair: &TransferPair, out_date: NaiveDate) -> bool {
        let projected = self
            .facts
            .accounts
            .get(&pair.in_account)
            .is_some_and(|a| !a.archived && a.tracking != TrackingMode::Holdings);
        projected
            && self
                .event_dates
                .get(pair.transfer_in.as_str())
                .is_some_and(|date| *date >= out_date)
    }

    /// Staged lots in the receiving position's currency. An asset without a
    /// quote currency takes its opening activity's, so the two positions of
    /// a transfer can differ: amounts then convert at each lot's acquisition
    /// rate, and its stored rates scale so its account and base cost stay
    /// the same. No rate rejects the transfer, as it does a trade.
    fn staged_lots_in(
        &self,
        staged: &StagedLots,
        currency: &str,
    ) -> Result<Vec<Lot>, ActivityRejection> {
        let from = staged.currency.as_str();
        if from == currency || from.is_empty() || currency.is_empty() {
            return Ok(staged.lots.clone());
        }
        staged
            .lots
            .iter()
            .map(|lot| {
                let rate = self
                    .fx
                    .rate(from, currency, lot.acquisition_date)
                    .ok_or_else(|| {
                        ActivityRejection::with_reason(format!(
                            "failed to convert the transferred lots from {from} to {currency} on {}",
                            lot.acquisition_date
                        ), ActivityReason::MissingFxRate { from: from.to_string(), to: currency.to_string(), date: lot.acquisition_date })
                    })?;
                let convert = |amount: Decimal| checked(arith::mul(amount, rate), "transferred lot");
                Ok(Lot {
                    cost_basis: convert(lot.cost_basis)?,
                    acquisition_price: convert(lot.acquisition_price)?,
                    fees: convert(lot.fees)?,
                    original_fees: convert(lot.original_fees)?,
                    taxes: convert(lot.taxes)?,
                    original_taxes: convert(lot.original_taxes)?,
                    fx_rate_to_position: lot
                        .fx_rate_to_position
                        .and_then(|r| arith::mul(r, rate)),
                    fx_rate_to_account: lot.fx_rate_to_account.and_then(|r| arith::div(r, rate)),
                    fx_rate_to_base: lot.fx_rate_to_base.and_then(|r| arith::div(r, rate)),
                    ..lot.clone()
                })
            })
            .collect()
    }

    // --------------------------------------------------------------- trades

    #[allow(clippy::too_many_arguments)]
    fn buy(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        quantity: Decimal,
        unit_price: Decimal,
        intent: Option<Intent>,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        let info = self.asset_facts(asset, &event.currency);
        let close_only = intent == Some(Intent::Close);
        let short_quantity = state
            .positions
            .get(asset)
            .map(negative_effective_abs)
            .unwrap_or(Decimal::ZERO);

        if info.allows_negative_lots && close_only {
            if short_quantity.is_zero() {
                return Err(ActivityRejection::with_reason(
                    format!(
                        "BUY {} is marked POSITION_CLOSE for {asset} but no short position exists",
                        event.source
                    ),
                    ActivityReason::CloseBuyWithoutShortPosition {
                        asset: asset.to_string(),
                    },
                ));
            }
            if quantity > short_quantity {
                return Err(format!("BUY {} is marked POSITION_CLOSE for {quantity} units of {asset} but only {short_quantity} are short", event.source).into());
            }
        }
        if info.requires_explicit_short_intent {
            if close_only && short_quantity.is_zero() {
                return Err(ActivityRejection::with_reason(
                    format!(
                        "BUY {} is marked POSITION_CLOSE for {asset} but no short position exists",
                        event.source
                    ),
                    ActivityReason::CloseBuyWithoutShortPosition {
                        asset: asset.to_string(),
                    },
                ));
            }
            if !close_only && short_quantity > Decimal::ZERO {
                return Err(format!(
                    "BUY {} would reduce short {asset} without Buy to Cover intent",
                    event.source
                )
                .into());
            }
        }

        let account_currency = state.currency.clone();
        let account_id = state.account.clone();
        let position = self.position_mut(state, asset, &info, event);
        let position_currency = position.currency.clone();
        let gross_abs = event
            .cash
            .as_ref()
            .and_then(|c| c.gross)
            .map(|g| g.abs())
            .unwrap_or(Decimal::ZERO);
        let lot_unit_price =
            effective_unit_price(quantity, gross_abs, unit_price, info.contract_multiplier)?;
        let (price, fee, tax, fx_used) = self.to_position_currency(
            lot_unit_price,
            event.charges.fee,
            event.charges.tax,
            event,
            position_currency.as_str(),
            account_currency.as_str(),
        )?;
        let book = self.lot_book_basis(
            event,
            position_currency.as_str(),
            account_currency.as_str(),
            run,
        );
        let mut cash_quantity = quantity;

        if info.allows_negative_lots && (!info.requires_explicit_short_intent || close_only) {
            let closed = self.close_then_open(
                Side::Buy,
                event,
                &account_id,
                asset,
                position,
                quantity,
                (price, fee, tax, fx_used),
                !close_only,
                Some(&book),
                account_currency.as_str(),
                effects,
                run,
            )?;
            if info.requires_explicit_short_intent {
                cash_quantity = closed;
            }
        } else {
            add_lot(
                position,
                event.id.as_str().to_string(),
                quantity,
                price,
                fee,
                tax,
                event,
                fx_used,
                &book,
            )?;
        }

        if let Some(cash) = &event.cash {
            let amount = proportional(cash.amount, cash_quantity, quantity)?;
            let effect = CashEffect {
                amount,
                gross: cash.gross,
                booking: cash.booking,
            };
            self.book_cash(state, event, &effect)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn sell(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        quantity: Decimal,
        unit_price: Decimal,
        intent: Option<Intent>,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        let info = self.asset_facts(asset, &event.currency);
        let close_only = intent == Some(Intent::Close);
        let open_short = intent == Some(Intent::Open);
        if info.allows_negative_lots && close_only {
            let long_quantity = state
                .positions
                .get(asset)
                .map(positive_effective)
                .unwrap_or(Decimal::ZERO);
            if long_quantity.is_zero() {
                return Err(format!(
                    "SELL {} is marked POSITION_CLOSE for {asset} but no long position exists",
                    event.source
                )
                .into());
            }
            if quantity > long_quantity {
                return Err(format!("SELL {} is marked POSITION_CLOSE for {quantity} units of {asset} but only {long_quantity} are long", event.source).into());
            }
        }
        if info.requires_explicit_short_intent {
            let existing = state
                .positions
                .get(asset)
                .map(|p| p.quantity)
                .unwrap_or(Decimal::ZERO);
            if open_short && existing > Decimal::ZERO {
                return Err(format!(
                    "SELL {} is marked POSITION_OPEN for {asset} while a long position exists",
                    event.source
                )
                .into());
            }
            if !open_short && existing < Decimal::ZERO {
                return Err(ActivityRejection::with_reason(
                    format!(
                        "SELL {} would increase short {asset} without Sell Short intent",
                        event.source
                    ),
                    ActivityReason::SellShortIntentRequired {
                        asset: asset.to_string(),
                    },
                ));
            }
        }

        let account_currency = state.currency.clone();
        let account_id = state.account.clone();
        if let Some(cash) = &event.cash {
            self.book_cash(state, event, cash)?;
        }
        let total_proceeds = event
            .cash
            .as_ref()
            .map(|c| c.amount)
            .unwrap_or(Decimal::ZERO);

        if info.allows_negative_lots && (!info.requires_explicit_short_intent || open_short) {
            let position = self.position_mut(state, asset, &info, event);
            let position_currency = position.currency.clone();
            let gross_abs = event
                .cash
                .as_ref()
                .and_then(|c| c.gross)
                .map(|g| g.abs())
                .unwrap_or(Decimal::ZERO);
            let lot_unit_price =
                effective_unit_price(quantity, gross_abs, unit_price, info.contract_multiplier)?;
            let priced = self.to_position_currency(
                lot_unit_price,
                event.charges.fee,
                event.charges.tax,
                event,
                position_currency.as_str(),
                account_currency.as_str(),
            )?;
            self.close_then_open(
                Side::Sell,
                event,
                &account_id,
                asset,
                position,
                quantity,
                priced,
                !close_only,
                None,
                account_currency.as_str(),
                effects,
                run,
            )?;
            return Ok(());
        }

        if let Some(position) = state.positions.get_mut(asset) {
            let position_currency = position.currency.clone();
            let proceeds = self.activity_amount_to_position_currency(
                total_proceeds,
                event,
                position_currency.as_str(),
                account_currency.as_str(),
            )?;
            let reduction = self.relieve_lots(
                &account_id,
                account_currency.as_str(),
                event,
                position,
                quantity,
                false,
            )?;
            // The proceeds belong to every unit sold: units beyond the
            // position have no lot, so only their share of the proceeds is
            // realised against the lots that were held.
            let proceeds = proportional(proceeds, reduction.quantity_reduced, quantity)?;
            self.record_reduction(
                &account_id,
                asset,
                event,
                &reduction,
                Proceeds::sale(proceeds),
                &position_currency,
                effects,
                run,
            )?;
            report_shortfall(
                event,
                "SELL",
                asset,
                quantity,
                reduction.quantity_reduced,
                run,
            );
        } else {
            run.diagnostics.push(
                Diagnostic::warning(
                    DiagnosticCode::NoPositionToReduce,
                    event.source.as_str(),
                    format!("SELL of non-existent position {asset}; cash effect only"),
                )
                .with_reason(Some(ActivityReason::SellWithoutPosition {
                    asset: asset.to_string(),
                })),
            );
        }
        Ok(())
    }

    /// The part of a trade that closes the other side, then the part that
    /// opens its own: a BUY covers shorts then opens long, a SELL closes
    /// longs then opens short, the charges split between the two by
    /// quantity. `book` is the lot basis when the caller has it; otherwise it
    /// is worked out only if a lot opens. Returns the quantity closed.
    #[allow(clippy::too_many_arguments)]
    fn close_then_open(
        &self,
        side: Side,
        event: &EconomicEvent,
        account_id: &AccountId,
        asset: &AssetId,
        position: &mut Position,
        quantity: Decimal,
        (price, fee, tax, fx_used): (Decimal, Decimal, Decimal, Option<Decimal>),
        open: bool,
        book: Option<&BookBasis>,
        account_currency: &str,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<Decimal, ActivityRejection> {
        let position_currency = position.currency.clone();
        let other_side = match side {
            Side::Buy => negative_effective_abs(position),
            Side::Sell => positive_effective(position),
        };
        let close_quantity = quantity.min(other_side);
        let open_quantity = quantity - close_quantity;
        if close_quantity > Decimal::ZERO {
            let close_fee = proportional(fee, close_quantity, quantity)?;
            let close_tax = proportional(tax, close_quantity, quantity)?;
            // Covering costs the price plus charges; selling brings it in
            // less them.
            let (amount, reduction) = match side {
                Side::Buy => (
                    checked(arith::mul(close_quantity, price), "cover cost")?
                        + close_fee
                        + close_tax,
                    self.relieve_lots(
                        account_id,
                        account_currency,
                        event,
                        position,
                        close_quantity,
                        true,
                    )?,
                ),
                Side::Sell => (
                    checked(arith::mul(close_quantity, price), "sale proceeds")?
                        - close_fee
                        - close_tax,
                    self.relieve_lots(
                        account_id,
                        account_currency,
                        event,
                        position,
                        close_quantity,
                        false,
                    )?,
                ),
            };
            self.record_reduction(
                account_id,
                asset,
                event,
                &reduction,
                Proceeds::sale(amount),
                &position_currency,
                effects,
                run,
            )?;
        }
        if open_quantity > Decimal::ZERO && open {
            let open_fee = proportional(fee, open_quantity, quantity)?;
            let open_tax = proportional(tax, open_quantity, quantity)?;
            let lot_id = if close_quantity > Decimal::ZERO {
                format!("{}:open", event.id)
            } else {
                event.id.as_str().to_string()
            };
            let computed;
            let book = match book {
                Some(book) => book,
                None => {
                    computed = self.lot_book_basis(
                        event,
                        position_currency.as_str(),
                        account_currency,
                        run,
                    );
                    &computed
                }
            };
            let signed = match side {
                Side::Buy => open_quantity,
                Side::Sell => -open_quantity,
            };
            open_lot_signed(
                position, lot_id, signed, price, open_fee, open_tax, event, fx_used, book, true,
            )?;
        }
        Ok(close_quantity)
    }

    // ------------------------------------------------------------ transfers

    /// A lot of `units` at the transfer's own price (`quantity` x
    /// `unit_price` x the multiplier, else its legacy amount, per unit): what
    /// the receiver books for units nothing staged. `fee` is the charge the
    /// lot carries.
    #[allow(clippy::too_many_arguments)]
    fn transfer_lot(
        &self,
        event: &EconomicEvent,
        info: &AssetFacts,
        units: Decimal,
        quantity: Decimal,
        unit_price: Decimal,
        legacy_amount: Option<Decimal>,
        position_currency: &str,
        account_currency: &str,
        run: &mut RunLog,
    ) -> Result<Lot, ActivityRejection> {
        let compiled_basis = {
            let price_basis = checked(
                arith::product(&[quantity, unit_price, info.contract_multiplier]),
                "transferred basis",
            )?;
            if !price_basis.is_zero() {
                price_basis
            } else if !quantity.is_zero() {
                legacy_amount.unwrap_or(Decimal::ZERO).abs()
            } else {
                Decimal::ZERO
            }
        };
        let lot_unit_price = if quantity.is_zero() {
            Decimal::ZERO
        } else {
            checked(
                arith::div(compiled_basis, quantity),
                "transferred unit price",
            )?
        };
        let (price, _fee, _tax, fx_used) = self.to_position_currency(
            lot_unit_price,
            Decimal::ZERO,
            Decimal::ZERO,
            event,
            position_currency,
            account_currency,
        )?;
        let book = self.lot_book_basis(event, position_currency, account_currency, run);
        new_lot(
            event.id.as_str().to_string(),
            units,
            price,
            Decimal::ZERO,
            Decimal::ZERO,
            event,
            fx_used,
            &book,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer_in(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        quantity: Decimal,
        unit_price: Decimal,
        legacy_amount: Option<Decimal>,
        cache: &BTreeMap<String, StagedLots>,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        if let Some(cash) = &event.cash {
            if !cash.amount.is_zero() {
                *state
                    .cash
                    .entry(event.currency.clone())
                    .or_insert(Decimal::ZERO) += cash.amount;
            }
        }
        let info = self.asset_facts(asset, &event.currency);
        let account_currency = state.currency.clone();
        let account_id = state.account.clone();
        let base = self.base().to_string();
        let position = self.position_mut(state, asset, &info, event);
        let position_currency = position.currency.clone();
        let paired_group = self.pair(event).map(|pair| pair.group_id.clone());
        let cached = match paired_group.as_deref().and_then(|g| cache.get(g)) {
            Some(staged) => Some(self.staged_lots_in(staged, position_currency.as_str())?),
            None => None,
        };
        let paired = cached.is_some();

        // The receiver books what its own activity says arrived: the lots
        // the sender staged and, at the transfer's own price, the units the
        // sender did not hold (its history starts after it acquired them) or,
        // with nothing staged, all of them.
        let mut lots = cached.unwrap_or_default();
        let incoming_negative = lots
            .iter()
            .find(|lot| !lot.quantity.is_zero())
            .map(|lot| lot.quantity.is_sign_negative())
            .unwrap_or(false);
        let staged_abs: Decimal = lots.iter().map(|l| l.effective_quantity().abs()).sum();
        // A shortfall below the fold's dust (a split's rounding) is none. A
        // short arrives in full too, the lacked units as a short (rules R2.5).
        let missing = if !is_significant(quantity - staged_abs) {
            Decimal::ZERO
        } else {
            (quantity - staged_abs).max(Decimal::ZERO)
        };
        if missing > Decimal::ZERO {
            lots.push(self.transfer_lot(
                event,
                &info,
                if incoming_negative { -missing } else { missing },
                quantity,
                unit_price,
                legacy_amount,
                position_currency.as_str(),
                account_currency.as_str(),
                run,
            )?);
        }
        let incoming_abs = staged_abs + missing;

        // Units arriving into the opposite position cover it first
        // (NOM-TXF-04); only the rest opens lots.
        let resident_opposite = if incoming_negative {
            positive_effective(position)
        } else {
            negative_effective_abs(position)
        };
        let cover_abs = if info.allows_negative_lots {
            incoming_abs.min(resident_opposite)
        } else {
            Decimal::ZERO
        };
        let (to_add, cover) = if cover_abs > Decimal::ZERO {
            let (cover_lots, residual) =
                split_for_cover(&lots, cover_abs, self.method(&account_id))?;
            // A rest below the fold's dust (a split's rounding: the covered
            // position held 0.999…9 units) opens nothing, as a shortfall
            // below it is none: a lot that small could never be closed, and
            // the position would hold both signs (I5).
            let rest: Decimal = residual.iter().map(|l| l.effective_quantity().abs()).sum();
            let residual = if is_significant(rest) {
                residual
            } else {
                Vec::new()
            };
            let cover_proceeds: Decimal = cover_lots
                .iter()
                .map(|l| l.cost_basis)
                .sum::<Decimal>()
                .abs();
            // Delivered units carry their own cost in base, at the rates they
            // were acquired at, as the lots they open do (rules R2.4).
            let cover_proceeds_base = self
                .historical_base_cost(&cover_lots, position_currency.as_str())
                .map(|total| total.abs());
            let reduction = if incoming_negative {
                self.relieve_lots(
                    &account_id,
                    account_currency.as_str(),
                    event,
                    position,
                    cover_abs,
                    false,
                )?
            } else {
                self.relieve_lots(
                    &account_id,
                    account_currency.as_str(),
                    event,
                    position,
                    cover_abs,
                    true,
                )?
            };
            (
                residual,
                Some((reduction, cover_proceeds, cover_proceeds_base)),
            )
        } else {
            (lots, None)
        };
        let opening_base: Vec<_> = to_add
            .iter()
            .map(|lot| self.lot_book_cost(lot, position_currency.as_str(), self.base()))
            .collect();
        let cost_basis_asset = add_transferred_lots(
            position,
            event.id.as_str(),
            &to_add,
            &opening_base,
            info.allows_negative_lots,
        )?;
        // The leg's whole fee, paid from cash, goes into the lots it opens,
        // after any cover; a leg that opens none capitalises nothing (rules
        // R2.4). An unpaired leg's net contribution includes it, as its
        // units' cost; a paired leg's moves by the carried basis alone, so
        // the pair still nets to zero at portfolio scope (I7).
        let fee = if event.charges.fee.is_zero() {
            Decimal::ZERO
        } else {
            self.to_position_currency(
                Decimal::ZERO,
                event.charges.fee,
                Decimal::ZERO,
                event,
                position_currency.as_str(),
                account_currency.as_str(),
            )?
            .1
        };
        if !paired && !fee.is_zero() {
            capitalize_fee(position, &event.id, fee, info.allows_negative_lots, self.fx)?;
        }
        let added_lots: Vec<Lot> = position
            .lots
            .iter()
            .filter(|lot| lot.source_event.as_ref() == Some(&event.id))
            .cloned()
            .collect();
        if let (true, Some(g)) = (paired, paired_group.as_deref()) {
            if cover_abs.is_zero() && added_lots.is_empty() {
                // Rejected whole, so the fee is not paid either; the lots
                // stay cached.
                return Err(format!("TRANSFER_IN booked none of the cached lots for {asset} (negative lots not allowed); cache kept").into());
            }
            effects.cache_removals.push(g.to_string());
        }

        if let Some((reduction, cover_proceeds, cover_proceeds_base)) = cover {
            self.record_reduction(
                &account_id,
                asset,
                event,
                &reduction,
                Proceeds::Shared {
                    local: cover_proceeds,
                    base: cover_proceeds_base,
                },
                &position_currency,
                effects,
                run,
            )?;
            if !position_currency.as_str().is_empty() {
                let removed_account = self.lots_cost_basis_in(
                    &reduction.removed_lots,
                    position_currency.as_str(),
                    account_currency.as_str(),
                    event.date,
                    event,
                    run,
                );
                let removed_base = self.lots_cost_basis_in(
                    &reduction.removed_lots,
                    position_currency.as_str(),
                    &base,
                    event.date,
                    event,
                    run,
                );
                state.net_contribution -= removed_account;
                state.net_contribution_base -= removed_base;
            }
        }

        let cost_basis_account = if added_lots.is_empty() {
            self.position_amount_to_account_currency(
                cost_basis_asset,
                position_currency.as_str(),
                event,
                account_currency.as_str(),
                run,
            )
        } else {
            self.lots_cost_basis_in(
                &added_lots,
                position_currency.as_str(),
                account_currency.as_str(),
                event.date,
                event,
                run,
            )
        };
        let cost_basis_base = if added_lots.is_empty() {
            match self.fx.convert(
                cost_basis_asset,
                position_currency.as_str(),
                &base,
                event.date,
            ) {
                Some(converted) => converted,
                None => {
                    run.diagnostics.push(Diagnostic::warning(
                        DiagnosticCode::FxUnavailable,
                        event.source.as_str(),
                        "no rate for the transferred basis to base; base contribution not updated",
                    ));
                    Decimal::ZERO
                }
            }
        } else {
            self.lots_cost_basis_in(
                &added_lots,
                position_currency.as_str(),
                &base,
                event.date,
                event,
                run,
            )
        };
        state.net_contribution += cost_basis_account;
        state.net_contribution_base += cost_basis_base;

        if paired && !fee.is_zero() {
            if let Some(position) = state.positions.get_mut(asset) {
                capitalize_fee(position, &event.id, fee, info.allows_negative_lots, self.fx)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer_out(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        quantity: Decimal,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        if let Some(cash) = &event.cash {
            if !cash.amount.is_zero() {
                *state
                    .cash
                    .entry(event.currency.clone())
                    .or_insert(Decimal::ZERO) += cash.amount;
            }
        }
        let account_currency = state.currency.clone();
        let account_id = state.account.clone();
        let base = self.base().to_string();
        let Some(position) = state.positions.get_mut(asset) else {
            run.diagnostics.push(Diagnostic::warning(
                DiagnosticCode::NoPositionToReduce,
                event.source.as_str(),
                format!("TRANSFER_OUT of non-existent position {asset}; fee applied only"),
            ));
            return Ok(());
        };
        let position_currency = position.currency.clone();
        let short = position.quantity.is_sign_negative();
        let reduction = if short {
            self.relieve_lots(
                &account_id,
                account_currency.as_str(),
                event,
                position,
                quantity,
                true,
            )?
        } else {
            self.relieve_lots(
                &account_id,
                account_currency.as_str(),
                event,
                position,
                quantity,
                false,
            )?
        };
        self.record_reduction(
            &account_id,
            asset,
            event,
            &reduction,
            Proceeds::AtCost,
            &position_currency,
            effects,
            run,
        )?;
        report_shortfall(
            event,
            "TRANSFER_OUT",
            asset,
            quantity,
            reduction.quantity_reduced,
            run,
        );
        if !position_currency.as_str().is_empty() {
            let removed_account = self.lots_cost_basis_in(
                &reduction.removed_lots,
                position_currency.as_str(),
                account_currency.as_str(),
                event.date,
                event,
                run,
            );
            let removed_base = self.lots_cost_basis_in(
                &reduction.removed_lots,
                position_currency.as_str(),
                &base,
                event.date,
                event,
                run,
            );
            state.net_contribution -= removed_account;
            state.net_contribution_base -= removed_base;
        }
        if let Some(pair) = self.pair(event) {
            if !reduction.removed_lots.is_empty() && self.incoming_leg_pending(pair, event.date) {
                effects.cache_inserts.push((
                    pair.group_id.clone(),
                    StagedLots {
                        currency: position_currency.clone(),
                        lots: reduction.removed_lots,
                    },
                ));
            }
        }
        Ok(())
    }

    // ----------------------------------------------------- corporate actions

    /// A conversion (rules R7.5): relieves `from_quantity` of `from_asset` by
    /// the account's method at cost, and opens each relieved lot as
    /// `to_asset` at the ratio of the units, keeping its cost, charges,
    /// acquisition and rates. No cash, contribution or flow. Rejected whole
    /// unless the account holds the units long, does not hold `to_asset`
    /// short, keeps both in one currency and records no split of either that
    /// day.
    #[allow(clippy::too_many_arguments)]
    fn convert(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        from_asset: &AssetId,
        from_quantity: Decimal,
        to_asset: &AssetId,
        to_quantity: Decimal,
        arriving: &ActivityId,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        let account_id = state.account.clone();
        let account_currency = state.currency.clone();
        for asset in [from_asset, to_asset] {
            if self
                .split_days
                .contains(&(account_id.clone(), asset.clone(), event.date))
            {
                return Err(format!(
                    "the account records a split of {asset} on {}, the day of the conversion",
                    event.date
                )
                .into());
            }
        }
        let Some(from_position) = state.positions.get(from_asset) else {
            return Err(format!("the account holds no {from_asset} to convert").into());
        };
        let from_currency = from_position.currency.clone();
        if from_position.quantity < from_quantity - QUANTITY_THRESHOLD {
            return Err(ActivityRejection::with_reason(
                format!(
                    "the account holds {} {from_asset}, fewer than the {} that leave",
                    from_position.quantity.normalize(),
                    from_quantity.normalize()
                ),
                ActivityReason::ConversionInsufficientHoldings {
                    asset: from_asset.to_string(),
                    requested: from_quantity.normalize().to_string(),
                    held: from_position.quantity.normalize().to_string(),
                },
            ));
        }
        let info = self.asset_facts(to_asset, &from_currency);
        let to_currency = match state.positions.get(to_asset) {
            Some(position) if position.lots.iter().any(|lot| lot.quantity < Decimal::ZERO) => {
                return Err(format!("the account holds {to_asset} short").into());
            }
            Some(position) => position.currency.clone(),
            None => info
                .quote_currency
                .clone()
                .unwrap_or_else(|| from_currency.clone()),
        };
        if to_currency != from_currency {
            return Err(ActivityRejection::with_reason(format!(
                "{from_asset} is held in {from_currency} and {to_asset} in {to_currency}; a conversion keeps one currency"
            ), ActivityReason::ConversionCurrencyMismatch { from_asset: from_asset.to_string(), from_currency: from_currency.to_string(), to_asset: to_asset.to_string(), to_currency: to_currency.to_string() }));
        }
        // A position holds no fewer units: fewer leaving could relieve nothing,
        // and fewer arriving would drop the lots' cost.
        for (asset, units) in [(from_asset, from_quantity), (to_asset, to_quantity)] {
            if !is_significant(units) {
                return Err(format!(
                    "{} {asset} is less than the smallest quantity a position holds",
                    units.normalize()
                )
                .into());
            }
        }

        let from_position = state
            .positions
            .get_mut(from_asset)
            .ok_or_else(|| format!("the account holds no {from_asset} to convert"))?;
        let reduction = self.relieve_lots(
            &account_id,
            account_currency.as_str(),
            event,
            from_position,
            from_quantity,
            false,
        )?;
        if is_significant(from_quantity - reduction.quantity_reduced) {
            return Err(format!(
                "only {} of the {} {from_asset} could be relieved",
                reduction.quantity_reduced.normalize(),
                from_quantity.normalize()
            )
            .into());
        }
        self.record_reduction(
            &account_id,
            from_asset,
            event,
            &reduction,
            Proceeds::AtCost,
            &from_currency,
            effects,
            run,
        )?;

        // Each relieved lot opens as the arriving asset: its units after
        // splits times the ratio, its price per unit divided alike, the rest
        // as it was. The last lot takes the rounding.
        let ratio = checked(arith::div(to_quantity, from_quantity), "conversion ratio")?;
        let count = reduction.removed_lots.len();
        let mut opened = Decimal::ZERO;
        let mut lots = Vec::with_capacity(count);
        for (index, lot) in reduction.removed_lots.iter().enumerate() {
            let factor = checked(arith::mul(lot.split_ratio, ratio), "conversion factor")?;
            let units = if index + 1 == count {
                to_quantity - opened
            } else {
                checked(arith::mul(lot.quantity, factor), "converted units")?
            };
            if units <= Decimal::ZERO {
                return Err(format!(
                    "the conversion of {from_asset} into {to_asset} opens no units for a lot"
                )
                .into());
            }
            opened += units;
            lots.push(Lot {
                quantity: units,
                original_quantity: units,
                acquisition_price: checked(
                    arith::div(lot.acquisition_price, factor),
                    "converted price",
                )?,
                split_ratio: Decimal::ONE,
                ..lot.clone()
            });
        }
        let opening_base: Vec<_> = lots
            .iter()
            .map(|lot| self.lot_book_cost(lot, to_currency.as_str(), self.base()))
            .collect();
        let info = AssetFacts {
            quote_currency: Some(to_currency),
            ..info
        };
        let to_position = self.position_mut(state, to_asset, &info, event);
        add_transferred_lots(
            to_position,
            arriving.as_str(),
            &lots,
            &opening_base,
            info.allows_negative_lots,
        )?;
        Ok(())
    }

    fn split(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        ratio: Decimal,
    ) -> Result<(), ActivityRejection> {
        let Some(position) = state.positions.get_mut(asset) else {
            return Ok(());
        };
        let policy = &self.facts.policy;
        for lot in &mut position.lots {
            if lot.acquisition.with_timezone(&policy.timezone).date_naive() < event.date {
                let split_ratio = checked(arith::mul(lot.split_ratio, ratio), "split ratio")?;
                // Keeps `Lot::effective_quantity` in range for every later read.
                checked(
                    arith::mul(lot.quantity, split_ratio),
                    "split-adjusted quantity",
                )?;
                lot.split_ratio = split_ratio;
            }
        }
        let allows_negative = position.lots.iter().any(|lot| lot.quantity < Decimal::ZERO);
        recalculate_aggregates(position, allows_negative)
    }

    fn option_expiry(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        quantity: Decimal,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        // An expiry ends an option contract. Booked against a stock it would
        // remove shares at zero proceeds, so it changes nothing instead. An
        // untyped asset may be a legacy option and still books.
        if self.asset_facts(asset, &event.currency).instrument == InstrumentClass::NotOption {
            return Err(ActivityRejection::with_reason(
                format!(
                    "OPTION_EXPIRY {} names {asset}, which is not an option contract",
                    event.source
                ),
                ActivityReason::OptionExpiryNotOption {
                    asset: asset.to_string(),
                },
            ));
        }
        let account_id = state.account.clone();
        let account_currency = state.currency.clone();
        let Some(position) = state.positions.get_mut(asset) else {
            run.diagnostics.push(Diagnostic::warning(
                DiagnosticCode::NoPositionToReduce,
                event.source.as_str(),
                format!("OPTION_EXPIRY: no position for {asset}; ignored"),
            ));
            return Ok(());
        };
        let position_currency = position.currency.clone();
        let reduction = if position.quantity < Decimal::ZERO {
            self.relieve_lots(
                &account_id,
                account_currency.as_str(),
                event,
                position,
                quantity,
                true,
            )?
        } else {
            self.relieve_lots(
                &account_id,
                account_currency.as_str(),
                event,
                position,
                quantity,
                false,
            )?
        };
        self.record_reduction(
            &account_id,
            asset,
            event,
            &reduction,
            Proceeds::sale(Decimal::ZERO),
            &position_currency,
            effects,
            run,
        )?;
        report_shortfall(
            event,
            "OPTION_EXPIRY",
            asset,
            quantity,
            reduction.quantity_reduced,
            run,
        );
        Ok(())
    }

    /// The position's long lots and their units after splits, spread over
    /// which a cost basis adjustment moves every unit's cost alike (rules
    /// R7.4), and the units held. `None` when the account holds no units of
    /// the asset.
    fn long_units(
        state: &AccountState,
        asset: &AssetId,
    ) -> Option<(Vec<usize>, Vec<Decimal>, Decimal)> {
        let position = state.positions.get(asset)?;
        let held = positive_effective(position);
        if !is_significant(held) {
            return None;
        }
        let long: Vec<usize> = (0..position.lots.len())
            .filter(|i| position.lots[*i].quantity > Decimal::ZERO)
            .collect();
        let units = long
            .iter()
            .map(|i| position.lots[*i].effective_quantity())
            .collect();
        Some((long, units, held))
    }

    /// An adjustment's amount (activity currency) in the position, account
    /// and base currency: in the position's as a trade converts, in the
    /// others as [`Self::adjustment_in`] does; `None` for a currency no rate
    /// reaches. The position's own currency always takes the position amount.
    fn adjustment_amounts(
        &self,
        event: &EconomicEvent,
        state: &AccountState,
        position_currency: &Currency,
        amount: Decimal,
    ) -> Result<(Decimal, Option<Decimal>, Option<Decimal>), ActivityRejection> {
        let account_currency = &state.currency;
        let (in_position, ..) = in_position_currency(
            self.fx,
            event,
            [amount, Decimal::ZERO, Decimal::ZERO],
            position_currency.as_str(),
            account_currency.as_str(),
        )?;
        let in_target = |target: &str| {
            if target == position_currency.as_str() {
                Some(in_position)
            } else {
                self.adjustment_in(event, amount, target, account_currency)
                    .ok()
            }
        };
        Ok((
            in_position,
            in_target(account_currency.as_str()),
            in_target(self.base()),
        ))
    }

    /// RETURN_OF_CAPITAL (rules R7.4): capital paid back reduces the cost
    /// basis as a disposal of no units would. Under WAC all long lots form
    /// one basis pool, even when their provenance keeps them separate;
    /// otherwise each long lot takes its units' share. Each currency's
    /// combined cost falls by the amount at the distribution day's rate in the
    /// account and base currency (the CRA converts the ACB at the rate in
    /// effect when a return of capital is received); the purchase's price,
    /// charges and acquisition rates stay. Within the basis nothing is
    /// realized. Beyond it, in either currency, the basis goes to zero and
    /// the excess is a capital gain, recorded as a disposal with no units.
    /// With no units left, the whole amount is one, on the lot the last
    /// disposal closed; an account that never held the asset rejects it.
    fn return_of_capital(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        amount: Decimal,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        if amount.is_zero() {
            return Err(ActivityRejection::with_reason(
                "a return of capital needs an amount".to_string(),
                ActivityReason::ReturnOfCapitalAmountRequired,
            ));
        }
        let account = state.account.clone();
        let account_currency = state.currency.clone();
        let base = self.facts.policy.base_currency.clone();
        if self.method(&account) == CostBasisMethod::Wac {
            if let Some(position) = state.positions.get_mut(asset) {
                self.pool_lots(&account, account_currency.as_str(), event, position, false)?;
            }
        }
        let Some(position_currency) = state.positions.get(asset).map(|p| p.currency.clone()) else {
            return Err(format!("return of capital of {asset} with no units held").into());
        };
        let (in_position, in_account, in_base) =
            self.adjustment_amounts(event, state, &position_currency, amount)?;
        let disposal_rate = self
            .fx
            .rate(position_currency.as_str(), base.as_str(), event.date)
            .unwrap_or(Decimal::ZERO);
        if in_base.is_none() {
            run.diagnostics.push(Diagnostic::warning(
                DiagnosticCode::FxUnavailable,
                event.source.as_str(),
                "return of capital FX to base missing; base attribution recorded as zero",
            ));
        }
        // A disposal with no units: the amount paid back and the basis it
        // recovered.
        let gain = |lot_id: &str,
                    k: usize,
                    proceeds: Decimal,
                    proceeds_base: Option<Decimal>,
                    cost: Decimal,
                    cost_base: Option<Decimal>| {
            let stored_proceeds = proceeds.round_dp(STORED_PRECISION);
            let stored_cost = cost.round_dp(STORED_PRECISION);
            let stored_proceeds_base = proceeds_base.unwrap_or_default().round_dp(STORED_PRECISION);
            let stored_cost_base = cost_base.unwrap_or_default().round_dp(STORED_PRECISION);
            LotDisposal {
                id: format!("{}:{lot_id}:{k}", event.id),
                lot_id: lot_id.to_string(),
                account: account.clone(),
                asset: asset.clone(),
                event: event.id.clone(),
                date: event.date,
                quantity: Decimal::ZERO,
                proceeds: stored_proceeds,
                cost_basis: stored_cost,
                realized_pnl: (stored_proceeds - stored_cost).round_dp(STORED_PRECISION),
                proceeds_base: stored_proceeds_base,
                cost_basis_base: stored_cost_base,
                proceeds_base_known: proceeds_base.is_some(),
                cost_basis_base_known: cost_base.is_some(),
                realized_pnl_base: if proceeds_base.is_some() && cost_base.is_some() {
                    (stored_proceeds_base - stored_cost_base).round_dp(STORED_PRECISION)
                } else {
                    Decimal::ZERO
                },
                currency: position_currency.clone(),
                fx_rate_to_base: disposal_rate,
            }
        };

        let Some((long, units, held)) = Self::long_units(state, asset) else {
            let closed = state
                .positions
                .get(asset)
                .and_then(|p| p.last_closed_lot.clone())
                .ok_or_else(|| format!("return of capital of {asset} with no units held"))?;
            effects.disposals.push(gain(
                &closed,
                0,
                in_position,
                in_base,
                Decimal::ZERO,
                Some(Decimal::ZERO),
            ));
            return Ok(());
        };
        // Some WAC lots must stay apart to preserve transfer and split
        // history. Their basis is still one pool: recover it by cost, then
        // spread only the excess by units. Each currency has its own pool.
        let position = &state.positions[asset];
        let spread = |total: Decimal, target: &str| {
            if self.method(&account) == CostBasisMethod::Wac {
                let costs: Option<Vec<_>> = long
                    .iter()
                    .map(|&index| {
                        self.lot_book_cost(
                            &position.lots[index],
                            position_currency.as_str(),
                            target,
                        )
                        .map(|cost| cost.max(Decimal::ZERO))
                    })
                    .collect();
                if let Some(costs) = costs {
                    return spread_return_of_capital(total, &costs, &units, held);
                }
            }
            // Without a complete pool in this currency, keep the existing
            // per-lot fallback and its missing-FX diagnostics.
            spread_by_units(total, &units, held)
        };
        let shares = spread(in_position, position_currency.as_str())?;
        let to_account = in_account
            .map(|total| spread(total, account_currency.as_str()))
            .transpose()?;
        let to_base = in_base
            .map(|total| spread(total, base.as_str()))
            .transpose()?;
        let Some(position) = state.positions.get_mut(asset) else {
            return Ok(());
        };
        for (k, &index) in long.iter().enumerate() {
            let book = |target: &str| {
                self.lot_book_cost(&position.lots[index], position_currency.as_str(), target)
            };
            let (book_account, book_base) = (book(account_currency.as_str()), book(base.as_str()));
            let lot = &mut position.lots[index];
            let cost = lot.cost_basis;
            let share = shares[k];
            let relieved = share.min(cost.max(Decimal::ZERO));
            lot.cost_basis = cost - relieved;
            // The book cost falls by the share at the day's rate, at most to
            // zero; with no day's rate, in proportion to the cost.
            let reduce = |book: Decimal, share: Option<Decimal>| match share {
                Some(share) => share.min(book.max(Decimal::ZERO)),
                None if cost.is_zero() => Decimal::ZERO,
                None => proportional(book, relieved, cost).unwrap_or(book),
            };
            let account_share = to_account.as_ref().map(|s| s[k]);
            let base_share = to_base.as_ref().map(|s| s[k]);
            if let Some(book) = book_account {
                let relieved_account = reduce(book, account_share);
                store_book_cost(
                    lot,
                    &account_currency,
                    &position_currency,
                    true,
                    book - relieved_account,
                );
            }
            let relieved_base = book_base.map(|book| {
                let relieved_base = reduce(book, base_share);
                store_book_cost(lot, &base, &position_currency, false, book - relieved_base);
                relieved_base
            });
            let realized = share - relieved;
            let realized_base = match (base_share, relieved_base) {
                (Some(share), Some(relieved)) => share - relieved,
                _ => Decimal::ZERO,
            };
            if realized.round_dp(STORED_PRECISION).is_zero()
                && realized_base.round_dp(STORED_PRECISION).is_zero()
            {
                continue;
            }
            effects
                .disposals
                .push(gain(&lot.id, k, share, base_share, relieved, relieved_base));
        }
        let allows_negative = position.lots.iter().any(|l| l.quantity < Decimal::ZERO);
        recalculate_aggregates(position, allows_negative)
    }

    /// NOTIONAL_DISTRIBUTION (rules R7.4): a taxable distribution reinvested
    /// without new units adds to the cost basis as a purchase of no units
    /// would, without pooling WAC lots (a purchase does not). Each long lot
    /// takes its units' share: its cost rises by it in the position
    /// currency and its book cost by it at the day's rate in the account and
    /// base currency; the purchase's price, charges and acquisition rates
    /// stay.
    fn notional_distribution(
        &self,
        event: &EconomicEvent,
        state: &mut AccountState,
        asset: &AssetId,
        amount: Decimal,
    ) -> Result<(), ActivityRejection> {
        if amount.is_zero() {
            return Err("a notional distribution needs an amount".to_string().into());
        }
        let Some((long, units, held)) = Self::long_units(state, asset) else {
            return Err(format!("notional distribution of {asset} with no units held").into());
        };
        let account_currency = state.currency.clone();
        let base = self.facts.policy.base_currency.clone();
        let Some(position_currency) = state.positions.get(asset).map(|p| p.currency.clone()) else {
            return Ok(());
        };
        let (in_position, in_account, in_base) =
            self.adjustment_amounts(event, state, &position_currency, amount)?;
        let missing = |target: &Currency| {
            conversion_failure(
                self.fx,
                event.currency.as_str(),
                target.as_str(),
                event.date,
                format!(
                    "no {}->{} rate on {}",
                    event.currency.as_str(),
                    target.as_str(),
                    event.date
                ),
            )
        };
        let in_account = in_account.ok_or_else(|| missing(&account_currency))?;
        let in_base = in_base.ok_or_else(|| missing(&base))?;
        let shares = spread_by_units(in_position, &units, held)?;
        let to_account = spread_by_units(in_account, &units, held)?;
        let to_base = spread_by_units(in_base, &units, held)?;
        let Some(position) = state.positions.get_mut(asset) else {
            return Ok(());
        };
        for (k, &index) in long.iter().enumerate() {
            let book = |target: &str| {
                self.lot_book_cost(&position.lots[index], position_currency.as_str(), target)
            };
            let (book_account, book_base) = (book(account_currency.as_str()), book(base.as_str()));
            let lot = &mut position.lots[index];
            lot.cost_basis += shares[k];
            if let Some(book) = book_account {
                store_book_cost(
                    lot,
                    &account_currency,
                    &position_currency,
                    true,
                    book + to_account[k],
                );
            }
            if let Some(book) = book_base {
                store_book_cost(lot, &base, &position_currency, false, book + to_base[k]);
            }
        }
        let allows_negative = position.lots.iter().any(|l| l.quantity < Decimal::ZERO);
        recalculate_aggregates(position, allows_negative)
    }

    /// A notional distribution's amount in `target`: as recorded in its own
    /// currency, at the activity's rate in the account's, else at the day's
    /// rate.
    fn adjustment_in(
        &self,
        event: &EconomicEvent,
        amount: Decimal,
        target: &str,
        account_currency: &Currency,
    ) -> Result<Decimal, ActivityRejection> {
        let from = event.currency.as_str();
        if from == target {
            return Ok(amount);
        }
        if target == account_currency.as_str() {
            if let Some(rate) = event.fx_rate {
                return checked(arith::mul(amount, rate), "adjustment at the supplied rate");
            }
        }
        self.fx
            .convert(amount, from, target, event.date)
            .ok_or_else(|| {
                conversion_failure(
                    self.fx,
                    from,
                    target,
                    event.date,
                    format!("no {from}->{target} rate on {}", event.date),
                )
            })
    }

    // ------------------------------------------------------------- helpers

    fn position_mut<'s>(
        &self,
        state: &'s mut AccountState,
        asset: &AssetId,
        info: &AssetFacts,
        opened_by: &EconomicEvent,
    ) -> &'s mut Position {
        let when = opened_by.timestamp;
        state
            .positions
            .entry(asset.clone())
            .or_insert_with(|| Position {
                asset: asset.clone(),
                // An asset without a quote currency is priced in the currency
                // of the activity that opens the position.
                currency: info
                    .quote_currency
                    .clone()
                    .unwrap_or_else(|| opened_by.currency.clone()),
                quantity: Decimal::ZERO,
                average_cost: Decimal::ZERO,
                total_cost_basis: Decimal::ZERO,
                lots: Vec::new(),
                alternative: info.alternative,
                contract_multiplier: info.contract_multiplier,
                inception: when,
                cost_basis_account: None,
                cost_basis_base: None,
                last_closed_lot: None,
            })
    }

    /// Legacy `convert_to_position_currency`.
    fn to_position_currency(
        &self,
        unit_price: Decimal,
        fee: Decimal,
        tax: Decimal,
        event: &EconomicEvent,
        position_currency: &str,
        account_currency: &str,
    ) -> Result<(Decimal, Decimal, Decimal, Option<Decimal>), ActivityRejection> {
        in_position_currency(
            self.fx,
            event,
            [unit_price, fee, tax],
            position_currency,
            account_currency,
        )
    }

    /// Legacy `convert_activity_amount_to_position_currency` (hard failure).
    fn activity_amount_to_position_currency(
        &self,
        amount: Decimal,
        event: &EconomicEvent,
        position_currency: &str,
        account_currency: &str,
    ) -> Result<Decimal, ActivityRejection> {
        let activity_currency = event.currency.as_str();
        if position_currency.is_empty() || position_currency == activity_currency {
            return Ok(amount);
        }
        let can_use_rate =
            position_currency == account_currency || activity_currency == account_currency;
        if can_use_rate {
            if let Some(rate) = self.explicit_rate(event) {
                return checked(arith::mul(amount, rate), "proceeds at the supplied rate");
            }
        }
        self.fx
            .convert(amount, activity_currency, position_currency, event.date)
            .ok_or_else(|| conversion_failure(self.fx, activity_currency, position_currency, event.date,
                format!("failed to convert sell proceeds from {activity_currency} to {position_currency} on {}", event.date)))
    }

    /// Legacy `convert_position_amount_to_account_currency` (soft failure).
    fn position_amount_to_account_currency(
        &self,
        amount: Decimal,
        position_currency: &str,
        event: &EconomicEvent,
        account_currency: &str,
        run: &mut RunLog,
    ) -> Decimal {
        if position_currency == account_currency {
            return amount;
        }
        if event.currency.as_str() == position_currency {
            if let Some(converted) = self
                .explicit_rate(event)
                .and_then(|rate| arith::mul(amount, rate))
            {
                return converted;
            }
        }
        match self
            .fx
            .convert(amount, position_currency, account_currency, event.date)
        {
            Some(converted) => converted,
            None => {
                run.no_rate(
                    event.source.as_str(),
                    position_currency,
                    account_currency,
                    event.date,
                    "; net contribution not updated",
                );
                Decimal::ZERO
            }
        }
    }

    /// Legacy `lot_book_basis_for_activity`.
    fn lot_book_basis(
        &self,
        event: &EconomicEvent,
        position_currency: &str,
        account_currency: &str,
        run: &mut RunLog,
    ) -> BookBasis {
        let base = self.base();
        let explicit =
            self.explicit_position_to_account_rate(event, position_currency, account_currency);
        let fx_rate_to_account = if position_currency == account_currency {
            Some(Decimal::ONE)
        } else {
            explicit
                .or_else(|| self.rate_for_basis(position_currency, account_currency, event, run))
        };
        let fx_rate_to_base = if position_currency == base {
            Some(Decimal::ONE)
        } else if let Some(explicit_rate) = explicit {
            if account_currency == base {
                Some(explicit_rate)
            } else {
                self.rate_for_basis(account_currency, base, event, run)
                    .and_then(|account_to_base| arith::mul(explicit_rate, account_to_base))
            }
        } else {
            self.rate_for_basis(position_currency, base, event, run)
        };
        BookBasis {
            acquisition_date: event.date,
            fx_rate_to_account,
            account_currency: Currency::parse(account_currency),
            fx_rate_to_base,
            base_currency: Currency::parse(base),
        }
    }

    fn explicit_position_to_account_rate(
        &self,
        event: &EconomicEvent,
        position_currency: &str,
        account_currency: &str,
    ) -> Option<Decimal> {
        if position_currency == account_currency {
            return Some(Decimal::ONE);
        }
        let rate = self.explicit_rate(event)?;
        let activity_currency = event.currency.as_str();
        if activity_currency == position_currency {
            Some(rate)
        } else if activity_currency == account_currency {
            arith::div(Decimal::ONE, rate)
        } else {
            None
        }
    }

    fn rate_for_basis(
        &self,
        from: &str,
        to: &str,
        event: &EconomicEvent,
        run: &mut RunLog,
    ) -> Option<Decimal> {
        let rate = self.fx.rate(from, to, event.date);
        if rate.is_none() {
            run.no_rate(
                event.source.as_str(),
                from,
                to,
                event.date,
                " for lot basis",
            );
        }
        rate
    }

    fn lots_cost_basis_in(
        &self,
        lots: &[Lot],
        position_currency: &str,
        target: &str,
        fallback_date: NaiveDate,
        event: &EconomicEvent,
        run: &mut RunLog,
    ) -> Decimal {
        lots.iter()
            .filter(|lot| {
                !lot.quantity.is_zero()
                    && (!lot.cost_basis.is_zero()
                        || lot
                            .stored_book_cost_in(target)
                            .is_some_and(|book| !book.is_zero()))
            })
            .map(|lot| {
                self.lot_cost_basis_in(lot, position_currency, target, fallback_date, event, run)
            })
            .sum()
    }

    fn lot_cost_basis_in(
        &self,
        lot: &Lot,
        position_currency: &str,
        target: &str,
        fallback_date: NaiveDate,
        event: &EconomicEvent,
        run: &mut RunLog,
    ) -> Decimal {
        if let Some(converted) = self.lot_book_cost(lot, position_currency, target) {
            return converted;
        }
        if fallback_date == lot.acquisition_date {
            run.no_rate(
                event.source.as_str(),
                position_currency,
                target,
                lot.acquisition_date,
                "; lot basis excluded",
            );
            return Decimal::ZERO;
        }
        match self
            .fx
            .convert(lot.cost_basis, position_currency, target, fallback_date)
        {
            Some(converted) => converted,
            None => {
                run.no_rate(
                    event.source.as_str(),
                    position_currency,
                    target,
                    format!("{} or {fallback_date}", lot.acquisition_date),
                    "; lot basis excluded",
                );
                Decimal::ZERO
            }
        }
    }

    /// A lot's book cost in `target`: what a cost basis adjustment stored
    /// (rules R7.4), else its cost at the lot's stored rate to `target`, else
    /// at its acquisition date's rate (the resolver applies minor units).
    /// `None` when no rate converts it.
    fn lot_book_cost(&self, lot: &Lot, position_currency: &str, target: &str) -> Option<Decimal> {
        if position_currency == target {
            return Some(lot.cost_basis);
        }
        if let Some(book) = lot.stored_book_cost_in(target) {
            return Some(book);
        }
        lot.stored_fx_rate_to(target)
            .and_then(|rate| arith::mul(lot.cost_basis, rate))
            .or_else(|| {
                self.fx.convert(
                    lot.cost_basis,
                    position_currency,
                    target,
                    lot.acquisition_date,
                )
            })
    }

    /// A position's book cost in `target` at acquisition FX: the sum of its
    /// lots'. `None` without lots, or when a lot does not convert (the day's
    /// rate then applies, see [`position_book_cost`]).
    fn book_cost(&self, position: &Position, target: &str) -> Option<Decimal> {
        if position.lots.is_empty() {
            return None;
        }
        position
            .lots
            .iter()
            .filter(|lot| {
                !lot.quantity.is_zero()
                    && (!lot.cost_basis.is_zero()
                        || lot
                            .stored_book_cost_in(target)
                            .is_some_and(|book| !book.is_zero()))
            })
            .map(|lot| self.lot_book_cost(lot, position.currency.as_str(), target))
            .sum()
    }

    /// Cash totals in account and base currency, once per day; an
    /// unconvertible bucket is excluded and diagnosed, as valuation does.
    fn compute_cash_totals(&self, state: &mut AccountState, day: NaiveDate, run: &mut RunLog) {
        let account_currency = state.currency.as_str().to_string();
        let base = self.base().to_string();
        let mut total_account = Decimal::ZERO;
        let mut total_base = Decimal::ZERO;
        for (currency, amount) in &state.cash {
            let code = currency.as_str();
            for (target, total) in [
                (&account_currency, &mut total_account),
                (&base, &mut total_base),
            ] {
                if code == target {
                    *total += *amount;
                } else {
                    match self.fx.convert(*amount, code, target, day) {
                        Some(converted) => *total += converted,
                        None => run.no_rate(
                            format!("{}@{day}", state.account),
                            code,
                            target,
                            day,
                            &format!("; cash {amount} {code} excluded from the {target} total"),
                        ),
                    }
                }
            }
        }
        state.cash_total_account = total_account;
        state.cash_total_base = total_base;
    }

    #[allow(clippy::too_many_arguments)]
    fn record_reduction(
        &self,
        account: &AccountId,
        asset: &AssetId,
        event: &EconomicEvent,
        reduction: &Reduction,
        proceeds: Proceeds,
        position_currency: &Currency,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        self.record_disposals(
            account,
            asset,
            event,
            &reduction.removed_lots,
            proceeds,
            reduction.quantity_reduced,
            position_currency,
            effects,
            run,
        )?;
        for lot in &reduction.fully_consumed {
            effects
                .closures
                .push(self.closure(account, asset, lot, event, position_currency)?);
        }
        Ok(())
    }

    fn closure(
        &self,
        account: &AccountId,
        asset: &AssetId,
        lot: &Lot,
        event: &EconomicEvent,
        position_currency: &Currency,
    ) -> Result<LotClosure, ActivityRejection> {
        let original_quantity = if lot.original_quantity.is_zero() {
            lot.quantity
        } else {
            lot.original_quantity
        };
        let fees = original_fees(lot);
        let taxes = original_taxes(lot);
        let original_cost_basis = match lot.opening_cost_basis {
            Some(cost) => cost,
            None => {
                checked(
                    arith::mul(lot.acquisition_price, original_quantity),
                    "closed lot cost",
                )? + fees
                    + taxes
            }
        };
        let fx_rate_to_base = self.lot_rate_to_base(lot, position_currency.as_str());
        let base =
            |value: Decimal| checked(arith::mul(value, fx_rate_to_base), "closed lot base cost");
        Ok(LotClosure {
            lot_id: lot.id.clone(),
            account: account.clone(),
            asset: asset.clone(),
            close_date: event.date,
            close_event: event.id.clone(),
            open_event: lot.source_event.clone(),
            open_date: lot.acquisition_date,
            original_quantity,
            cost_per_unit: lot.acquisition_price,
            original_cost_basis,
            original_cost_basis_base: match lot.opening_cost_basis_base {
                Some(cost) => cost,
                None => base(original_cost_basis)?,
            },
            fee_allocated: fees,
            fee_allocated_base: base(fees)?,
            tax_allocated: taxes,
            tax_allocated_base: base(taxes)?,
            currency: position_currency.clone(),
            fx_rate_to_base,
            split_ratio: lot.split_ratio,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn record_disposals(
        &self,
        account: &AccountId,
        asset: &AssetId,
        event: &EconomicEvent,
        removed: &[Lot],
        proceeds: Proceeds,
        total_quantity: Decimal,
        position_currency: &Currency,
        effects: &mut SideEffects,
        run: &mut RunLog,
    ) -> Result<(), ActivityRejection> {
        if removed.is_empty() || total_quantity.is_zero() {
            return Ok(());
        }
        let disposal_rate = self
            .fx
            .rate(position_currency.as_str(), self.base(), event.date)
            .unwrap_or(Decimal::ZERO);
        // Only proceeds without a base value of their own need the day's
        // rate; a transfer leg's do not (rules R2.4).
        if matches!(proceeds, Proceeds::Shared { base: None, .. }) && disposal_rate.is_zero() {
            run.diagnostics.push(Diagnostic::warning(
                DiagnosticCode::FxUnavailable,
                event.source.as_str(),
                "disposal FX to base missing; base attribution recorded as zero",
            ));
        }
        for (index, lot) in removed.iter().enumerate() {
            let effective = lot.effective_quantity();
            let cost_basis = lot.cost_basis;
            let acquisition_rate = self.lot_rate_to_base(lot, position_currency.as_str());
            let at_acquisition_rate = |amount: Decimal| {
                (!acquisition_rate.is_zero())
                    .then(|| checked(arith::mul(amount, acquisition_rate), "disposal base cost"))
                    .transpose()
            };
            let share = |total: Decimal, what: &str| {
                checked(arith::proportional(total, effective, total_quantity), what)
            };
            // The slice's book cost: as adjustments stored it (rules R7.4),
            // else at the lot's acquisition rate.
            let cost_basis_base = match lot.stored_book_cost_in(self.base()) {
                Some(book) => Some(book),
                None => at_acquisition_rate(cost_basis)?,
            };
            // Each side in base is recorded when its rate is known, whatever
            // the other's; realized P&L in base needs both (rules R3.4).
            let (proceeds, proceeds_base) = match proceeds {
                Proceeds::Shared { local, base } => {
                    let proceeds = share(local, "disposal proceeds")?;
                    let proceeds_base = match base {
                        Some(total) => Some(share(total, "disposal base proceeds")?),
                        None if !disposal_rate.is_zero() => Some(checked(
                            arith::mul(proceeds, disposal_rate),
                            "disposal base proceeds",
                        )?),
                        None => None,
                    };
                    (proceeds, proceeds_base)
                }
                Proceeds::AtCost => (cost_basis, cost_basis_base),
            };
            let stored_proceeds = proceeds.round_dp(STORED_PRECISION);
            let stored_cost = cost_basis.round_dp(STORED_PRECISION);
            let stored_proceeds_base = proceeds_base.unwrap_or_default().round_dp(STORED_PRECISION);
            let stored_cost_base = cost_basis_base
                .unwrap_or_default()
                .round_dp(STORED_PRECISION);
            let realized_pnl_base = match (proceeds_base, cost_basis_base) {
                (Some(_), Some(_)) => {
                    (stored_proceeds_base - stored_cost_base).round_dp(STORED_PRECISION)
                }
                _ => Decimal::ZERO,
            };
            effects.disposals.push(LotDisposal {
                id: format!("{}:{}:{index}", event.id, lot.id),
                lot_id: lot.id.clone(),
                account: account.clone(),
                asset: asset.clone(),
                event: event.id.clone(),
                date: event.date,
                quantity: effective,
                proceeds: stored_proceeds,
                cost_basis: stored_cost,
                realized_pnl: (stored_proceeds - stored_cost).round_dp(STORED_PRECISION),
                proceeds_base: stored_proceeds_base,
                cost_basis_base: stored_cost_base,
                proceeds_base_known: proceeds_base.is_some(),
                cost_basis_base_known: cost_basis_base.is_some(),
                realized_pnl_base,
                currency: position_currency.clone(),
                fx_rate_to_base: disposal_rate,
            });
        }
        Ok(())
    }

    /// The lots' book cost in base (their cost at the rates they were
    /// acquired at, as adjustments moved it); `None` when one has no rate.
    fn historical_base_cost(&self, lots: &[Lot], position_currency: &str) -> Option<Decimal> {
        lots.iter()
            .map(|lot| {
                lot.stored_book_cost_in(self.base()).or_else(|| {
                    let rate = self.lot_rate_to_base(lot, position_currency);
                    (!rate.is_zero())
                        .then(|| arith::mul(lot.cost_basis, rate))
                        .flatten()
                })
            })
            .sum()
    }

    fn lot_rate_to_base(&self, lot: &Lot, position_currency: &str) -> Decimal {
        lot.stored_fx_rate_to(self.base())
            .or_else(|| {
                self.fx
                    .rate(position_currency, self.base(), lot.acquisition_date)
            })
            .unwrap_or(Decimal::ZERO)
    }
}

/// An activity's unit price, fee and tax in its position's currency, and
/// the rate used: as recorded when the currencies agree, at the activity's
/// own rate when one side is the account's currency, else at the day's rate.
/// Projection and valuation convert alike.
pub(crate) fn in_position_currency(
    fx: &FxResolver<'_>,
    event: &EconomicEvent,
    [unit_price, fee, tax]: [Decimal; 3],
    position_currency: &str,
    account_currency: &str,
) -> Result<(Decimal, Decimal, Decimal, Option<Decimal>), ActivityRejection> {
    let activity_currency = event.currency.as_str();
    if position_currency.is_empty() || position_currency == activity_currency {
        return Ok((unit_price, fee, tax, None));
    }
    let can_use_rate =
        position_currency == account_currency || activity_currency == account_currency;
    if can_use_rate {
        if let Some(rate) = event.fx_rate {
            let at_rate =
                |amount: Decimal| checked(arith::mul(amount, rate), "amount at the supplied rate");
            return Ok((
                at_rate(unit_price)?,
                at_rate(fee)?,
                at_rate(tax)?,
                Some(rate),
            ));
        }
    }
    let convert = |amount: Decimal, what: &str| {
        fx.convert(amount, activity_currency, position_currency, event.date)
            .ok_or_else(|| {
                conversion_failure(fx, activity_currency, position_currency, event.date, format!(
                    "failed to convert {what} from {activity_currency} to {position_currency} on {}",
                    event.date
                ))
            })
    };
    let price = convert(unit_price, "unit_price")?;
    let fee = convert(fee, "fee")?;
    let tax = convert(tax, "tax")?;
    let fx_used = arith::div(price, unit_price);
    Ok((price, fee, tax, fx_used))
}

/// What the units a reduction removes receive.
#[derive(Clone, Copy)]
enum Proceeds {
    /// A total in the position's currency, shared by the units removed: a
    /// sale's proceeds, or the cost of the units a transfer delivered to
    /// cover the position, with its base value when known (rules R2.4).
    /// Without one, it converts at the disposal day's rate.
    Shared {
        local: Decimal,
        base: Option<Decimal>,
    },
    /// Each lot its own cost, in base at its acquisition rate: a transfer
    /// leg gives what it removed and realizes nothing (rules R2.4).
    AtCost,
}

impl Proceeds {
    fn sale(local: Decimal) -> Self {
        Self::Shared { local, base: None }
    }
}

struct BookBasis {
    acquisition_date: NaiveDate,
    fx_rate_to_account: Option<Decimal>,
    account_currency: Option<Currency>,
    fx_rate_to_base: Option<Decimal>,
    base_currency: Option<Currency>,
}

// ------------------------------------------------------------ lot algebra

fn is_significant(quantity: Decimal) -> bool {
    quantity.abs() >= QUANTITY_THRESHOLD
}

fn proportional(
    amount: Decimal,
    part: Decimal,
    total: Decimal,
) -> Result<Decimal, ActivityRejection> {
    if amount.is_zero() || part.is_zero() || total.is_zero() {
        Ok(Decimal::ZERO)
    } else {
        checked(arith::proportional(amount, part, total), "pro-rated amount")
    }
}

fn effective_unit_price(
    quantity: Decimal,
    gross_abs: Decimal,
    unit_price: Decimal,
    multiplier: Decimal,
) -> Result<Decimal, ActivityRejection> {
    if !quantity.is_zero() && !gross_abs.is_zero() {
        checked(arith::div(gross_abs, quantity), "unit price")
    } else {
        checked(arith::mul(unit_price, multiplier), "unit price")
    }
}

/// Reports a reduction that found fewer units than requested (I10): none at
/// all, or a shortfall beyond the quantity threshold.
fn report_shortfall(
    event: &EconomicEvent,
    verb: &str,
    asset: &AssetId,
    requested: Decimal,
    reduced: Decimal,
    run: &mut RunLog,
) {
    if reduced.is_zero() {
        run.diagnostics.push(
            Diagnostic::warning(
                DiagnosticCode::NoPositionToReduce,
                event.source.as_str(),
                format!("{verb} of {asset} with no units held; nothing disposed"),
            )
            .with_reason((verb == "SELL").then(|| {
                ActivityReason::SellWithoutPosition {
                    asset: asset.to_string(),
                }
            })),
        );
    } else if is_significant(requested - reduced) {
        run.diagnostics.push(Diagnostic::warning(
            DiagnosticCode::InsufficientQuantity,
            event.source.as_str(),
            format!(
                "{verb} of {requested} {asset} with only {reduced} held; the {} units beyond the position have no lot",
                requested - reduced
            ),
        ).with_reason(Some(ActivityReason::InsufficientQuantity {
            action: verb.to_string(), asset: asset.to_string(),
            requested: requested.normalize().to_string(), held: reduced.normalize().to_string(),
            excess: (requested - reduced).normalize().to_string(),
        })));
    }
}

/// Spreads a fee over the lots an event delivered, by effective units, so
/// it is part of their basis the way a trade fee is part of its lot's.
fn capitalize_fee(
    position: &mut Position,
    event: &EventId,
    fee: Decimal,
    allows_negative: bool,
    fx: &FxResolver<'_>,
) -> Result<(), ActivityRejection> {
    let delivered: Vec<usize> = (0..position.lots.len())
        .filter(|i| position.lots[*i].source_event.as_ref() == Some(event))
        .collect();
    let Some((&last, rest)) = delivered.split_last() else {
        return Ok(());
    };
    let total: Decimal = delivered
        .iter()
        .map(|i| position.lots[*i].effective_quantity().abs())
        .sum();
    let mut remaining = fee;
    for &index in rest {
        let lot = &mut position.lots[index];
        let share = proportional(fee, lot.effective_quantity().abs(), total)?;
        add_fee(lot, share, position.currency.as_str(), fx)?;
        remaining -= share;
    }
    add_fee(
        &mut position.lots[last],
        remaining,
        position.currency.as_str(),
        fx,
    )?;
    recalculate_aggregates(position, allows_negative)
}

/// `total` shared over lots holding `units` of `held` effective units; the
/// last takes what rounding left, so the shares sum to `total` exactly.
fn spread_by_units(
    total: Decimal,
    units: &[Decimal],
    held: Decimal,
) -> Result<Vec<Decimal>, ActivityRejection> {
    let mut shares = Vec::with_capacity(units.len());
    let mut remaining = total;
    for (k, &part) in units.iter().enumerate() {
        let share = if k + 1 == units.len() {
            remaining
        } else {
            proportional(total, part, held)?
        };
        remaining -= share;
        shares.push(share);
    }
    Ok(shares)
}

/// A WAC return of capital recovers the position's combined basis, even
/// when its lots cannot merge. Only the amount beyond that pool realizes;
/// it is allocated by units. Lot ids and acquisition facts stay intact.
fn spread_return_of_capital(
    total: Decimal,
    costs: &[Decimal],
    units: &[Decimal],
    held: Decimal,
) -> Result<Vec<Decimal>, ActivityRejection> {
    let basis: Decimal = costs.iter().sum();
    if total < basis {
        return spread_by_units(total, costs, basis);
    }
    let excess = spread_by_units(total - basis, units, held)?;
    Ok(costs
        .iter()
        .zip(excess)
        .map(|(cost, gain)| cost + gain)
        .collect())
}

/// Stores `book` as `lot`'s book cost in `target`, the account's
/// (`account_slot`) or the base currency (rules R7.4); nothing for the
/// position's own currency, where the book cost is the cost. A rate the lot
/// stored in that slot for another currency (one transferred from an account
/// in another currency) no longer applies.
fn store_book_cost(
    lot: &mut Lot,
    target: &Currency,
    position_currency: &Currency,
    account_slot: bool,
    book: Decimal,
) {
    if target == position_currency {
        return;
    }
    let (currency, rate, slot) = if account_slot {
        (
            &mut lot.account_currency,
            &mut lot.fx_rate_to_account,
            &mut lot.book_cost_account,
        )
    } else {
        (
            &mut lot.base_currency,
            &mut lot.fx_rate_to_base,
            &mut lot.book_cost_base,
        )
    };
    if currency.as_ref() != Some(target) {
        *rate = None;
        *currency = Some(target.clone());
    }
    *slot = Some(book);
}

fn add_fee(
    lot: &mut Lot,
    fee: Decimal,
    position_currency: &str,
    fx: &FxResolver<'_>,
) -> Result<(), ActivityRejection> {
    if fee.is_zero() {
        return Ok(());
    }
    // Transfer fees retain the existing acquisition-FX policy (R2.4).
    // Explicit book costs bypass cost × rate, so update those amounts too.
    let fee_in = |currency: &Option<Currency>, rate: Option<Decimal>| {
        let target = currency.as_ref().ok_or("book cost has no currency")?;
        rate.filter(|rate| !rate.is_zero())
            .and_then(|rate| arith::mul(fee, rate))
            .or_else(|| {
                fx.convert(
                    fee,
                    position_currency,
                    target.as_str(),
                    lot.acquisition_date,
                )
            })
            .ok_or_else(|| format!("no acquisition rate for transfer fee to {target}"))
    };
    let in_account = lot
        .book_cost_account
        .map(|book| fee_in(&lot.account_currency, lot.fx_rate_to_account).map(|fee| book + fee))
        .transpose()?;
    let in_base = lot
        .book_cost_base
        .map(|book| fee_in(&lot.base_currency, lot.fx_rate_to_base).map(|fee| book + fee))
        .transpose()?;
    let opening_base = lot
        .opening_cost_basis_base
        .map(|book| fee_in(&lot.base_currency, lot.fx_rate_to_base).map(|fee| book + fee))
        .transpose()?;
    lot.opening_cost_basis = lot.opening_cost_basis.map(|book| book + fee);
    lot.opening_cost_basis_base = opening_base;
    lot.cost_basis += fee;
    lot.fees += fee;
    lot.original_fees += fee;
    lot.book_cost_account = in_account;
    lot.book_cost_base = in_base;
    Ok(())
}

fn positive_effective(position: &Position) -> Decimal {
    position
        .lots
        .iter()
        .filter(|l| l.quantity > Decimal::ZERO)
        .map(Lot::effective_quantity)
        .sum()
}

fn negative_effective_abs(position: &Position) -> Decimal {
    position
        .lots
        .iter()
        .filter(|l| l.quantity < Decimal::ZERO)
        .map(|l| l.effective_quantity().abs())
        .sum()
}

fn original_fees(lot: &Lot) -> Decimal {
    if lot.original_fees.is_zero() && !lot.fees.is_zero() {
        lot.fees
    } else {
        lot.original_fees
    }
}

fn original_taxes(lot: &Lot) -> Decimal {
    if lot.original_taxes.is_zero() && !lot.taxes.is_zero() {
        lot.taxes
    } else {
        lot.original_taxes
    }
}

fn sort_lots(position: &mut Position) {
    position.lots.sort_by_key(|lot| lot.acquisition);
}

/// Legacy `recalculate_aggregates_with_policy`.
fn recalculate_aggregates(
    position: &mut Position,
    allows_negative: bool,
) -> Result<(), ActivityRejection> {
    let quantity: Decimal = position.lots.iter().map(Lot::effective_quantity).sum();
    let cost_basis: Decimal = position.lots.iter().map(|l| l.cost_basis).sum();
    position.quantity = quantity;
    position.total_cost_basis = cost_basis;
    if allows_negative && quantity.is_sign_negative() {
        if is_significant(quantity) {
            position.average_cost =
                checked(arith::div(cost_basis.abs(), quantity.abs()), "average cost")?;
        } else {
            position.quantity = Decimal::ZERO;
            position.average_cost = Decimal::ZERO;
        }
    } else if quantity.is_sign_positive() && is_significant(quantity) {
        position.average_cost = checked(arith::div(cost_basis, quantity), "average cost")?;
    } else {
        position.quantity = Decimal::ZERO;
        position.total_cost_basis = Decimal::ZERO;
        position.average_cost = Decimal::ZERO;
    }
    if let Some(first) = position.lots.iter().map(|l| l.acquisition).min() {
        position.inception = first;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn new_lot(
    id: String,
    quantity: Decimal,
    price: Decimal,
    fee: Decimal,
    tax: Decimal,
    event: &EconomicEvent,
    fx_used: Option<Decimal>,
    book: &BookBasis,
) -> Result<Lot, ActivityRejection> {
    Ok(Lot {
        id,
        acquisition: event.timestamp,
        acquisition_date: book.acquisition_date,
        quantity,
        original_quantity: quantity,
        cost_basis: checked(arith::mul(quantity, price), "lot cost")? + fee + tax,
        acquisition_price: price,
        fees: fee,
        original_fees: fee,
        taxes: tax,
        original_taxes: tax,
        fx_rate_to_position: fx_used,
        fx_rate_to_account: book.fx_rate_to_account,
        account_currency: book.account_currency.clone(),
        fx_rate_to_base: book.fx_rate_to_base,
        base_currency: book.base_currency.clone(),
        source_event: Some(event.id.clone()),
        split_ratio: Decimal::ONE,
        book_cost_account: None,
        book_cost_base: None,
        opening_cost_basis: None,
        opening_cost_basis_base: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn add_lot(
    position: &mut Position,
    id: String,
    quantity: Decimal,
    price: Decimal,
    fee: Decimal,
    tax: Decimal,
    event: &EconomicEvent,
    fx_used: Option<Decimal>,
    book: &BookBasis,
) -> Result<Decimal, ActivityRejection> {
    if !quantity.is_sign_positive() || quantity.is_zero() {
        return Ok(Decimal::ZERO);
    }
    let lot = new_lot(id, quantity, price, fee, tax, event, fx_used, book)?;
    let cost_basis = lot.cost_basis;
    position.lots.push(lot);
    sort_lots(position);
    recalculate_aggregates(position, false)?;
    Ok(cost_basis)
}

#[allow(clippy::too_many_arguments)]
fn open_lot_signed(
    position: &mut Position,
    id: String,
    signed_quantity: Decimal,
    price: Decimal,
    fee: Decimal,
    tax: Decimal,
    event: &EconomicEvent,
    fx_used: Option<Decimal>,
    book: &BookBasis,
    allows_negative: bool,
) -> Result<Decimal, ActivityRejection> {
    if signed_quantity.is_zero() {
        return Ok(Decimal::ZERO);
    }
    if signed_quantity.is_sign_negative() && !allows_negative {
        return Err(format!("negative lots are not allowed for {}", position.asset).into());
    }
    let lot = new_lot(id, signed_quantity, price, fee, tax, event, fx_used, book)?;
    let cost_basis = lot.cost_basis;
    position.lots.push(lot);
    sort_lots(position);
    recalculate_aggregates(position, allows_negative)?;
    Ok(cost_basis)
}

/// A transfer opens the carried lots first and the shortfall, if any, last.
pub(crate) fn transferred_lot_id(prefix: &str, index: usize, count: usize) -> String {
    if count == 1 {
        prefix.to_string()
    } else {
        format!("{prefix}_lot{index}")
    }
}

/// Legacy `add_transferred_lots` (no FX re-rating: same asset, same currency).
fn add_transferred_lots(
    position: &mut Position,
    prefix: &str,
    lots: &[Lot],
    opening_base: &[Option<Decimal>],
    allows_negative: bool,
) -> Result<Decimal, ActivityRejection> {
    let mut total = Decimal::ZERO;
    for (i, source) in lots.iter().enumerate() {
        if source.quantity.is_zero() || (source.quantity.is_sign_negative() && !allows_negative) {
            continue;
        }
        let lot = Lot {
            id: transferred_lot_id(prefix, i, lots.len()),
            acquisition: source.acquisition,
            acquisition_date: source.acquisition_date,
            quantity: source.quantity,
            original_quantity: source.quantity,
            cost_basis: source.cost_basis,
            acquisition_price: source.acquisition_price,
            fees: source.fees,
            original_fees: source.fees,
            taxes: source.taxes,
            original_taxes: source.taxes,
            fx_rate_to_position: source.fx_rate_to_position,
            fx_rate_to_account: source.fx_rate_to_account,
            account_currency: source.account_currency.clone(),
            fx_rate_to_base: source.fx_rate_to_base,
            base_currency: source.base_currency.clone(),
            source_event: Some(EventId::new(prefix)),
            split_ratio: source.split_ratio,
            book_cost_account: source.book_cost_account,
            book_cost_base: source.book_cost_base,
            opening_cost_basis: Some(source.cost_basis),
            opening_cost_basis_base: opening_base[i],
        };
        total += lot.cost_basis;
        position.lots.push(lot);
    }
    sort_lots(position);
    recalculate_aggregates(position, allows_negative)?;
    Ok(total)
}

/// Splits single-signed lots into (cover, residual), each lot covering the
/// effective units `taken` names for it.
fn split_lots_by_cover(
    lots: &[Lot],
    taken: &[Decimal],
) -> Result<(Vec<Lot>, Vec<Lot>), ActivityRejection> {
    let mut cover = Vec::new();
    let mut residual = Vec::new();
    for (lot, &take) in lots.iter().zip(taken) {
        let effective_abs = lot.effective_quantity().abs();
        if take <= Decimal::ZERO || effective_abs.is_zero() {
            residual.push(lot.clone());
            continue;
        }
        if effective_abs <= take {
            cover.push(lot.clone());
            continue;
        }
        let consumed_acquired = if lot.split_ratio.is_zero() {
            take
        } else {
            checked(arith::div(take, lot.split_ratio), "covered quantity")?
        };
        let consumed_signed = if lot.quantity.is_sign_negative() {
            -consumed_acquired
        } else {
            consumed_acquired
        };
        let fraction = checked(arith::div(consumed_signed, lot.quantity), "covered share")?;
        let mut cover_lot = lot.clone();
        cover_lot.quantity = consumed_signed;
        cover_lot.original_quantity = consumed_signed;
        cover_lot.cost_basis = lot.cost_basis * fraction;
        cover_lot.fees = lot.fees * fraction;
        cover_lot.original_fees = cover_lot.fees;
        cover_lot.taxes = lot.taxes * fraction;
        cover_lot.original_taxes = cover_lot.taxes;
        cover_lot.book_cost_account = lot.book_cost_account.map(|book| book * fraction);
        cover_lot.book_cost_base = lot.book_cost_base.map(|book| book * fraction);
        let mut residual_lot = lot.clone();
        residual_lot.quantity = lot.quantity - consumed_signed;
        residual_lot.original_quantity = residual_lot.quantity;
        residual_lot.cost_basis = lot.cost_basis - cover_lot.cost_basis;
        residual_lot.fees = lot.fees - cover_lot.fees;
        residual_lot.original_fees = residual_lot.fees;
        residual_lot.taxes = lot.taxes - cover_lot.taxes;
        residual_lot.original_taxes = residual_lot.taxes;
        residual_lot.book_cost_account = lot
            .book_cost_account
            .zip(cover_lot.book_cost_account)
            .map(|(book, covered)| book - covered);
        residual_lot.book_cost_base = lot
            .book_cost_base
            .zip(cover_lot.book_cost_base)
            .map(|(book, covered)| book - covered);
        cover.push(cover_lot);
        residual.push(residual_lot);
    }
    Ok((cover, residual))
}

/// Relieves `requested` units from a position's long (or `negative`) lots
/// as the account's cost basis method chooses them (rules §7): every sale,
/// cover, transfer out and expiry goes through here. A method decides which
/// lots and how much of each (`units_taken`), and returns what it removed;
/// it never changes units held, cash or prices. The cost removed is what a
/// transfer carries.
fn relieve(
    position: &mut Position,
    requested: Decimal,
    negative: bool,
    method: CostBasisMethod,
) -> Result<Reduction, ActivityRejection> {
    if !requested.is_sign_positive() || requested.is_zero() {
        return Err("quantity to reduce must be positive".to_string().into());
    }
    let side_ok = |lot: &Lot| {
        if negative {
            lot.quantity < Decimal::ZERO
        } else {
            lot.quantity > Decimal::ZERO
        }
    };
    let available: Decimal = position
        .lots
        .iter()
        .filter(|l| side_ok(l))
        .map(|l| l.effective_quantity().abs())
        .sum();
    let empty = Reduction {
        quantity_reduced: Decimal::ZERO,
        removed_lots: Vec::new(),
        fully_consumed: Vec::new(),
    };
    if !is_significant(available) || available <= Decimal::ZERO {
        return Ok(empty);
    }
    sort_lots(position);
    let to_reduce = requested.min(available);
    let taken = units_taken(&position.lots, side_ok, to_reduce, method)?;
    // A lot left with less than the dust closes. Under WAC every lot keeps a
    // share, so dust is the side's: its lots close only when what the side
    // keeps is dust.
    let lot_dust_closes = method != CostBasisMethod::Wac || !is_significant(available - to_reduce);

    let mut removed_lots = Vec::new();
    let mut fully_consumed = Vec::new();
    let mut quantity_reduced = Decimal::ZERO;
    let mut keep: Vec<Lot> = Vec::with_capacity(position.lots.len());
    for (mut lot, consume) in position.lots.drain(..).zip(taken) {
        if consume <= Decimal::ZERO {
            keep.push(lot);
            continue;
        }
        let ratio = lot.split_ratio;
        let acquired_abs = if ratio.is_zero() {
            consume
        } else {
            checked(arith::div(consume, ratio), "reduced quantity")?
        };
        let share = checked(
            arith::div(acquired_abs, lot.quantity.abs()),
            "reduced share",
        )?;
        let basis_removed = lot.cost_basis * share;
        let fees_removed = lot.fees * share;
        let taxes_removed = lot.taxes * share;
        let book_account_removed = lot.book_cost_account.map(|book| book * share);
        let book_base_removed = lot.book_cost_base.map(|book| book * share);
        let removed_signed = if negative {
            -acquired_abs
        } else {
            acquired_abs
        };
        // What a split's rounding leaves of a request (a third of a unit
        // split 3:1 holds 0.999…9) can be too small to take any of this
        // lot's as-acquired units: that slice removes nothing, so no
        // disposal records it.
        if !acquired_abs.is_zero() {
            removed_lots.push(Lot {
                id: lot.id.clone(),
                acquisition: lot.acquisition,
                acquisition_date: lot.acquisition_date,
                quantity: removed_signed,
                original_quantity: removed_signed,
                cost_basis: basis_removed,
                acquisition_price: lot.acquisition_price,
                fees: fees_removed,
                original_fees: fees_removed,
                taxes: taxes_removed,
                original_taxes: taxes_removed,
                fx_rate_to_position: lot.fx_rate_to_position,
                fx_rate_to_account: lot.fx_rate_to_account,
                account_currency: lot.account_currency.clone(),
                fx_rate_to_base: lot.fx_rate_to_base,
                base_currency: lot.base_currency.clone(),
                source_event: lot.source_event.clone(),
                split_ratio: ratio,
                book_cost_account: book_account_removed,
                book_cost_base: book_base_removed,
                opening_cost_basis: None,
                opening_cost_basis_base: None,
            });
        }
        quantity_reduced += consume;
        let remaining = lot.quantity - removed_signed;
        let consumed = if negative {
            remaining >= Decimal::ZERO
        } else {
            remaining <= Decimal::ZERO
        } || (lot_dust_closes && !is_significant(remaining));
        if consumed {
            fully_consumed.push(lot);
        } else {
            lot.quantity = remaining;
            lot.cost_basis -= basis_removed;
            lot.fees -= fees_removed;
            lot.taxes -= taxes_removed;
            lot.book_cost_account = lot
                .book_cost_account
                .zip(book_account_removed)
                .map(|(book, removed)| book - removed);
            lot.book_cost_base = lot
                .book_cost_base
                .zip(book_base_removed)
                .map(|(book, removed)| book - removed);
            keep.push(lot);
        }
    }
    if let Some(closed) = fully_consumed.last() {
        position.last_closed_lot = Some(closed.id.clone());
    }
    position.lots = keep;
    let allows_negative = negative || position.lots.iter().any(|l| l.quantity < Decimal::ZERO);
    recalculate_aggregates(position, allows_negative)?;
    Ok(Reduction {
        quantity_reduced,
        removed_lots,
        fully_consumed,
    })
}

/// Splits the lots a transfer delivers into those that cover `cover_abs`
/// units of an opposite position and the rest, as the receiving account's
/// cost basis method chooses them (rules §7), in the order the sender gave
/// them.
fn split_for_cover(
    lots: &[Lot],
    cover_abs: Decimal,
    method: CostBasisMethod,
) -> Result<(Vec<Lot>, Vec<Lot>), ActivityRejection> {
    let taken = units_taken(lots, |_| true, cover_abs, method)?;
    split_lots_by_cover(lots, &taken)
}

/// The effective units each of `lots` gives to a disposal of `units`, in
/// the order given: what a cost basis method decides (rules R7.1). Lots
/// `eligible` rejects give none. `units` never exceeds what the eligible
/// lots hold.
///
/// - FIFO, LIFO, HIFO: whole lots in the method's order (`relief_order`)
///   until the units run out.
/// - WAC: the same share of every lot. The last lot that gives any takes
///   what rounding left, so the units taken sum to `units` exactly.
fn units_taken(
    lots: &[Lot],
    eligible: impl Fn(&Lot) -> bool,
    units: Decimal,
    method: CostBasisMethod,
) -> Result<Vec<Decimal>, ActivityRejection> {
    let held = |lot: &Lot| {
        if eligible(lot) {
            lot.effective_quantity().abs()
        } else {
            Decimal::ZERO
        }
    };
    match method {
        CostBasisMethod::Fifo | CostBasisMethod::Lifo | CostBasisMethod::Hifo => {
            let mut takes = vec![Decimal::ZERO; lots.len()];
            let mut remaining = units;
            for index in relief_order(lots, method)? {
                let take = held(&lots[index]).min(remaining).max(Decimal::ZERO);
                remaining -= take;
                takes[index] = take;
            }
            Ok(takes)
        }
        CostBasisMethod::Wac => {
            let total: Decimal = lots.iter().map(&held).sum();
            if units >= total {
                return Ok(lots.iter().map(held).collect());
            }
            let last = lots.iter().rposition(|lot| held(lot) > Decimal::ZERO);
            let mut taken = Decimal::ZERO;
            let mut takes = Vec::with_capacity(lots.len());
            for (index, lot) in lots.iter().enumerate() {
                let lot_units = held(lot);
                let take = if lot_units.is_zero() {
                    Decimal::ZERO
                } else if Some(index) == last {
                    (units - taken).max(Decimal::ZERO).min(lot_units)
                } else {
                    proportional(lot_units, units, total)?
                };
                taken += take;
                takes.push(take);
            }
            Ok(takes)
        }
    }
}

/// The order an order-based method relieves `lots` in, as indices (rules
/// R7.2). FIFO keeps the order given: a position's lots by acquisition, or
/// the order a sender delivered them. LIFO takes the latest acquisition first
/// (ties in reverse of the order given); a transferred lot keeps the date it
/// was bought. HIFO takes the highest cost per effective unit first, charges
/// included and in the position currency, for short lots as for long ones;
/// ties go to the earliest acquisition, then the order given. Costs per unit
/// compare at `UNIT_COST_DIGITS` significant digits: equal costs reached by
/// different divisions differ in their last digits, and that must not reorder
/// them.
fn relief_order(lots: &[Lot], method: CostBasisMethod) -> Result<Vec<usize>, ActivityRejection> {
    let mut order: Vec<usize> = (0..lots.len()).collect();
    match method {
        CostBasisMethod::Lifo => {
            order.reverse();
            order.sort_by(|&a, &b| lots[b].acquisition.cmp(&lots[a].acquisition));
        }
        CostBasisMethod::Hifo => {
            let unit_costs = lots
                .iter()
                .map(|lot| {
                    let units = lot.effective_quantity().abs();
                    if units.is_zero() {
                        return Ok(Decimal::ZERO);
                    }
                    let cost = checked(arith::div(lot.cost_basis.abs(), units), "cost per unit")?;
                    Ok(cost.round_sf(UNIT_COST_DIGITS).unwrap_or(cost))
                })
                .collect::<Result<Vec<_>, ActivityRejection>>()?;
            order.sort_by(|&a, &b| {
                unit_costs[b]
                    .cmp(&unit_costs[a])
                    .then(lots[a].acquisition.cmp(&lots[b].acquisition))
            });
        }
        CostBasisMethod::Fifo | CostBasisMethod::Wac => {}
    }
    Ok(order)
}

/// Lots in storage shape: open lots from the final state plus closed lots,
/// a closure replacing the open row with the same id. Base amounts use the
/// lot's stored rate, else the acquisition-date rate.
pub fn lot_records(
    bundle: &ProjectionBundle,
    facts: &CanonicalFacts,
    fx: &FxResolver<'_>,
) -> Vec<LotRecord> {
    let base = facts.policy.base_currency.as_str();
    // Legacy parity: lots opened by composite legs (`{activity}:buy`) carry
    // no open activity; `CompiledLedger::source_of` maps such ids for stores
    // that need a real activity id.
    let activity_ids: BTreeSet<&str> = facts.activities.iter().map(|a| a.id.as_str()).collect();
    let open_activity = |event: Option<&EventId>| -> Option<ActivityId> {
        event
            .filter(|id| activity_ids.contains(id.as_str()))
            .map(|id| ActivityId::new(id.as_str()))
    };

    let mut records: BTreeMap<(AccountId, String), LotRecord> = BTreeMap::new();
    for (account_id, state) in &bundle.final_state.accounts {
        for position in state.positions.values() {
            for lot in &position.lots {
                let original_quantity = if lot.original_quantity.is_zero() {
                    lot.quantity
                } else {
                    lot.original_quantity
                };
                let fees = if lot.original_fees.is_zero() && !lot.fees.is_zero() {
                    lot.fees
                } else {
                    lot.original_fees
                };
                let taxes = if lot.original_taxes.is_zero() && !lot.taxes.is_zero() {
                    lot.taxes
                } else {
                    lot.original_taxes
                };
                // In range: the fold checked this product when the lot opened.
                let original_cost_basis = lot
                    .opening_cost_basis
                    .unwrap_or_else(|| lot.acquisition_price * original_quantity + fees + taxes);
                let rate = lot
                    .stored_fx_rate_to(base)
                    .or_else(|| fx.rate(position.currency.as_str(), base, lot.acquisition_date))
                    .unwrap_or(Decimal::ZERO);
                // A base amount outside the range reads like an unavailable rate.
                let at_rate = |value: Decimal| arith::mul(value, rate).unwrap_or(Decimal::ZERO);
                records.insert(
                    (account_id.clone(), lot.id.clone()),
                    LotRecord {
                        id: lot.id.clone(),
                        account: account_id.clone(),
                        asset: position.asset.clone(),
                        open_date: lot.acquisition_date,
                        open_activity: open_activity(lot.source_event.as_ref()),
                        original_quantity,
                        remaining_quantity: lot.quantity,
                        cost_per_unit: lot.acquisition_price,
                        original_cost_basis,
                        remaining_cost_basis: lot.cost_basis,
                        original_cost_basis_base: lot
                            .opening_cost_basis_base
                            .unwrap_or_else(|| at_rate(original_cost_basis)),
                        // The purchase converts at its acquisition rate; what
                        // is left, as adjustments moved it (rules R7.4).
                        remaining_cost_basis_base: lot
                            .stored_book_cost_in(base)
                            .unwrap_or_else(|| at_rate(lot.cost_basis)),
                        fee_allocated: fees,
                        fee_allocated_base: at_rate(fees),
                        tax_allocated: taxes,
                        tax_allocated_base: at_rate(taxes),
                        currency: position.currency.clone(),
                        fx_rate_to_base: rate,
                        fx_rate_to_account: lot.fx_rate_to_account,
                        split_ratio: lot.split_ratio,
                        close_date: None,
                        close_event: None,
                    },
                );
            }
        }
    }
    for closure in &bundle.closures {
        records.insert(
            (closure.account.clone(), closure.lot_id.clone()),
            LotRecord {
                id: closure.lot_id.clone(),
                account: closure.account.clone(),
                asset: closure.asset.clone(),
                open_date: closure.open_date,
                open_activity: open_activity(closure.open_event.as_ref()),
                original_quantity: closure.original_quantity,
                remaining_quantity: Decimal::ZERO,
                cost_per_unit: closure.cost_per_unit,
                original_cost_basis: closure.original_cost_basis,
                remaining_cost_basis: Decimal::ZERO,
                original_cost_basis_base: closure.original_cost_basis_base,
                remaining_cost_basis_base: Decimal::ZERO,
                fee_allocated: closure.fee_allocated,
                fee_allocated_base: closure.fee_allocated_base,
                tax_allocated: closure.tax_allocated,
                tax_allocated_base: closure.tax_allocated_base,
                currency: closure.currency.clone(),
                fx_rate_to_base: closure.fx_rate_to_base,
                // Legacy dropped the account rate when a lot closed.
                fx_rate_to_account: None,
                split_ratio: closure.split_ratio,
                close_date: Some(closure.close_date),
                close_event: Some(closure.close_event.clone()),
            },
        );
    }
    let mut records: Vec<LotRecord> = records.into_values().collect();
    records.sort_by(|a, b| {
        a.account
            .cmp(&b.account)
            .then_with(|| a.open_date.cmp(&b.open_date))
            .then_with(|| a.id.cmp(&b.id))
    });
    records
}
