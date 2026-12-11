//! Arithmetic behind the calculated rebalancing worksheet.
//!
//! Implements §4 of `docs/features/allocations/self-directed-rebalancing-design.md`.
//! Everything here is a pure function over inputs the service has already
//! resolved: no repositories, no clock, no currency conversion. The service
//! fetches the drift report, the taxonomy contributions, prices and
//! constraints, and hands them over as the structs below.
//!
//! The product boundary this file has to hold: it spreads amounts the user's
//! own target implies, over securities the user marked eligible, by a rule the
//! user picked. It never ranks, scores or chooses between securities.

use std::collections::{HashMap, HashSet};

use rust_decimal::Decimal;

use super::model::{
    AccountFundingShortfall, AdjustmentScaling, UnresolvedCategoryAmount, UnresolvedReason,
    WorksheetAccountFunding, WorksheetDirection, WorksheetMode,
};

/// A target category as the calculation sees it, taken from the drift report.
#[derive(Debug, Clone)]
pub struct CategoryTarget {
    pub category_id: String,
    pub category_name: String,
    pub target_bps: i32,
    pub current_value: Decimal,
    /// The taxonomy's cash sleeve. No security carries it, so the allocation
    /// rule has nothing to spread its gap over — it is filled by the cash left
    /// after the increases, and by what the reductions raise.
    pub is_cash: bool,
}

/// Where one security's units sit, and whether they may be reduced.
#[derive(Debug, Clone)]
pub struct PositionInput {
    pub account_id: String,
    pub quantity: Decimal,
    /// False when a do-not-sell or avoid-selling constraint from #1177 covers
    /// this position. Eligibility never sets this — it gates increases only.
    pub can_reduce: bool,
}

/// A recorded security: what it is worth in each category, what a unit costs,
/// and where its units sit.
#[derive(Debug, Clone)]
pub struct SecurityInput {
    pub asset_id: String,
    pub symbol: String,
    /// Base currency, contract multiplier already applied. `None` when no
    /// usable price could be resolved.
    pub unit_price: Option<Decimal>,
    /// Chosen by the user as able to receive increases (§4.1).
    pub is_eligible_for_increase: bool,
    /// Value attributed to each category, in base currency. A security
    /// classified across several categories appears once per category.
    pub category_values: Vec<(String, Decimal)>,
    pub positions: Vec<PositionInput>,
}

impl SecurityInput {
    fn value_in(&self, category_id: &str) -> Decimal {
        self.category_values
            .iter()
            .find(|(id, _)| id == category_id)
            .map(|(_, value)| *value)
            .unwrap_or(Decimal::ZERO)
    }

    fn reducible_quantity(&self) -> Decimal {
        self.positions
            .iter()
            .filter(|position| position.can_reduce)
            .map(|position| position.quantity)
            .sum()
    }
}

/// One category's share of what a security should be adjusted by, before the
/// per-security amounts are combined (§4.5).
#[derive(Debug, Clone, PartialEq)]
pub struct Intent {
    pub asset_id: String,
    pub category_id: String,
    /// Signed: positive increases the position, negative reduces it.
    pub amount: Decimal,
}

/// The gap between a category's target value and what it currently holds
/// (§4.2). Positive means underweight, so the category wants an increase.
///
/// `planning_total` rather than the drift report's total, because the two
/// differ when the taxonomy has no cash sleeve and the cash being deployed
/// widens the basis.
pub fn category_gaps(
    categories: &[CategoryTarget],
    planning_total: Decimal,
) -> Vec<(String, Decimal)> {
    categories
        .iter()
        .map(|category| {
            (
                category.category_id.clone(),
                target_value(category.target_bps, planning_total) - category.current_value,
            )
        })
        .collect()
}

/// A category's target value, T(c) in §4.2.
fn target_value(target_bps: i32, planning_total: Decimal) -> Decimal {
    Decimal::from(target_bps) / Decimal::from(10_000) * planning_total
}

/// Spreads one category's gap across the securities that carry it, in
/// proportion to what each already holds of that category (§4.2).
///
/// ```text
/// weight_i    = value_i,c / Σ_j value_j,c
/// intent_i,c  = category_gap(c) × weight_i
/// ```
///
/// Returns the reason instead when the gap cannot be placed at all, which the
/// caller turns into an unresolved category amount (§4.4).
pub fn split_gap(
    category_id: &str,
    gap: Decimal,
    securities: &[SecurityInput],
) -> Result<Vec<Intent>, UnresolvedReason> {
    split_gap_among(category_id, gap, securities.iter())
}

/// [`split_gap`] over borrowed securities, so a weighted category can run the
/// rule over its rest alone.
fn split_gap_among<'a>(
    category_id: &str,
    gap: Decimal,
    securities: impl Iterator<Item = &'a SecurityInput>,
) -> Result<Vec<Intent>, UnresolvedReason> {
    if gap == Decimal::ZERO {
        return Ok(Vec::new());
    }

    let direction = if gap > Decimal::ZERO {
        WorksheetDirection::Increase
    } else {
        WorksheetDirection::Reduce
    };

    let exposed: Vec<&SecurityInput> = securities
        .filter(|security| security.value_in(category_id) > Decimal::ZERO)
        .collect();
    if exposed.is_empty() {
        return Err(UnresolvedReason::NoRecordedSecurity);
    }

    // Eligibility gates increases and never restricts reductions (§4.1). A
    // reduction needs somewhere to draw from instead, so a position covered by
    // a do-not-sell constraint is not a carrier either.
    let permitted: Vec<&SecurityInput> = exposed
        .into_iter()
        .filter(|security| match direction {
            WorksheetDirection::Increase => security.is_eligible_for_increase,
            WorksheetDirection::Reduce => security.reducible_quantity() > Decimal::ZERO,
        })
        .collect();
    if permitted.is_empty() {
        return Err(UnresolvedReason::NoEligibleSecurity);
    }

    let carriers: Vec<&SecurityInput> = permitted
        .into_iter()
        .filter(|security| {
            security
                .unit_price
                .is_some_and(|price| price > Decimal::ZERO)
        })
        .collect();
    if carriers.is_empty() {
        return Err(UnresolvedReason::NoUsablePrice);
    }

    let total: Decimal = carriers
        .iter()
        .map(|security| security.value_in(category_id))
        .sum();
    // Allocating by current holding proportions needs proportions to work
    // from. Carriers worth nothing give none, and inventing a split between
    // them would be the app choosing between securities.
    if total <= Decimal::ZERO {
        return Err(UnresolvedReason::NoRecordedSecurity);
    }

    Ok(carriers
        .iter()
        .map(|security| Intent {
            asset_id: security.asset_id.clone(),
            category_id: category_id.to_string(),
            amount: gap * security.value_in(category_id) / total,
        })
        .collect())
}

/// Combines every category's intent for a security into the one amount that
/// gets applied to it (§4.5).
///
/// A security classified 60 % equity / 40 % fixed income moves both categories
/// once, by the amount actually applied to it — so the projection is
/// recalculated from these combined amounts, never from the intents that
/// produced them.
pub fn combine_intents(intents: &[Intent]) -> HashMap<String, Decimal> {
    let mut combined: HashMap<String, Decimal> = HashMap::new();
    for intent in intents {
        *combined.entry(intent.asset_id.clone()).or_default() += intent.amount;
    }
    combined
}

/// Runs §4.2 over every category, keeping the intents that placed and the
/// amounts that did not.
pub fn spread_gaps(
    categories: &[CategoryTarget],
    planning_total: Decimal,
    securities: &[SecurityInput],
) -> (Vec<Intent>, Vec<UnresolvedCategoryAmount>) {
    spread_gaps_where(
        categories,
        planning_total,
        securities,
        |_| true,
        &ResolvedWeights::default(),
        WeightedStep::Increases,
    )
}

/// [`spread_gaps`], restricted to the gaps a pass is allowed to act on.
///
/// The first pass only fills underweight categories, since cash cannot create
/// a reduction. A gap the pass skips is not unresolved — it is simply not this
/// pass's business.
///
/// A category with security weights is split by its parts instead
/// ([`split_weighted_category`]); every other category goes through §4.2
/// exactly as before.
fn spread_gaps_where(
    categories: &[CategoryTarget],
    planning_total: Decimal,
    securities: &[SecurityInput],
    accept: impl Fn(Decimal) -> bool,
    weights: &ResolvedWeights,
    step: WeightedStep<'_>,
) -> (Vec<Intent>, Vec<UnresolvedCategoryAmount>) {
    let mut intents = Vec::new();
    let mut unresolved = Vec::new();

    let is_cash: HashMap<&str, bool> = categories
        .iter()
        .map(|category| (category.category_id.as_str(), category.is_cash))
        .collect();

    for (category_id, gap) in category_gaps(categories, planning_total) {
        if !accept(gap) {
            continue;
        }
        // The cash sleeve is not filled by buying a security, so its gap is
        // neither spread nor unresolved. Deploying less cash and raising more
        // through reductions is what moves it.
        if is_cash.get(category_id.as_str()).copied().unwrap_or(false) {
            continue;
        }
        if let Some((weighted, category)) = weights.in_category(&category_id).and_then(|weighted| {
            categories
                .iter()
                .find(|candidate| candidate.category_id == category_id)
                .map(|category| (weighted, category))
        }) {
            let (placed, left) = split_weighted_category(
                category,
                gap,
                planning_total,
                securities,
                weighted,
                weights,
                step,
            );
            intents.extend(placed);
            unresolved.extend(left);
            continue;
        }
        match split_gap(&category_id, gap, securities) {
            Ok(placed) => intents.extend(placed),
            Err(reason) => {
                let category = categories
                    .iter()
                    .find(|candidate| candidate.category_id == category_id);
                unresolved.push(UnresolvedCategoryAmount {
                    category_id: category_id.clone(),
                    category_name: category
                        .map(|category| category.category_name.clone())
                        .unwrap_or_else(|| category_id.clone()),
                    amount: gap,
                    reason,
                });
            }
        }
    }

    (intents, unresolved)
}

// ── Security weights ─────────────────────────────────────────────────────────
//
// Security-level targets, as the design note of PR #2600 describes them
// (`docs/features/allocations/security-level-targets-design.md`, sections 3
// and 4). A category may carry weights for some of its securities, in bps of
// the category. Each weighted security, and the rest of the category, is a
// part with its own target; only the split inside the category changes. The
// category gaps, the passes and the limits of §4.6 stay as they are. A
// category without weights would have a single part, the rest at 100 %, which
// is §4.2; it is still split by `split_gap` directly.

/// One security's weight inside one category of the target, in bps of that
/// category rather than of the portfolio.
#[derive(Debug, Clone, PartialEq)]
pub struct SecurityWeight {
    pub category_id: String,
    pub asset_id: String,
    pub weight_bps: i32,
}

/// The security weights of a target, as the service hands them over.
#[derive(Debug, Clone, Default)]
pub struct SecurityWeights {
    pub weights: Vec<SecurityWeight>,
    /// The taxonomy assignment of each weighted security not held in scope,
    /// as (category, share) pairs. A held security is projected by the values
    /// it carries; one not held carries none, so its amount is projected by
    /// this instead (note, section 4.1).
    pub unheld_assignments: HashMap<String, Vec<(String, Decimal)>>,
}

/// Weights the calculation cannot work from.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SecurityWeightError {
    #[error("weight of {asset_id} in {category_id} is {weight_bps} bps, outside 0 to 10000")]
    OutOfRange {
        category_id: String,
        asset_id: String,
        weight_bps: i32,
    },
    #[error("{asset_id} is weighted more than once in {category_id}")]
    Duplicate {
        category_id: String,
        asset_id: String,
    },
    #[error("weights in {category_id} add up to more than 10000 bps")]
    AboveCategory { category_id: String },
    #[error("{category_id} is not a category of the target")]
    UnknownCategory { category_id: String },
    #[error("{category_id} is the cash category, which no security carries")]
    CashCategory { category_id: String },
}

/// Security weights checked against the target and the securities in scope,
/// ready for [`run_weighted_sequence`]. Built by [`resolve_security_weights`];
/// the default has no weights at all.
#[derive(Debug, Clone, Default)]
pub struct ResolvedWeights {
    /// Category id → (asset id, weight as a fraction of the category), ordered
    /// by asset id. Only categories with at least one applicable weight.
    by_category: HashMap<String, Vec<(String, Decimal)>>,
    /// Asset id → (category id, share), shares adding up to one.
    unheld_assignments: HashMap<String, Vec<(String, Decimal)>>,
}

impl ResolvedWeights {
    fn in_category(&self, category_id: &str) -> Option<&[(String, Decimal)]> {
        self.by_category.get(category_id).map(Vec::as_slice)
    }

    /// The share of a security's amount that lands in a category: by the
    /// values it carries when it is held, by its assignment when it is not.
    fn share_of(&self, security: &SecurityInput, category_id: &str) -> Decimal {
        let classified = classified_value(security);
        if classified > Decimal::ZERO {
            return security.value_in(category_id) / classified;
        }
        self.unheld_assignments
            .get(&security.asset_id)
            .and_then(|shares| shares.iter().find(|(id, _)| id == category_id))
            .map(|(_, share)| *share)
            .unwrap_or(Decimal::ZERO)
    }
}

fn classified_value(security: &SecurityInput) -> Decimal {
    security
        .category_values
        .iter()
        .map(|(_, value)| *value)
        .sum()
}

/// Checks the weights and keeps those that apply.
///
/// Inconsistent weights are an error: outside 0 to 10 000 bps, twice for the
/// same security and category, more than 10 000 bps in one category (the rest
/// would be negative), on a category the target does not have, or on its cash
/// category. A weight on a security that is not in scope, or not classified in
/// the category, does not apply and its share stays in the rest (note,
/// section 3.1, rule 6).
pub fn resolve_security_weights(
    input: &SecurityWeights,
    categories: &[CategoryTarget],
    securities: &[SecurityInput],
) -> Result<ResolvedWeights, SecurityWeightError> {
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let mut totals: HashMap<&str, i64> = HashMap::new();
    for weight in &input.weights {
        if !(0..=10_000).contains(&weight.weight_bps) {
            return Err(SecurityWeightError::OutOfRange {
                category_id: weight.category_id.clone(),
                asset_id: weight.asset_id.clone(),
                weight_bps: weight.weight_bps,
            });
        }
        let Some(category) = categories
            .iter()
            .find(|category| category.category_id == weight.category_id)
        else {
            return Err(SecurityWeightError::UnknownCategory {
                category_id: weight.category_id.clone(),
            });
        };
        if category.is_cash {
            return Err(SecurityWeightError::CashCategory {
                category_id: weight.category_id.clone(),
            });
        }
        if !seen.insert((&weight.category_id, &weight.asset_id)) {
            return Err(SecurityWeightError::Duplicate {
                category_id: weight.category_id.clone(),
                asset_id: weight.asset_id.clone(),
            });
        }
        let total = totals.entry(&weight.category_id).or_default();
        *total += i64::from(weight.weight_bps);
        if *total > 10_000 {
            return Err(SecurityWeightError::AboveCategory {
                category_id: weight.category_id.clone(),
            });
        }
    }

    let mut resolved = ResolvedWeights {
        by_category: HashMap::new(),
        unheld_assignments: input
            .unheld_assignments
            .iter()
            .filter_map(|(asset_id, shares)| {
                let total: Decimal = shares
                    .iter()
                    .map(|(_, share)| *share)
                    .filter(|share| *share > Decimal::ZERO)
                    .sum();
                (total > Decimal::ZERO).then(|| {
                    // One share per category, so the projection and
                    // `share_of` read the same figure.
                    let mut normalized: Vec<(String, Decimal)> = Vec::new();
                    for (category_id, share) in
                        shares.iter().filter(|(_, share)| *share > Decimal::ZERO)
                    {
                        match normalized.iter_mut().find(|(id, _)| id == category_id) {
                            Some((_, merged)) => *merged += *share / total,
                            None => normalized.push((category_id.clone(), *share / total)),
                        }
                    }
                    (asset_id.clone(), normalized)
                })
            })
            .collect(),
    };

    for weight in &input.weights {
        let applies = securities
            .iter()
            .find(|security| security.asset_id == weight.asset_id)
            .is_some_and(|security| {
                resolved.share_of(security, &weight.category_id) > Decimal::ZERO
            });
        if applies {
            resolved
                .by_category
                .entry(weight.category_id.clone())
                .or_default()
                .push((
                    weight.asset_id.clone(),
                    Decimal::from(weight.weight_bps) / Decimal::from(10_000),
                ));
        }
    }
    for weighted in resolved.by_category.values_mut() {
        weighted.sort_by(|left, right| left.0.cmp(&right.0));
    }

    Ok(resolved)
}

/// Which pass a weighted category is split for (§4.5).
#[derive(Debug, Clone, Copy)]
enum WeightedStep<'a> {
    /// Invest cash, and Rebalance step 1: an underweight category is filled
    /// toward the targets of its parts, never past them.
    Increases,
    /// Rebalance step 2, measured on the projection after step 1. `applied`
    /// holds the amounts step 1 placed on each security.
    Rebalance {
        applied: &'a HashMap<String, Decimal>,
    },
}

/// A weighted security of a category, or the rest of it (note, section 3.0).
#[derive(Debug, Clone)]
struct Part<'a> {
    /// `None` for the rest: the securities of the category without a weight.
    security: Option<&'a SecurityInput>,
    /// Target value of the part minus the value it holds in the category.
    gap: Decimal,
    /// Whether the part can take an increase, and why not.
    can_take: Result<(), UnresolvedReason>,
    /// Whether the part can give a reduction, and why not.
    can_give: Result<(), UnresolvedReason>,
    /// The largest sale the part can offer before §4.6 step 1 would cut it.
    reducible_value: Decimal,
}

/// What a security could sell. Whole security rather than its share of one
/// category: an intent is an amount on the security (§4.2), and §4.6 step 1
/// caps the security's net amount against its whole reducible position.
fn reducible_value(security: &SecurityInput) -> Decimal {
    security
        .unit_price
        .filter(|price| *price > Decimal::ZERO)
        .map(|price| price * security.reducible_quantity())
        .unwrap_or(Decimal::ZERO)
}

/// The parts of a weighted category. The rest's gap is what the weighted
/// parts leave of the category gap, so the parts' gaps always add up to the
/// category gap of §4.2, whatever the category holds outside the securities in
/// scope.
fn category_parts<'a>(
    category: &CategoryTarget,
    category_gap: Decimal,
    planning_total: Decimal,
    securities: &'a [SecurityInput],
    weighted: &[(String, Decimal)],
    weights: &ResolvedWeights,
    applied: Option<&HashMap<String, Decimal>>,
) -> Vec<Part<'a>> {
    let category_id = category.category_id.as_str();
    let category_target = target_value(category.target_bps, planning_total);

    let mut parts: Vec<Part<'a>> = weighted
        .iter()
        .filter_map(|(asset_id, fraction)| {
            let security = securities
                .iter()
                .find(|security| &security.asset_id == asset_id)?;
            let share = weights.share_of(security, category_id);
            let placed = applied
                .and_then(|applied| applied.get(asset_id))
                .copied()
                .unwrap_or(Decimal::ZERO);
            let value = security.value_in(category_id) + placed * share;
            Some(Part {
                security: Some(security),
                gap: *fraction * category_target - value,
                // A weighted security takes its share whether or not it is
                // held: with no holdings to split by, its part buys it.
                can_take: if !security.is_eligible_for_increase {
                    Err(UnresolvedReason::NoEligibleSecurity)
                } else if !security
                    .unit_price
                    .is_some_and(|price| price > Decimal::ZERO)
                {
                    Err(UnresolvedReason::NoUsablePrice)
                } else {
                    Ok(())
                },
                can_give: split_gap_among(
                    category_id,
                    Decimal::NEGATIVE_ONE,
                    std::iter::once(security),
                )
                .map(|_| ()),
                reducible_value: reducible_value(security),
            })
        })
        .collect();

    let weighted_gaps: Decimal = parts.iter().map(|part| part.gap).sum();
    let rest = rest_members(securities, weighted);
    parts.push(Part {
        security: None,
        gap: category_gap - weighted_gaps,
        can_take: split_gap_among(category_id, Decimal::ONE, rest.iter().copied()).map(|_| ()),
        can_give: split_gap_among(category_id, Decimal::NEGATIVE_ONE, rest.iter().copied())
            .map(|_| ()),
        reducible_value: rest_reducible_value(category_id, &rest),
    });
    parts
}

/// What the rest can sell once its sale is split by §4.2. The split gives each
/// security a fixed share of the sale, so the sale stops when the first one
/// runs out of what it can sell; offering more would let §4.6 step 1 cut the
/// sale and not the purchase it pays for.
fn rest_reducible_value(category_id: &str, rest: &[&SecurityInput]) -> Decimal {
    let Ok(split) = split_gap_among(category_id, Decimal::NEGATIVE_ONE, rest.iter().copied())
    else {
        return Decimal::ZERO;
    };
    split
        .iter()
        .filter_map(|intent| {
            let security = rest
                .iter()
                .find(|security| security.asset_id == intent.asset_id)?;
            let share_of_sale = -intent.amount;
            (share_of_sale > Decimal::ZERO).then(|| reducible_value(security) / share_of_sale)
        })
        .min()
        .unwrap_or(Decimal::ZERO)
}

/// The securities of a category's rest: every security without a weight in
/// it. [`split_gap_among`] keeps only those that carry the category.
fn rest_members<'a>(
    securities: &'a [SecurityInput],
    weighted: &[(String, Decimal)],
) -> Vec<&'a SecurityInput> {
    securities
        .iter()
        .filter(|security| !weighted.iter().any(|(id, _)| id == &security.asset_id))
        .collect()
}

/// Amounts per part, and what the category could not place.
#[derive(Debug, Clone)]
struct PartFill {
    amounts: Vec<Decimal>,
    /// Signed like the category gap.
    unresolved: Decimal,
}

/// Moves a category toward its target through its parts (note, section 3.3).
///
/// ```text
/// E             = parts on the category's side of their target that can act
/// f             = min(1, category_gap / Σ_{q∈E} gap(q))
/// amount(p)     = f × gap(p)                 for p in E
/// unresolved    = category_gap − Σ amount(p)
/// ```
///
/// No part moves past its own target, and the category only moves toward its
/// own. When a part cannot act, the others take its share up to their own
/// targets and what is left is unresolved.
fn fill_toward_targets(parts: &[Part], category_gap: Decimal) -> PartFill {
    let mut amounts = vec![Decimal::ZERO; parts.len()];
    if category_gap == Decimal::ZERO {
        return PartFill {
            amounts,
            unresolved: Decimal::ZERO,
        };
    }

    let increase = category_gap > Decimal::ZERO;
    let acts = |part: &Part| {
        if increase {
            part.gap > Decimal::ZERO && part.can_take.is_ok()
        } else {
            part.gap < Decimal::ZERO && part.can_give.is_ok()
        }
    };
    let room: Decimal = parts
        .iter()
        .filter(|part| acts(part))
        .map(|part| part.gap)
        .sum();

    // f < 1: the acting parts share the whole category gap, nothing is left.
    let factor = if room.abs() > category_gap.abs() {
        category_gap / room
    } else {
        Decimal::ONE
    };
    for (amount, part) in amounts.iter_mut().zip(parts) {
        if acts(part) {
            *amount = part.gap * factor;
        }
    }
    PartFill {
        amounts,
        unresolved: if factor < Decimal::ONE {
            Decimal::ZERO
        } else {
            category_gap - room
        },
    }
}

/// Exchange between the parts of a category (note, section 3.3, step 2,
/// second piece). Parts still above their target that can give a reduction,
/// and parts still below it that can take an increase, exchange equal
/// amounts, each side in proportion. A part above its target offers no more
/// than it can actually sell, less what `moved` already reduces it by.
fn exchange_between_parts(parts: &[Part], moved: &[Decimal]) -> Vec<Decimal> {
    let after: Vec<Decimal> = parts
        .iter()
        .zip(moved)
        .map(|(part, moved)| part.gap - *moved)
        .collect();
    let offers: Vec<Decimal> = parts
        .iter()
        .zip(&after)
        .zip(moved)
        .map(|((part, after), moved)| {
            if *after < Decimal::ZERO && part.can_give.is_ok() {
                (-*after)
                    .min(part.reducible_value + (*moved).min(Decimal::ZERO))
                    .max(Decimal::ZERO)
            } else {
                Decimal::ZERO
            }
        })
        .collect();
    let needs: Vec<Decimal> = parts
        .iter()
        .zip(&after)
        .map(|(part, after)| {
            if *after > Decimal::ZERO && part.can_take.is_ok() {
                *after
            } else {
                Decimal::ZERO
            }
        })
        .collect();

    let offered: Decimal = offers.iter().copied().sum();
    let needed: Decimal = needs.iter().copied().sum();
    let exchanged = offered.min(needed);
    if exchanged <= Decimal::ZERO {
        return vec![Decimal::ZERO; parts.len()];
    }
    offers
        .iter()
        .zip(&needs)
        .map(|(offer, need)| exchanged * *need / needed - exchanged * *offer / offered)
        .collect()
}

/// Rebalance step 2 in a weighted category, with the class bound (default
/// choice 1 of the S1 milestone, note section 3.3): a category move toward
/// the category's own target, then an exchange between its parts. The
/// category never moves away from its target before the limits.
///
/// To drop the bound, replace the one call to this function with a per-part
/// move: every part that can act moves by its own gap.
fn bounded_step_two(parts: &[Part], category_move: &PartFill) -> Vec<Decimal> {
    exchange_between_parts(parts, &category_move.amounts)
        .into_iter()
        .zip(&category_move.amounts)
        .map(|(exchanged, moved)| exchanged + *moved)
        .collect()
}

/// The order unresolved reasons are reported in, one entry per reason.
const REASON_ORDER: [UnresolvedReason; 3] = [
    UnresolvedReason::NoRecordedSecurity,
    UnresolvedReason::NoEligibleSecurity,
    UnresolvedReason::NoUsablePrice,
];

/// Parts below their target that cannot take an increase, with the reason and
/// how far below they are.
fn blocked_below<'a>(parts: &'a [Part]) -> impl Iterator<Item = (&'a UnresolvedReason, Decimal)> {
    parts.iter().filter_map(|part| match &part.can_take {
        Err(reason) if part.gap > Decimal::ZERO => Some((reason, part.gap)),
        _ => None,
    })
}

/// Parts above their target that cannot give a reduction, with the reason and
/// how far above they are.
fn blocked_above<'a>(parts: &'a [Part]) -> impl Iterator<Item = (&'a UnresolvedReason, Decimal)> {
    parts.iter().filter_map(|part| match &part.can_give {
        Err(reason) if part.gap < Decimal::ZERO => Some((reason, -part.gap)),
        _ => None,
    })
}

/// Splits an unresolved amount between the reasons of the parts that left it,
/// in proportion to how far each is from its target: one entry per reason.
fn unresolved_by_reason<'a>(
    category: &CategoryTarget,
    amount: Decimal,
    blocked: impl Iterator<Item = (&'a UnresolvedReason, Decimal)>,
) -> Vec<UnresolvedCategoryAmount> {
    if amount == Decimal::ZERO {
        return Vec::new();
    }
    let mut by_reason = [Decimal::ZERO; REASON_ORDER.len()];
    for (reason, distance) in blocked {
        if let Some(index) = REASON_ORDER.iter().position(|known| known == reason) {
            by_reason[index] += distance;
        }
    }
    let total: Decimal = by_reason.iter().copied().sum();
    let entry = |reason: &UnresolvedReason, amount: Decimal| UnresolvedCategoryAmount {
        category_id: category.category_id.clone(),
        category_name: category.category_name.clone(),
        amount,
        reason: reason.clone(),
    };
    // Every unresolved amount comes from a part that cannot act, so this only
    // guards against an amount nobody could be blamed for being dropped.
    if total <= Decimal::ZERO {
        return vec![entry(&UnresolvedReason::NoRecordedSecurity, amount)];
    }
    REASON_ORDER
        .iter()
        .zip(by_reason)
        .filter(|(_, distance)| *distance > Decimal::ZERO)
        .map(|(reason, distance)| entry(reason, amount * distance / total))
        .collect()
}

/// What a category could not place, as §4.4 reports it today: the part of the
/// category gap its parts could not carry.
fn category_unresolved(
    category: &CategoryTarget,
    parts: &[Part],
    unresolved: Decimal,
) -> Vec<UnresolvedCategoryAmount> {
    if unresolved > Decimal::ZERO {
        unresolved_by_reason(category, unresolved, blocked_below(parts))
    } else {
        unresolved_by_reason(category, unresolved, blocked_above(parts))
    }
}

/// Unresolved parts (default choice 2 of the S1 milestone, note section 3.3):
/// in Rebalance step 2, a part below its target that cannot take an increase
/// is unresolved for its category by everything it is short of, even when the
/// category as a whole is on target, so the user sees why the other parts did
/// not move. A reduction the category could not place stays as
/// [`category_unresolved`] reports it.
///
/// To drop the choice, call [`category_unresolved`] in its place.
fn unresolved_parts(
    category: &CategoryTarget,
    parts: &[Part],
    move_unresolved: Decimal,
) -> Vec<UnresolvedCategoryAmount> {
    let mut unresolved = if move_unresolved < Decimal::ZERO {
        category_unresolved(category, parts, move_unresolved)
    } else {
        Vec::new()
    };
    let shortfall: Decimal = blocked_below(parts).map(|(_, gap)| gap).sum();
    unresolved.extend(unresolved_by_reason(
        category,
        shortfall,
        blocked_below(parts),
    ));
    unresolved
}

/// Splits one weighted category for a pass, and turns the parts' amounts into
/// intents: a weighted security's amount goes to it, the rest's amount is
/// spread over the rest by §4.2.
fn split_weighted_category(
    category: &CategoryTarget,
    category_gap: Decimal,
    planning_total: Decimal,
    securities: &[SecurityInput],
    weighted: &[(String, Decimal)],
    weights: &ResolvedWeights,
    step: WeightedStep<'_>,
) -> (Vec<Intent>, Vec<UnresolvedCategoryAmount>) {
    let applied = match step {
        WeightedStep::Increases => None,
        WeightedStep::Rebalance { applied } => Some(applied),
    };
    let parts = category_parts(
        category,
        category_gap,
        planning_total,
        securities,
        weighted,
        weights,
        applied,
    );
    let category_move = fill_toward_targets(&parts, category_gap);
    let (amounts, unresolved) = match step {
        WeightedStep::Increases => (
            category_move.amounts.clone(),
            category_unresolved(category, &parts, category_move.unresolved),
        ),
        WeightedStep::Rebalance { .. } => (
            bounded_step_two(&parts, &category_move),
            unresolved_parts(category, &parts, category_move.unresolved),
        ),
    };

    let category_id = category.category_id.as_str();
    let rest = rest_members(securities, weighted);
    let intents = parts
        .iter()
        .zip(amounts)
        .filter(|(_, amount)| *amount != Decimal::ZERO)
        .flat_map(|(part, amount)| match part.security {
            Some(security) => vec![Intent {
                asset_id: security.asset_id.clone(),
                category_id: category_id.to_string(),
                amount,
            }],
            // The rest only receives an amount on a side it can act on.
            None => split_gap_among(category_id, amount, rest.iter().copied()).unwrap_or_default(),
        })
        .collect();
    (intents, unresolved)
}

/// Adds to the projection what step 1 placed on weighted securities not held
/// in scope. [`project_categories`] leaves them out, since they carry no value
/// to spread by; their assignment says where the amount lands (note, section
/// 4.1).
fn project_unheld_weighted(
    mut categories: Vec<CategoryTarget>,
    securities: &[SecurityInput],
    applied: &HashMap<String, Decimal>,
    weights: &ResolvedWeights,
) -> Vec<CategoryTarget> {
    for security in securities {
        if classified_value(security) > Decimal::ZERO {
            continue;
        }
        let Some(amount) = applied.get(&security.asset_id).copied() else {
            continue;
        };
        for (category_id, share) in weights
            .unheld_assignments
            .get(&security.asset_id)
            .into_iter()
            .flatten()
        {
            if let Some(category) = categories
                .iter_mut()
                .find(|category| &category.category_id == category_id)
            {
                category.current_value += amount * *share;
            }
        }
    }
    categories
}

// ── Pass sequence (§4.5) ─────────────────────────────────────────────────────

/// Recomputes each category's current value from the amounts actually applied
/// to securities (§4.5).
///
/// A multi-category security's amount is spread by its own classification, so
/// a security classified 60 % equity / 40 % fixed income moves both categories
/// once, by the amount applied to it — never by the per-category intents that
/// produced that amount.
pub fn project_categories(
    categories: &[CategoryTarget],
    securities: &[SecurityInput],
    applied: &HashMap<String, Decimal>,
    cash_drawdown: Option<(&str, Decimal)>,
) -> Vec<CategoryTarget> {
    let mut deltas: HashMap<String, Decimal> = HashMap::new();

    for security in securities {
        let Some(amount) = applied.get(&security.asset_id).copied() else {
            continue;
        };
        let classified: Decimal = security
            .category_values
            .iter()
            .map(|(_, value)| *value)
            .sum();
        if amount == Decimal::ZERO || classified <= Decimal::ZERO {
            continue;
        }
        for (category_id, value) in &security.category_values {
            *deltas.entry(category_id.clone()).or_default() += amount * *value / classified;
        }
    }

    // Cash spent leaves the cash sleeve. Without this the second pass would
    // still see the cash sitting there and keep reducing to fill categories the
    // first pass already filled.
    if let Some((cash_category_id, drawn)) = cash_drawdown {
        *deltas.entry(cash_category_id.to_string()).or_default() -= drawn;
    }

    categories
        .iter()
        .map(|category| CategoryTarget {
            current_value: category.current_value
                + deltas
                    .get(&category.category_id)
                    .copied()
                    .unwrap_or(Decimal::ZERO),
            ..category.clone()
        })
        .collect()
}

/// What the pass sequence needs to know.
#[derive(Debug, Clone)]
pub struct SequenceInput<'a> {
    pub mode: WorksheetMode,
    pub categories: &'a [CategoryTarget],
    pub securities: &'a [SecurityInput],
    pub planning_total: Decimal,
    /// Recorded cash the user selected for deployment. Already sitting in the
    /// cash sleeve, so deploying it draws that sleeve down.
    pub cash: Decimal,
    /// Hypothetical cash not recorded anywhere yet, keyed by the account it
    /// would arrive in. It arrives in the sleeve before it is deployed, so it
    /// must not be drawn out of a balance that never held it.
    ///
    /// The passes only need the total — accounts are decided afterwards
    /// ([`assign_accounts`]). The split is carried this far so that the total
    /// the sequence spends and the amounts
    /// [`account_funding_shortfalls`] checks can never disagree.
    pub external_cash: &'a HashMap<String, Decimal>,
    /// The taxonomy's cash sleeve, when it has one. The second pass has to see
    /// what the first one spent.
    pub cash_category_id: Option<String>,
}

impl SequenceInput<'_> {
    fn external_total(&self) -> Decimal {
        self.external_cash.values().sum()
    }

    fn deployable_cash(&self) -> Decimal {
        self.cash + self.external_total()
    }
}

#[derive(Debug, Clone)]
pub struct SequenceOutput {
    pub increases: Vec<DraftIncrease>,
    pub reductions: Vec<DraftReduction>,
    pub unresolved: Vec<UnresolvedCategoryAmount>,
    /// The share of the first pass's intents the cash could pay for, when it
    /// could not pay for all of them. Stated in the result (§4.6).
    pub cash_factor: Option<Decimal>,
}

fn sorted_by_asset(amounts: HashMap<String, Decimal>) -> Vec<(String, Decimal)> {
    let mut sorted: Vec<(String, Decimal)> = amounts.into_iter().collect();
    sorted.sort_by(|left, right| left.0.cmp(&right.0));
    sorted
}

/// Runs the mode's pass sequence (§4.5).
///
/// **Invest cash** runs one pass. **Rebalance** runs a fixed sequence of
/// exactly two, cash first. It is fixed, not a loop: nothing is recalculated
/// again after the second pass, and the number of passes never depends on the
/// result.
pub fn run_sequence(input: &SequenceInput) -> SequenceOutput {
    run_weighted_sequence(input, &ResolvedWeights::default())
}

/// [`run_sequence`] for a target with security weights. Only the split inside
/// a weighted category changes: the passes, the cash factor and their number
/// stay as they are, and a category without weights is split as before.
pub fn run_weighted_sequence(input: &SequenceInput, weights: &ResolvedWeights) -> SequenceOutput {
    // Pass 1 — deploy the selected cash against the gaps. Only underweight
    // categories are filled, since cash cannot create a reduction.
    let (intents, unresolved) = spread_gaps_where(
        input.categories,
        input.planning_total,
        input.securities,
        |gap| gap > Decimal::ZERO,
        weights,
        WeightedStep::Increases,
    );
    let mut cash_intents = combine_intents(&intents);

    // The cash is what it is. When the gaps ask for more, every intent is
    // scaled by the same factor — dropping one would be a choice between
    // securities.
    let available = input.deployable_cash();
    let wanted: Decimal = cash_intents.values().sum();
    let deployed = wanted.min(available);
    let cash_factor = (wanted > available && wanted > Decimal::ZERO).then(|| available / wanted);
    if let Some(factor) = cash_factor {
        for amount in cash_intents.values_mut() {
            *amount *= factor;
        }
    }

    let mut increases: Vec<DraftIncrease> = sorted_by_asset(cash_intents.clone())
        .into_iter()
        .filter(|(_, amount)| *amount > Decimal::ZERO)
        .map(|(asset_id, amount)| DraftIncrease { asset_id, amount })
        .collect();

    if input.mode == WorksheetMode::InvestCash {
        return SequenceOutput {
            increases,
            reductions: Vec::new(),
            unresolved,
            cash_factor,
        };
    }

    // Pass 2 — reductions cover the differences the cash did not, and fund the
    // increases those differences imply.
    let projected = project_categories(
        input.categories,
        input.securities,
        &cash_intents,
        // External cash lands in the sleeve on its way out, so only the part
        // that was already recorded there is actually drawn down. Deploying
        // less than the contribution leaves the sleeve fuller than it started.
        input
            .cash_category_id
            .as_deref()
            .map(|category_id| (category_id, deployed - input.external_total())),
    );
    let projected = project_unheld_weighted(projected, input.securities, &cash_intents, weights);
    let (remaining_intents, remaining_unresolved) = spread_gaps_where(
        &projected,
        input.planning_total,
        input.securities,
        |_| true,
        weights,
        WeightedStep::Rebalance {
            applied: &cash_intents,
        },
    );

    let mut reductions = Vec::new();
    for (asset_id, amount) in sorted_by_asset(combine_intents(&remaining_intents)) {
        if amount > Decimal::ZERO {
            increases.push(DraftIncrease { asset_id, amount });
        } else if amount < Decimal::ZERO {
            reductions.push(DraftReduction {
                asset_id,
                amount: -amount,
            });
        }
    }

    SequenceOutput {
        increases,
        reductions,
        // The second pass sees the projected state, so its list is the complete
        // one: a category the first pass could not place is still unplaced here.
        unresolved: remaining_unresolved,
        cash_factor,
    }
}

// ── Limits (§4.6) ────────────────────────────────────────────────────────────
//
// Applied in the order below before the worksheet is prefilled. Every step
// either scales proportionally or reports; none of them drops a line, since
// dropping would be a choice between securities.

/// An increase before the limits are applied. Amount is positive.
#[derive(Debug, Clone, PartialEq)]
pub struct DraftIncrease {
    pub asset_id: String,
    pub amount: Decimal,
}

/// A reduction before the limits are applied. Amount is a positive magnitude.
#[derive(Debug, Clone, PartialEq)]
pub struct DraftReduction {
    pub asset_id: String,
    pub amount: Decimal,
}

/// What the user's target and guardrails allow, in base currency.
#[derive(Debug, Clone)]
pub struct LimitsInput {
    /// Tracked cash the user selected for deployment.
    pub tracked_cash: Decimal,
    /// Hypothetical cash not currently recorded, keyed by the account it would
    /// arrive in. Only the total funds the limits; the split matters to
    /// [`account_funding_shortfalls`].
    pub external_cash: HashMap<String, Decimal>,
    /// Absolute cap on the reduction total. Derive it from the target's
    /// `max_turnover_bps` with [`turnover_cap_value`].
    pub turnover_cap: Option<Decimal>,
    pub min_line_amount: Decimal,
    pub whole_shares_only: bool,
    /// The part of the funding that can pay for only some securities.
    pub restricted_funding: RestrictedFunding,
}

/// Funding that can pay for only some securities (§6). A crypto account takes
/// an increase only in crypto or in what it already holds, so the cash it
/// deploys and what its reductions raise cannot buy anything else.
#[derive(Debug, Clone, Default)]
pub struct RestrictedFunding {
    /// The accounts whose funding is restricted, with the cash each deploys:
    /// tracked, and not yet recorded.
    pub cash_by_account: HashMap<String, Decimal>,
    /// The securities that funding can pay for.
    pub asset_ids: HashSet<String>,
}

/// One line after the limits are applied.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitedLine {
    pub asset_id: String,
    /// Signed: negative for a reduction.
    pub amount: Decimal,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    /// Below the target's minimum — reported, never dropped, never re-rounded
    /// to lift it over the threshold (§4.6 step 6).
    pub is_below_minimum: bool,
}

#[derive(Debug, Clone)]
pub struct LimitedAdjustments {
    /// One line per security, signed (§4.5). A security the first pass
    /// increased and the second reduced nets out rather than producing two
    /// opposing lines. Ordered by asset id so the result is reproducible.
    pub lines: Vec<LimitedLine>,
    pub scaling: AdjustmentScaling,
    /// Left after rounding and minimum-line reporting, before the lines are
    /// placed in accounts. Never redistributed. Use [`remaining_cash`] once
    /// assignment has run, since a whole-unit split can raise less than this.
    pub remaining_cash: Decimal,
    /// Securities whose amount floored to zero units, with the signed amount
    /// they came to. Reported, since leaving them out silently would hide
    /// where the remaining cash comes from (§4.6 steps 5 and 6).
    pub below_one_unit: Vec<(String, Decimal)>,
}

impl LimitedAdjustments {
    pub fn increases(&self) -> impl Iterator<Item = &LimitedLine> {
        self.lines.iter().filter(|line| line.amount > Decimal::ZERO)
    }

    pub fn reductions(&self) -> impl Iterator<Item = &LimitedLine> {
        self.lines.iter().filter(|line| line.amount < Decimal::ZERO)
    }
}

/// The turnover cap as an amount, from the target's `max_turnover_bps`.
pub fn turnover_cap_value(
    planning_total: Decimal,
    max_turnover_bps: Option<i32>,
) -> Option<Decimal> {
    max_turnover_bps.map(|bps| planning_total * Decimal::from(bps) / Decimal::from(10_000))
}

fn unit_price_of(securities: &[SecurityInput], asset_id: &str) -> Option<Decimal> {
    securities
        .iter()
        .find(|security| security.asset_id == asset_id)
        .and_then(|security| security.unit_price)
        .filter(|price| *price > Decimal::ZERO)
}

/// A security's single net amount, once every pass has had its say (§4.5).
///
/// The limits act on this rather than on the passes' drafts: a security bought
/// through one category and sold through another is one trade, and only what
/// survives the netting is actually bought or sold.
#[derive(Debug, Clone, PartialEq)]
struct NetAdjustment {
    asset_id: String,
    /// Signed: negative for a reduction.
    amount: Decimal,
}

/// §4.5 — one amount per security, ordered by asset id so the result is
/// reproducible in an export.
fn net_by_security(
    increases: &[DraftIncrease],
    reductions: &[DraftReduction],
) -> Vec<NetAdjustment> {
    let mut totals: HashMap<String, Decimal> = HashMap::new();
    for increase in increases {
        *totals.entry(increase.asset_id.clone()).or_default() += increase.amount;
    }
    for reduction in reductions {
        *totals.entry(reduction.asset_id.clone()).or_default() -= reduction.amount;
    }

    let mut netted: Vec<NetAdjustment> = totals
        .into_iter()
        .filter(|(_, amount)| *amount != Decimal::ZERO)
        .map(|(asset_id, amount)| NetAdjustment { asset_id, amount })
        .collect();
    netted.sort_by(|left, right| left.asset_id.cmp(&right.asset_id));
    netted
}

/// §4.6 step 1 — a reduction cannot exceed the recorded position it is drawn
/// from. Positions a do-not-sell constraint covers are not drawn from at all.
fn cap_to_held_quantity(nets: &mut [NetAdjustment], securities: &[SecurityInput]) {
    for net in nets.iter_mut().filter(|net| net.amount < Decimal::ZERO) {
        let held_value = securities
            .iter()
            .find(|security| security.asset_id == net.asset_id)
            .map(|security| {
                security.unit_price.unwrap_or(Decimal::ZERO) * security.reducible_quantity()
            })
            .unwrap_or(Decimal::ZERO);
        net.amount = net.amount.max(-held_value);
    }
}

/// §4.6 step 2 — every reduction is scaled by the same factor to fit the cap.
///
/// The cap measures what is actually sold, so it looks at the netted amounts:
/// a security the passes bought through one category and sold through another
/// consumes no turnover if it ends up bought.
fn scale_to_turnover_cap(nets: &mut [NetAdjustment], cap: Option<Decimal>) -> Option<Decimal> {
    let cap = cap?;
    let total: Decimal = nets
        .iter()
        .filter(|net| net.amount < Decimal::ZERO)
        .map(|net| -net.amount)
        .sum();
    if total <= cap || total <= Decimal::ZERO {
        return None;
    }

    let factor = cap / total;
    for net in nets.iter_mut().filter(|net| net.amount < Decimal::ZERO) {
        net.amount *= factor;
    }
    Some(factor)
}

/// A millionth of a currency unit: far below any amount anyone places.
const FUNDING_TOLERANCE: Decimal = Decimal::from_parts(1, 0, 0, false, 6);

/// §4.6 step 4 — every positive net adjustment is scaled by the same factor
/// when the funding falls short.
///
/// No increase is protected: the cash-first sequence exists to reduce how much
/// has to be sold, not to shelter the increases it happened to fund. Scaling
/// them all equally spends the funding down to the last unit and keeps the
/// result independent of which pass produced a line.
///
/// Funding counts only toward the increases it can pay for (§6): `restricted`
/// of `available` reaches only `restricted_asset_ids`, so the other increases
/// have to fit in the rest. The one factor is the smaller of the two fits.
fn scale_to_funding(
    nets: &mut [NetAdjustment],
    available: Decimal,
    restricted: Decimal,
    restricted_asset_ids: &HashSet<String>,
) -> Option<Decimal> {
    let increases = || nets.iter().filter(|net| net.amount > Decimal::ZERO);
    let total: Decimal = increases().map(|net| net.amount).sum();
    let unrestricted_total: Decimal = increases()
        .filter(|net| !restricted_asset_ids.contains(&net.asset_id))
        .map(|net| net.amount)
        .sum();
    let unrestricted_available = (available - restricted).max(Decimal::ZERO);
    // Dividing the cash across the first pass's intents can leave their sum a
    // few units in the 28th decimal over it. That is residue, not a shortfall,
    // and reporting it would state a scaling to 100% that never happened.
    let fits = |wanted: Decimal, funding: Decimal| wanted <= funding + FUNDING_TOLERANCE;
    if total <= Decimal::ZERO
        || (fits(total, available) && fits(unrestricted_total, unrestricted_available))
    {
        return None;
    }

    let mut factor = available / total;
    if unrestricted_total > Decimal::ZERO {
        factor = factor.min(unrestricted_available / unrestricted_total);
    }
    let factor = factor.max(Decimal::ZERO);
    for net in nets.iter_mut().filter(|net| net.amount > Decimal::ZERO) {
        net.amount *= factor;
    }
    Some(factor)
}

/// What the restricted accounts bring to the funding: the cash they deploy, and
/// their share of what each reduction raises. A reduction is drawn from the
/// accounts holding the security in proportion to what each holds, as
/// [`assign_accounts`] places it.
fn restricted_funding_available(
    nets: &[NetAdjustment],
    securities: &[SecurityInput],
    restricted: &RestrictedFunding,
) -> Decimal {
    let cash: Decimal = restricted.cash_by_account.values().sum();
    let proceeds: Decimal = nets
        .iter()
        .filter(|net| net.amount < Decimal::ZERO)
        .filter_map(|net| {
            let security = securities
                .iter()
                .find(|security| security.asset_id == net.asset_id)?;
            let sources = security
                .positions
                .iter()
                .filter(|position| position.can_reduce && position.quantity > Decimal::ZERO);
            let held: Decimal = sources.clone().map(|position| position.quantity).sum();
            let held_restricted: Decimal = sources
                .filter(|position| {
                    restricted
                        .cash_by_account
                        .contains_key(&position.account_id)
                })
                .map(|position| position.quantity)
                .sum();
            (held > Decimal::ZERO).then(|| -net.amount * held_restricted / held)
        })
        .sum();
    cash + proceeds
}

/// The whole units a quantity comes to.
///
/// Prices arrive as 32-bit floats widened to decimals, so an amount meant to
/// buy N units can divide out a fraction of a billionth below N. Rounding
/// before the floor reads that as the N it was rather than as N-1; the
/// tolerance is far below any quantity anyone trades.
fn whole_units(quantity: Decimal) -> Decimal {
    quantity.round_dp(6).floor()
}

/// §4.6 steps 5 and 6 — quantities are floored under whole-unit policy, and a
/// line below the minimum is flagged rather than dropped or re-rounded.
///
/// `amount` is signed. Flooring works on the magnitude, so a whole-unit policy
/// buys fewer units and sells fewer units — never more than asked either way.
fn finalize(
    asset_id: &str,
    amount: Decimal,
    unit_price: Decimal,
    limits: &LimitsInput,
) -> LimitedLine {
    let sign = if amount < Decimal::ZERO {
        Decimal::NEGATIVE_ONE
    } else {
        Decimal::ONE
    };
    let mut quantity = amount.abs() / unit_price;
    if limits.whole_shares_only {
        quantity = whole_units(quantity);
    }
    let resolved = quantity * unit_price;
    let is_below_minimum =
        limits.min_line_amount > Decimal::ZERO && resolved < limits.min_line_amount;

    LimitedLine {
        asset_id: asset_id.to_string(),
        amount: resolved * sign,
        quantity: quantity * sign,
        unit_price,
        is_below_minimum,
    }
}

/// Applies §4.6 in order, to one net amount per security: held quantity,
/// turnover cap, available proceeds, funding, rounding, minimum line size,
/// remaining cash.
pub fn apply_limits(
    increases: Vec<DraftIncrease>,
    reductions: Vec<DraftReduction>,
    securities: &[SecurityInput],
    limits: &LimitsInput,
) -> LimitedAdjustments {
    let mut nets = net_by_security(&increases, &reductions);
    let external_cash: Decimal = limits.external_cash.values().sum();

    cap_to_held_quantity(&mut nets, securities);
    let reduction_factor = scale_to_turnover_cap(&mut nets, limits.turnover_cap);

    // Step 3 — what the reductions actually raise, added to the cash the user
    // selected, is the funding available to the increases.
    let proceeds: Decimal = nets
        .iter()
        .filter(|net| net.amount < Decimal::ZERO)
        .map(|net| -net.amount)
        .sum();
    let available = limits.tracked_cash + external_cash + proceeds;

    // Step 4 — part of it may reach only some of the increases (§6).
    let restricted = restricted_funding_available(&nets, securities, &limits.restricted_funding);
    let increase_factor = scale_to_funding(
        &mut nets,
        available,
        restricted,
        &limits.restricted_funding.asset_ids,
    );

    let mut lines: Vec<LimitedLine> = Vec::new();
    let mut below_one_unit = Vec::new();
    for net in nets {
        let Some(price) = unit_price_of(securities, &net.asset_id) else {
            continue;
        };
        let line = finalize(&net.asset_id, net.amount, price, limits);
        if line.amount != Decimal::ZERO {
            lines.push(line);
        } else if net.amount != Decimal::ZERO {
            below_one_unit.push((net.asset_id, net.amount));
        }
    }

    // Step 7 — whatever rounding and minimum-line reporting left behind. Not
    // redistributed: that would be another round of construction. Signed
    // amounts mean the reductions already offset what they raised.
    let net_deployed: Decimal = lines.iter().map(|line| line.amount).sum();
    let remaining_cash = limits.tracked_cash + external_cash - net_deployed;

    LimitedAdjustments {
        lines,
        scaling: AdjustmentScaling {
            cash_factor: None,
            reduction_factor,
            increase_factor,
        },
        remaining_cash,
        below_one_unit,
    }
}

// ── Accounts (§6) ────────────────────────────────────────────────────────────

/// A line once it knows which account it belongs to.
#[derive(Debug, Clone, PartialEq)]
pub struct AssignedLine {
    pub asset_id: String,
    /// `None` when several accounts could receive the increase, so the user
    /// places it. Reductions always carry the account they are drawn from.
    pub account_id: Option<String>,
    /// Signed: negative for a reduction.
    pub amount: Decimal,
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub is_below_minimum: bool,
}

/// Splits a quantity across accounts in proportion to what each holds.
///
/// Proportional to the recorded position is the only split that states a fact.
/// Sending the units to one account over another would be an assignment, and
/// §6 keeps that out of the app — the account a reduction comes from decides
/// which tax wrapper it leaves, which is exactly the judgement the non-goals
/// in §3 rule out.
///
/// Under whole-unit policy each share is floored and the remainder is simply
/// not drawn. Handing that last unit to one account would reintroduce the
/// choice this split exists to avoid, so the reduction comes out slightly
/// smaller instead and shows up in the remaining cash.
fn apportion(
    total: Decimal,
    weights: &[(String, Decimal)],
    whole_units: bool,
) -> Vec<(String, Decimal)> {
    let weight_total: Decimal = weights.iter().map(|(_, weight)| *weight).sum();
    if weight_total <= Decimal::ZERO {
        return Vec::new();
    }

    weights
        .iter()
        .map(|(account_id, weight)| {
            let share = total * *weight / weight_total;
            (
                account_id.clone(),
                if whole_units {
                    self::whole_units(share)
                } else {
                    share
                },
            )
        })
        .collect()
}

/// Places each line in an account (§6).
///
/// A reduction is drawn from the accounts that actually hold the security,
/// which is a fact rather than an assignment. An increase is auto-assigned only
/// when exactly one account is eligible or exactly one eligible account already
/// holds the security. Otherwise the line arrives unallocated and the user
/// places it. No tiebreak or largest-position heuristic.
///
/// `eligible_accounts` maps an asset to the accounts permitted to receive it:
/// in scope, and not blocked by a constraint. Account type, tax wrapper and
/// contribution room are never inputs.
/// `min_line_amount` re-checks §4.6 step 6 against the lines the user actually
/// sees: **Review adjustments** is account-level, so a security-level reduction
/// that clears the minimum can split into account lines that do not.
pub fn assign_accounts(
    lines: &[LimitedLine],
    securities: &[SecurityInput],
    eligible_accounts: &HashMap<String, Vec<String>>,
    whole_shares_only: bool,
    min_line_amount: Decimal,
) -> Vec<AssignedLine> {
    let below_minimum =
        |amount: Decimal| min_line_amount > Decimal::ZERO && amount.abs() < min_line_amount;
    let mut assigned = Vec::new();

    for line in lines {
        let security = securities
            .iter()
            .find(|security| security.asset_id == line.asset_id);

        if line.amount >= Decimal::ZERO {
            let mut eligible = eligible_accounts
                .get(&line.asset_id)
                .cloned()
                .unwrap_or_default();
            eligible.sort();
            eligible.dedup();
            // Which accounts record the security is a fact, the same fact a
            // reduction is drawn from. When exactly one eligible account holds
            // it, placing the increase there states that fact rather than
            // choosing between accounts; a second holder hands the choice back
            // to the user.
            let mut holders: Vec<String> = security
                .map(|security| {
                    security
                        .positions
                        .iter()
                        .filter(|position| position.quantity > Decimal::ZERO)
                        .map(|position| position.account_id.clone())
                        .filter(|account_id| eligible.contains(account_id))
                        .collect()
                })
                .unwrap_or_default();
            holders.sort();
            holders.dedup();
            assigned.push(AssignedLine {
                asset_id: line.asset_id.clone(),
                account_id: match (eligible.as_slice(), holders.as_slice()) {
                    ([only], _) => Some(only.clone()),
                    (_, [sole_holder]) => Some(sole_holder.clone()),
                    _ => None,
                },
                amount: line.amount,
                quantity: line.quantity,
                unit_price: line.unit_price,
                is_below_minimum: below_minimum(line.amount),
            });
            continue;
        }

        let mut sources: Vec<(String, Decimal)> = security
            .map(|security| {
                security
                    .positions
                    .iter()
                    .filter(|position| position.can_reduce && position.quantity > Decimal::ZERO)
                    .map(|position| (position.account_id.clone(), position.quantity))
                    .collect()
            })
            .unwrap_or_default();
        sources.sort_by(|left, right| left.0.cmp(&right.0));

        for (account_id, quantity) in apportion(line.quantity.abs(), &sources, whole_shares_only) {
            if quantity <= Decimal::ZERO {
                continue;
            }
            assigned.push(AssignedLine {
                asset_id: line.asset_id.clone(),
                account_id: Some(account_id),
                amount: -(quantity * line.unit_price),
                quantity: -quantity,
                unit_price: line.unit_price,
                is_below_minimum: below_minimum(quantity * line.unit_price),
            });
        }
    }

    assigned
}

/// Cash left once the lines are placed in accounts (§4.6 step 7).
///
/// Recomputed after assignment, because a whole-unit split across several
/// accounts draws fewer units than the security-level reduction asked for and
/// therefore raises less. Prefer this over
/// [`LimitedAdjustments::remaining_cash`], which is the figure before the lines
/// know where they sit.
///
/// Goes negative when the increases were sized against proceeds the split did
/// not raise. That is a funding gap to report, not something to redistribute.
pub fn remaining_cash(
    lines: &[AssignedLine],
    tracked_cash: Decimal,
    external_cash: Decimal,
) -> Decimal {
    tracked_cash + external_cash - lines.iter().map(|line| line.amount).sum::<Decimal>()
}

/// Amounts are entered and shown to the cent.
const FUNDING_DECIMALS: u32 = 2;

/// Whether what an account has left once its lines are applied is a shortfall
/// (§6). Counted to the cent: dividing an amount by a price leaves residue far
/// past it, and an account spent to the cent is not short.
pub fn falls_short(remaining: Decimal) -> bool {
    remaining.round_dp(FUNDING_DECIMALS) < Decimal::ZERO
}

/// Checks that every increase an account was given can be funded from that
/// account (§6).
///
/// An increase in one account cannot be funded by cash recorded in another, and
/// no transfer is assumed or implied. Unallocated increases are not checked:
/// the user has not placed them yet.
///
/// External cash counts only in the account the user said it would arrive in.
/// Counting the whole contribution everywhere would let two accounts each
/// needing 3000 both pass against a single 5000 contribution, and the account
/// they were short by would only be funded by a transfer §6 rules out.
pub fn account_funding_shortfalls(
    lines: &[AssignedLine],
    cash_by_account: &HashMap<String, Decimal>,
    external_cash: &HashMap<String, Decimal>,
) -> Vec<AccountFundingShortfall> {
    let mut shortfalls: Vec<AccountFundingShortfall> =
        account_funding(lines, &[], cash_by_account, external_cash)
            .into_iter()
            .filter(|funding| falls_short(funding.remaining))
            .map(|funding| AccountFundingShortfall {
                available: funding.increases + funding.remaining,
                required: funding.increases,
                account_id: funding.account_id,
            })
            .collect();
    shortfalls.sort_by(|left, right| left.account_id.cmp(&right.account_id));
    shortfalls
}

/// Where each account stands once the lines placed in it are applied (§6).
///
/// The one ledger both the prefill and the preview read, so they cannot
/// disagree about whether an account is funded. An account spends its own cash,
/// the cash not yet recorded that the user put there, and what its own
/// reductions raise.
///
/// `account_ids` fixes which accounts are reported and in what order, so an
/// account with nothing placed in it still shows what it could fund. An account
/// that appears only in the lines is reported after them. Unallocated lines
/// belong to no account yet and are left out.
pub fn account_funding(
    lines: &[AssignedLine],
    account_ids: &[String],
    cash_by_account: &HashMap<String, Decimal>,
    external_cash: &HashMap<String, Decimal>,
) -> Vec<WorksheetAccountFunding> {
    let mut order: Vec<String> = account_ids.to_vec();
    for account_id in lines.iter().filter_map(|line| line.account_id.as_ref()) {
        if !order.contains(account_id) {
            order.push(account_id.clone());
        }
    }

    order
        .into_iter()
        .map(|account_id| {
            let mut increases = Decimal::ZERO;
            let mut reduction_proceeds = Decimal::ZERO;
            for line in lines
                .iter()
                .filter(|line| line.account_id.as_deref() == Some(account_id.as_str()))
            {
                if line.amount > Decimal::ZERO {
                    increases += line.amount;
                } else {
                    reduction_proceeds -= line.amount;
                }
            }
            let available_cash = cash_by_account
                .get(&account_id)
                .copied()
                .unwrap_or(Decimal::ZERO);
            let external = external_cash
                .get(&account_id)
                .copied()
                .unwrap_or(Decimal::ZERO);
            WorksheetAccountFunding {
                remaining: available_cash + external + reduction_proceeds - increases,
                account_id,
                available_cash,
                external_cash: external,
                reduction_proceeds,
                increases,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use std::sync::OnceLock;

    fn category(id: &str, target_bps: i32, current_value: Decimal) -> CategoryTarget {
        CategoryTarget {
            category_id: id.to_string(),
            category_name: format!("{id} name"),
            target_bps,
            current_value,
            is_cash: false,
        }
    }

    fn security(id: &str, values: &[(&str, Decimal)]) -> SecurityInput {
        SecurityInput {
            asset_id: id.to_string(),
            symbol: id.to_string(),
            unit_price: Some(dec!(100)),
            is_eligible_for_increase: true,
            category_values: values
                .iter()
                .map(|(category, value)| (category.to_string(), *value))
                .collect(),
            positions: vec![PositionInput {
                account_id: "acc-1".to_string(),
                quantity: dec!(10),
                can_reduce: true,
            }],
        }
    }

    #[test]
    fn gap_is_target_value_minus_current_value() {
        let categories = vec![
            category("EQUITY", 6000, dec!(5000)),
            category("FIXED_INCOME", 4000, dec!(5000)),
        ];

        let gaps = category_gaps(&categories, dec!(10000));

        assert_eq!(gaps[0], ("EQUITY".to_string(), dec!(1000)));
        assert_eq!(gaps[1], ("FIXED_INCOME".to_string(), dec!(-1000)));
    }

    #[test]
    fn gap_uses_planning_total_not_current_total() {
        // Taxonomy without a cash sleeve: the cash being deployed widens the
        // basis, so a category already at its target against the old total is
        // underweight against the new one.
        let categories = vec![category("EQUITY", 10000, dec!(10000))];

        let gaps = category_gaps(&categories, dec!(12000));

        assert_eq!(gaps[0].1, dec!(2000));
    }

    #[test]
    fn split_follows_current_holding_proportions() {
        let securities = vec![
            security("vti", &[("EQUITY", dec!(7500))]),
            security("vxus", &[("EQUITY", dec!(2500))]),
        ];

        let intents = split_gap("EQUITY", dec!(1000), &securities).unwrap();

        assert_eq!(intents.len(), 2);
        assert_eq!(intents[0].amount, dec!(750));
        assert_eq!(intents[1].amount, dec!(250));
    }

    #[test]
    fn split_of_a_negative_gap_produces_reductions() {
        let securities = vec![
            security("vti", &[("EQUITY", dec!(6000))]),
            security("vxus", &[("EQUITY", dec!(2000))]),
        ];

        let intents = split_gap("EQUITY", dec!(-800), &securities).unwrap();

        assert_eq!(intents[0].amount, dec!(-600));
        assert_eq!(intents[1].amount, dec!(-200));
    }

    #[test]
    fn split_weights_only_the_value_attributed_to_the_category() {
        // A 60/40 security carries 6000 of equity, not its whole 10000.
        let securities = vec![
            security(
                "blend",
                &[("EQUITY", dec!(6000)), ("FIXED_INCOME", dec!(4000))],
            ),
            security("vti", &[("EQUITY", dec!(2000))]),
        ];

        let intents = split_gap("EQUITY", dec!(800), &securities).unwrap();

        assert_eq!(intents[0].amount, dec!(600));
        assert_eq!(intents[1].amount, dec!(200));
    }

    #[test]
    fn combination_sums_every_category_intent_for_a_security() {
        let intents = vec![
            Intent {
                asset_id: "blend".to_string(),
                category_id: "EQUITY".to_string(),
                amount: dec!(600),
            },
            Intent {
                asset_id: "blend".to_string(),
                category_id: "FIXED_INCOME".to_string(),
                amount: dec!(-250),
            },
            Intent {
                asset_id: "vti".to_string(),
                category_id: "EQUITY".to_string(),
                amount: dec!(200),
            },
        ];

        let combined = combine_intents(&intents);

        assert_eq!(combined["blend"], dec!(350));
        assert_eq!(combined["vti"], dec!(200));
    }

    #[test]
    fn ineligible_securities_cannot_receive_an_increase() {
        let mut securities = vec![
            security("vti", &[("EQUITY", dec!(7500))]),
            security("vxus", &[("EQUITY", dec!(2500))]),
        ];
        securities[0].is_eligible_for_increase = false;

        let intents = split_gap("EQUITY", dec!(1000), &securities).unwrap();

        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].asset_id, "vxus");
        assert_eq!(intents[0].amount, dec!(1000));
    }

    #[test]
    fn eligibility_never_restricts_reductions() {
        let mut securities = vec![security("vti", &[("EQUITY", dec!(8000))])];
        securities[0].is_eligible_for_increase = false;

        let intents = split_gap("EQUITY", dec!(-500), &securities).unwrap();

        assert_eq!(intents[0].asset_id, "vti");
        assert_eq!(intents[0].amount, dec!(-500));
    }

    #[test]
    fn protected_positions_cannot_carry_a_reduction() {
        let mut securities = vec![security("vti", &[("EQUITY", dec!(8000))])];
        securities[0].positions[0].can_reduce = false;

        let reason = split_gap("EQUITY", dec!(-500), &securities).unwrap_err();

        assert_eq!(reason, UnresolvedReason::NoEligibleSecurity);
    }

    #[test]
    fn category_with_nothing_recorded_is_unresolved() {
        let securities = vec![security("vti", &[("EQUITY", dec!(8000))])];

        let reason = split_gap("COMMODITIES", dec!(1000), &securities).unwrap_err();

        assert_eq!(reason, UnresolvedReason::NoRecordedSecurity);
    }

    #[test]
    fn category_with_everything_excluded_is_unresolved() {
        let mut securities = vec![security("gld", &[("COMMODITIES", dec!(1000))])];
        securities[0].is_eligible_for_increase = false;

        let reason = split_gap("COMMODITIES", dec!(1000), &securities).unwrap_err();

        assert_eq!(reason, UnresolvedReason::NoEligibleSecurity);
    }

    #[test]
    fn category_without_a_usable_price_is_unresolved() {
        let mut securities = vec![security("gld", &[("COMMODITIES", dec!(1000))])];
        securities[0].unit_price = None;

        let reason = split_gap("COMMODITIES", dec!(1000), &securities).unwrap_err();

        assert_eq!(reason, UnresolvedReason::NoUsablePrice);
    }

    #[test]
    fn carriers_worth_nothing_give_no_proportions_to_work_from() {
        let securities = vec![security("gld", &[("COMMODITIES", dec!(0))])];

        let reason = split_gap("COMMODITIES", dec!(1000), &securities).unwrap_err();

        assert_eq!(reason, UnresolvedReason::NoRecordedSecurity);
    }

    #[test]
    fn a_category_already_on_target_produces_nothing() {
        let securities = vec![security("vti", &[("EQUITY", dec!(8000))])];

        assert!(split_gap("EQUITY", Decimal::ZERO, &securities)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn spreading_keeps_placed_intents_and_unresolved_amounts_apart() {
        let categories = vec![
            category("EQUITY", 8000, dec!(7000)),
            category("COMMODITIES", 2000, dec!(1000)),
        ];
        let securities = vec![security("vti", &[("EQUITY", dec!(7000))])];

        let (intents, unresolved) = spread_gaps(&categories, dec!(10000), &securities);

        assert_eq!(intents.len(), 1);
        assert_eq!(intents[0].asset_id, "vti");
        assert_eq!(intents[0].amount, dec!(1000));
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].category_id, "COMMODITIES");
        assert_eq!(unresolved[0].amount, dec!(1000));
        assert_eq!(unresolved[0].reason, UnresolvedReason::NoRecordedSecurity);
    }

    // ── Limits (§4.6) ────────────────────────────────────────────────────────

    /// No external contribution, in a form [`SequenceInput`] can borrow for as
    /// long as the test needs it.
    fn no_external_cash() -> &'static HashMap<String, Decimal> {
        static EMPTY: OnceLock<HashMap<String, Decimal>> = OnceLock::new();
        EMPTY.get_or_init(HashMap::new)
    }

    fn limits() -> LimitsInput {
        LimitsInput {
            tracked_cash: Decimal::ZERO,
            external_cash: HashMap::new(),
            turnover_cap: None,
            min_line_amount: Decimal::ZERO,
            whole_shares_only: false,
            restricted_funding: RestrictedFunding::default(),
        }
    }

    fn increase(asset_id: &str, amount: Decimal) -> DraftIncrease {
        DraftIncrease {
            asset_id: asset_id.to_string(),
            amount,
        }
    }

    fn reduction(asset_id: &str, amount: Decimal) -> DraftReduction {
        DraftReduction {
            asset_id: asset_id.to_string(),
            amount,
        }
    }

    fn equity_sequence(cash: Decimal, holdings: &[Decimal]) -> SequenceOutput {
        let securities: Vec<SecurityInput> = holdings
            .iter()
            .enumerate()
            .map(|(index, value)| security(&format!("s{index}"), &[("EQUITY", *value)]))
            .collect();
        let current: Decimal = holdings.iter().copied().sum();
        run_sequence(&SequenceInput {
            mode: WorksheetMode::InvestCash,
            categories: &[category("EQUITY", 10_000, current)],
            securities: &securities,
            planning_total: current * dec!(3),
            cash,
            external_cash: no_external_cash(),
            cash_category_id: None,
        })
    }

    #[test]
    fn the_result_states_how_much_of_the_gaps_the_cash_covers() {
        // Equity holds 3000 of a 9000 basis and wants 6000 more.
        let short = equity_sequence(dec!(1500), &[dec!(1000), dec!(2000)]);
        assert_eq!(short.cash_factor, Some(dec!(0.25)));

        let enough = equity_sequence(dec!(6000), &[dec!(1000), dec!(2000)]);
        assert_eq!(enough.cash_factor, None);
    }

    #[test]
    fn a_residue_of_dividing_the_cash_is_not_a_funding_shortfall() {
        // Four intents scaled to 1000 add up to a hair over it in the 28th
        // decimal. The increases fit the cash, so no scaling is reported.
        let holdings = [dec!(1000), dec!(1037), dec!(1074), dec!(1111)];
        let sequence = equity_sequence(dec!(1000), &holdings);
        let securities: Vec<SecurityInput> = holdings
            .iter()
            .enumerate()
            .map(|(index, value)| security(&format!("s{index}"), &[("EQUITY", *value)]))
            .collect();

        let result = apply_limits(
            sequence.increases,
            Vec::new(),
            &securities,
            &LimitsInput {
                tracked_cash: dec!(1000),
                ..limits()
            },
        );

        assert_eq!(result.scaling.increase_factor, None);
    }

    #[test]
    fn a_security_below_one_whole_unit_is_reported_rather_than_dropped() {
        let securities = vec![
            security("vti", &[("EQUITY", dec!(1000))]),
            security("bnd", &[("FIXED_INCOME", dec!(1000))]),
        ];

        let result = apply_limits(
            vec![increase("vti", dec!(250)), increase("bnd", dec!(60))],
            Vec::new(),
            &securities,
            &LimitsInput {
                tracked_cash: dec!(310),
                whole_shares_only: true,
                ..limits()
            },
        );

        // 2 units of VTI at 100; 0.6 of a unit of BND places nothing.
        assert_eq!(result.increases().count(), 1);
        assert_eq!(result.below_one_unit, vec![("bnd".to_string(), dec!(60))]);
        assert_eq!(result.remaining_cash, dec!(110));
    }

    #[test]
    fn turnover_cap_derives_an_amount_from_basis_points() {
        assert_eq!(
            turnover_cap_value(dec!(10000), Some(1000)),
            Some(dec!(1000))
        );
        assert_eq!(turnover_cap_value(dec!(10000), None), None);
    }

    #[test]
    fn a_reduction_cannot_exceed_the_recorded_position() {
        // 10 units at 100 is 1000 held, against a 2500 intent.
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];

        let result = apply_limits(
            vec![],
            vec![reduction("vti", dec!(2500))],
            &securities,
            &limits(),
        );

        assert_eq!(result.reductions().next().unwrap().amount, dec!(-1000));
        assert_eq!(result.reductions().next().unwrap().quantity, dec!(-10));
    }

    #[test]
    fn a_protected_position_holds_nothing_to_reduce() {
        let mut securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        securities[0].positions[0].can_reduce = false;

        let result = apply_limits(
            vec![],
            vec![reduction("vti", dec!(500))],
            &securities,
            &limits(),
        );

        assert_eq!(result.reductions().count(), 0);
    }

    #[test]
    fn turnover_cap_scales_every_reduction_by_the_same_factor() {
        let securities = vec![
            security("vti", &[("EQUITY", dec!(1000))]),
            security("vxus", &[("EQUITY", dec!(1000))]),
        ];
        let mut input = limits();
        input.turnover_cap = Some(dec!(600));

        let result = apply_limits(
            vec![],
            vec![reduction("vti", dec!(800)), reduction("vxus", dec!(400))],
            &securities,
            &input,
        );

        // 1200 of reductions scaled by 0.5 to fit a 600 cap.
        assert_eq!(result.scaling.reduction_factor, Some(dec!(0.5)));
        assert_eq!(result.reductions().next().unwrap().amount, dec!(-400));
        assert_eq!(result.reductions().nth(1).unwrap().amount, dec!(-200));
    }

    #[test]
    fn turnover_cap_that_does_not_bind_is_not_reported() {
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.turnover_cap = Some(dec!(900));

        let result = apply_limits(
            vec![],
            vec![reduction("vti", dec!(500))],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.reduction_factor, None);
        assert_eq!(result.reductions().next().unwrap().amount, dec!(-500));
    }

    #[test]
    fn increases_are_scaled_to_the_funding_available() {
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.tracked_cash = dec!(400);

        let result = apply_limits(
            vec![increase("vti", dec!(1000))],
            vec![],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, Some(dec!(0.4)));
        assert_eq!(result.increases().next().unwrap().amount, dec!(400));
    }

    #[test]
    fn a_shortfall_scales_every_increase_by_the_same_factor() {
        // 1000 of increases against 500 of cash and a turnover cap that lets
        // the reductions raise only 200. No increase is sheltered because the
        // first pass happened to fund it: all of them take the same 0.7.
        let securities = vec![
            security("vti", &[("EQUITY", dec!(1000))]),
            security("vxus", &[("EQUITY", dec!(1000))]),
            security("bnd", &[("FIXED_INCOME", dec!(1000))]),
        ];
        let mut input = limits();
        input.tracked_cash = dec!(500);
        input.turnover_cap = Some(dec!(200));

        let result = apply_limits(
            vec![increase("vti", dec!(500)), increase("vxus", dec!(500))],
            vec![reduction("bnd", dec!(500))],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, Some(dec!(0.7)));
        assert_eq!(result.increases().next().unwrap().amount, dec!(350));
        assert_eq!(result.increases().nth(1).unwrap().amount, dec!(350));
        // The funding is spent down to the last unit.
        let deployed: Decimal = result.increases().map(|line| line.amount).sum();
        assert_eq!(deployed, dec!(700));
    }

    #[test]
    fn funding_that_covers_everything_scales_nothing() {
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.tracked_cash = dec!(1000);

        let result = apply_limits(
            vec![increase("vti", dec!(600))],
            vec![],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, None);
        assert_eq!(result.increases().next().unwrap().amount, dec!(600));
        assert_eq!(result.remaining_cash, dec!(400));
    }

    /// Funding held in a crypto account, which can pay only for `btc`.
    fn crypto_account_funding(cash: Decimal) -> RestrictedFunding {
        RestrictedFunding {
            cash_by_account: HashMap::from([("crypto-1".to_string(), cash)]),
            asset_ids: HashSet::from(["btc".to_string()]),
        }
    }

    #[test]
    fn funding_only_crypto_can_use_does_not_pay_for_a_stock() {
        // 1000 of cash, 400 of it in a crypto account: the stock can have 600.
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.tracked_cash = dec!(1000);
        input.restricted_funding = crypto_account_funding(dec!(400));

        let result = apply_limits(
            vec![increase("vti", dec!(1000))],
            vec![],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, Some(dec!(0.6)));
        assert_eq!(result.increases().next().unwrap().amount, dec!(600));
        // Not redistributed: it stays where it is, as cash.
        assert_eq!(result.remaining_cash, dec!(400));
    }

    #[test]
    fn funding_only_crypto_can_use_still_pays_for_crypto() {
        // 600 outside the crypto account covers the stock; the crypto account
        // covers the coin. Nothing has to give.
        let securities = vec![
            security("vti", &[("EQUITY", dec!(1000))]),
            security("btc", &[("DIGITAL_ASSETS", dec!(1000))]),
        ];
        let mut input = limits();
        input.tracked_cash = dec!(1000);
        input.restricted_funding = crypto_account_funding(dec!(400));

        let result = apply_limits(
            vec![increase("vti", dec!(600)), increase("btc", dec!(400))],
            vec![],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, None);
        let deployed: Decimal = result.increases().map(|line| line.amount).sum();
        assert_eq!(deployed, dec!(1000));
    }

    #[test]
    fn what_a_crypto_account_sells_pays_only_for_crypto() {
        // Half the coin sits in the crypto account, so half of what selling it
        // raises lands there and cannot buy the stock.
        let mut btc = security("btc", &[("DIGITAL_ASSETS", dec!(2000))]);
        btc.positions = vec![
            PositionInput {
                account_id: "acc-1".to_string(),
                quantity: dec!(10),
                can_reduce: true,
            },
            PositionInput {
                account_id: "crypto-1".to_string(),
                quantity: dec!(10),
                can_reduce: true,
            },
        ];
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))]), btc];
        let mut input = limits();
        input.restricted_funding = crypto_account_funding(Decimal::ZERO);

        let result = apply_limits(
            vec![increase("vti", dec!(400))],
            vec![reduction("btc", dec!(400))],
            &securities,
            &input,
        );

        assert_eq!(result.scaling.increase_factor, Some(dec!(0.5)));
        assert_eq!(result.increases().next().unwrap().amount, dec!(200));
    }

    #[test]
    fn whole_unit_policy_floors_quantities_and_leaves_the_residue_as_cash() {
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.tracked_cash = dec!(950);
        input.whole_shares_only = true;

        let result = apply_limits(
            vec![increase("vti", dec!(950))],
            vec![],
            &securities,
            &input,
        );

        // 9.5 units at 100 floors to 9, so 900 is deployed and 50 is left.
        assert_eq!(result.increases().next().unwrap().quantity, dec!(9));
        assert_eq!(result.increases().next().unwrap().amount, dec!(900));
        assert_eq!(result.remaining_cash, dec!(50));
    }

    #[test]
    fn a_sub_minimum_line_is_reported_rather_than_dropped() {
        let securities = vec![security("vti", &[("EQUITY", dec!(1000))])];
        let mut input = limits();
        input.tracked_cash = dec!(50);
        input.min_line_amount = dec!(200);

        let result = apply_limits(vec![increase("vti", dec!(50))], vec![], &securities, &input);

        assert_eq!(result.increases().count(), 1);
        assert!(result.increases().next().unwrap().is_below_minimum);
        assert_eq!(
            result.increases().next().unwrap().amount,
            dec!(50),
            "never re-rounded up"
        );
    }

    #[test]
    fn reduction_proceeds_fund_increases() {
        let securities = vec![
            security("vti", &[("EQUITY", dec!(1000))]),
            security("bnd", &[("FIXED_INCOME", dec!(1000))]),
        ];

        let result = apply_limits(
            vec![increase("vti", dec!(700))],
            vec![reduction("bnd", dec!(700))],
            &securities,
            &limits(),
        );

        assert_eq!(result.scaling.increase_factor, None);
        assert_eq!(result.increases().next().unwrap().amount, dec!(700));
        assert_eq!(result.reductions().next().unwrap().amount, dec!(-700));
        assert_eq!(result.remaining_cash, Decimal::ZERO);
    }

    #[test]
    fn a_security_increased_then_reduced_nets_into_one_line() {
        // The first pass buys 500 of a 60/40 security through equity, the
        // second sells 300 of it through fixed income. One line, not two.
        let securities = vec![security(
            "blend",
            &[("EQUITY", dec!(6000)), ("FIXED_INCOME", dec!(4000))],
        )];
        let mut input = limits();
        input.tracked_cash = dec!(500);

        let result = apply_limits(
            vec![increase("blend", dec!(500))],
            vec![reduction("blend", dec!(300))],
            &securities,
            &input,
        );

        assert_eq!(result.lines.len(), 1);
        assert_eq!(result.lines[0].amount, dec!(200));
        assert_eq!(result.lines[0].quantity, dec!(2));
    }

    // ── Pass sequence (§4.5) ─────────────────────────────────────────────────

    /// A security whose recorded quantity matches the value it carries, so
    /// reduction caps and category values agree.
    fn holding(id: &str, values: &[(&str, Decimal)]) -> SecurityInput {
        let total: Decimal = values.iter().map(|(_, value)| *value).sum();
        let mut security = security(id, values);
        security.positions[0].quantity = total / dec!(100);
        security
    }

    fn sequence<'a>(
        mode: WorksheetMode,
        categories: &'a [CategoryTarget],
        securities: &'a [SecurityInput],
        cash: Decimal,
    ) -> SequenceInput<'a> {
        SequenceInput {
            mode,
            categories,
            securities,
            planning_total: dec!(10000),
            cash,
            external_cash: no_external_cash(),
            cash_category_id: None,
        }
    }

    /// 4000 of equity against a 6000 target, 6000 of fixed income against 4000.
    fn tilted() -> (Vec<CategoryTarget>, Vec<SecurityInput>) {
        (
            vec![
                category("EQUITY", 6000, dec!(4000)),
                category("FIXED_INCOME", 4000, dec!(6000)),
            ],
            vec![
                holding("vti", &[("EQUITY", dec!(4000))]),
                holding("bnd", &[("FIXED_INCOME", dec!(6000))]),
            ],
        )
    }

    #[test]
    fn invest_cash_never_reduces_an_overweight_category() {
        let (categories, securities) = tilted();

        let result = run_sequence(&sequence(
            WorksheetMode::InvestCash,
            &categories,
            &securities,
            dec!(500),
        ));

        assert!(result.reductions.is_empty());
        // Fixed income stays overweight, and that is not an unresolved amount —
        // the mode simply does not act on it.
        assert!(result.unresolved.is_empty());
    }

    #[test]
    fn invest_cash_scales_every_intent_to_the_cash_available() {
        let (categories, securities) = tilted();

        let result = run_sequence(&sequence(
            WorksheetMode::InvestCash,
            &categories,
            &securities,
            dec!(500),
        ));

        // The equity gap asks for 2000 and only 500 is on the table.
        assert_eq!(result.increases.len(), 1);
        assert_eq!(result.increases[0].asset_id, "vti");
        assert_eq!(result.increases[0].amount, dec!(500));
    }

    #[test]
    fn rebalance_deploys_cash_first_then_covers_the_rest_with_reductions() {
        let (categories, securities) = tilted();

        let result = run_sequence(&sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            dec!(500),
        ));

        // Pass 1 puts the 500 of cash into equity. Pass 2 sees equity at 4500,
        // so 1500 of the gap is left for the reductions to fund.
        assert_eq!(result.increases.len(), 2);
        assert_eq!(result.increases[0].amount, dec!(500));
        assert_eq!(result.increases[1].amount, dec!(1500));
        assert_eq!(result.reductions.len(), 1);
        assert_eq!(result.reductions[0].asset_id, "bnd");
        assert_eq!(result.reductions[0].amount, dec!(2000));
    }

    #[test]
    fn rebalance_without_cash_is_reductions_funding_increases() {
        let (categories, securities) = tilted();

        let result = run_sequence(&sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            Decimal::ZERO,
        ));

        // What the retired sell-to-rebalance mode did: a single pass in
        // substance, since the first one deploys nothing.
        assert_eq!(result.increases.len(), 1);
        assert_eq!(result.increases[0].amount, dec!(2000));
        assert_eq!(result.reductions[0].amount, dec!(2000));
    }

    #[test]
    fn projection_spreads_an_amount_by_the_security_own_classification() {
        let categories = vec![
            category("EQUITY", 6000, dec!(6000)),
            category("FIXED_INCOME", 4000, dec!(4000)),
        ];
        let securities = vec![holding(
            "blend",
            &[("EQUITY", dec!(6000)), ("FIXED_INCOME", dec!(4000))],
        )];
        let applied = HashMap::from([("blend".to_string(), dec!(1000))]);

        let projected = project_categories(&categories, &securities, &applied, None);

        assert_eq!(projected[0].current_value, dec!(6600));
        assert_eq!(projected[1].current_value, dec!(4400));
    }

    #[test]
    fn projection_draws_deployed_cash_out_of_the_cash_sleeve() {
        let categories = vec![
            category("CASH", 0, dec!(1000)),
            category("EQUITY", 10000, dec!(9000)),
        ];
        let securities = vec![holding("vti", &[("EQUITY", dec!(9000))])];
        let applied = HashMap::from([("vti".to_string(), dec!(500))]);

        let projected = project_categories(
            &categories,
            &securities,
            &applied,
            Some(("CASH", dec!(500))),
        );

        assert_eq!(projected[0].current_value, dec!(500));
        assert_eq!(projected[1].current_value, dec!(9500));
    }

    #[test]
    fn the_second_pass_sees_the_cash_the_first_one_spent() {
        // Without the drawdown the second pass would still count the cash as
        // sitting in its sleeve and reduce equity to refill it.
        let categories = vec![
            category("CASH", 1000, dec!(2000)),
            category("EQUITY", 9000, dec!(8000)),
        ];
        let securities = vec![holding("vti", &[("EQUITY", dec!(8000))])];
        let mut input = sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            dec!(1000),
        );
        input.cash_category_id = Some("CASH".to_string());

        let result = run_sequence(&input);

        // Cash goes from 2000 to 1000, which is its target, so the second pass
        // has nothing left to reduce.
        assert_eq!(result.increases[0].amount, dec!(1000));
        assert!(result.reductions.is_empty());
    }

    #[test]
    fn an_unplaceable_category_survives_both_passes_as_unresolved() {
        let categories = vec![
            category("EQUITY", 8000, dec!(9000)),
            category("COMMODITIES", 2000, dec!(1000)),
        ];
        let securities = vec![holding("vti", &[("EQUITY", dec!(9000))])];

        let result = run_sequence(&sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            dec!(500),
        ));

        assert_eq!(result.unresolved.len(), 1);
        assert_eq!(result.unresolved[0].category_id, "COMMODITIES");
        assert_eq!(result.unresolved[0].amount, dec!(1000));
        assert_eq!(
            result.unresolved[0].reason,
            UnresolvedReason::NoRecordedSecurity
        );
    }

    // ── Accounts (§6) ────────────────────────────────────────────────────────

    fn line(asset_id: &str, amount: Decimal) -> LimitedLine {
        LimitedLine {
            asset_id: asset_id.to_string(),
            amount,
            quantity: amount / dec!(100),
            unit_price: dec!(100),
            is_below_minimum: false,
        }
    }

    fn in_accounts(security: &mut SecurityInput, accounts: &[(&str, Decimal)]) {
        security.positions = accounts
            .iter()
            .map(|(account_id, quantity)| PositionInput {
                account_id: account_id.to_string(),
                quantity: *quantity,
                can_reduce: true,
            })
            .collect();
    }

    #[test]
    fn an_increase_is_assigned_when_exactly_one_account_is_eligible() {
        let securities = vec![holding("vti", &[("EQUITY", dec!(1000))])];
        let eligible = HashMap::from([("vti".to_string(), vec!["acc-1".to_string()])]);

        let assigned = assign_accounts(
            &[line("vti", dec!(500))],
            &securities,
            &eligible,
            false,
            Decimal::ZERO,
        );

        assert_eq!(assigned[0].account_id.as_deref(), Some("acc-1"));
    }

    #[test]
    fn an_increase_with_several_eligible_accounts_stays_unallocated() {
        let mut security = holding("vti", &[("EQUITY", dec!(1000))]);
        in_accounts(&mut security, &[("acc-1", dec!(5)), ("acc-2", dec!(5))]);
        let securities = vec![security];
        let eligible = HashMap::from([(
            "vti".to_string(),
            vec!["acc-1".to_string(), "acc-2".to_string()],
        )]);

        let assigned = assign_accounts(
            &[line("vti", dec!(500))],
            &securities,
            &eligible,
            false,
            Decimal::ZERO,
        );

        // No default, no tiebreak, no largest-position heuristic.
        assert_eq!(assigned.len(), 1);
        assert_eq!(assigned[0].account_id, None);
        assert_eq!(assigned[0].amount, dec!(500));
    }

    #[test]
    fn an_increase_goes_to_the_only_eligible_account_recording_the_security() {
        // Which accounts hold a security is a fact, the same fact a reduction
        // is drawn from, so a single holder is not a choice between accounts.
        let securities = vec![holding("vti", &[("EQUITY", dec!(1000))])];
        let eligible = HashMap::from([(
            "vti".to_string(),
            vec!["acc-1".to_string(), "acc-2".to_string()],
        )]);

        let assigned = assign_accounts(
            &[line("vti", dec!(500))],
            &securities,
            &eligible,
            false,
            Decimal::ZERO,
        );

        assert_eq!(assigned.len(), 1);
        assert_eq!(assigned[0].account_id.as_deref(), Some("acc-1"));
        assert_eq!(assigned[0].amount, dec!(500));
    }

    #[test]
    fn an_increase_with_no_eligible_account_stays_unallocated() {
        let securities = vec![holding("vti", &[("EQUITY", dec!(1000))])];

        let assigned = assign_accounts(
            &[line("vti", dec!(500))],
            &securities,
            &HashMap::new(),
            false,
            Decimal::ZERO,
        );

        assert_eq!(assigned[0].account_id, None);
    }

    #[test]
    fn a_reduction_is_drawn_from_the_accounts_that_hold_it() {
        let mut security = holding("vti", &[("EQUITY", dec!(4000))]);
        in_accounts(&mut security, &[("acc-1", dec!(30)), ("acc-2", dec!(10))]);

        let assigned = assign_accounts(
            &[line("vti", dec!(-1000))],
            &[security],
            &HashMap::new(),
            false,
            Decimal::ZERO,
        );

        // 10 units split 30/10, which is a fact about where they sit.
        assert_eq!(assigned.len(), 2);
        assert_eq!(assigned[0].account_id.as_deref(), Some("acc-1"));
        assert_eq!(assigned[0].quantity, dec!(-7.5));
        assert_eq!(assigned[1].account_id.as_deref(), Some("acc-2"));
        assert_eq!(assigned[1].quantity, dec!(-2.5));
    }

    #[test]
    fn a_protected_account_is_not_drawn_from() {
        let mut security = holding("vti", &[("EQUITY", dec!(4000))]);
        in_accounts(&mut security, &[("acc-1", dec!(30)), ("acc-2", dec!(10))]);
        security.positions[1].can_reduce = false;

        let assigned = assign_accounts(
            &[line("vti", dec!(-1000))],
            &[security],
            &HashMap::new(),
            false,
            Decimal::ZERO,
        );

        assert_eq!(assigned.len(), 1);
        assert_eq!(assigned[0].account_id.as_deref(), Some("acc-1"));
        assert_eq!(assigned[0].quantity, dec!(-10));
    }

    #[test]
    fn a_whole_unit_split_draws_less_rather_than_favouring_an_account() {
        let mut security = holding("vti", &[("EQUITY", dec!(4000))]);
        in_accounts(&mut security, &[("acc-1", dec!(20)), ("acc-2", dec!(10))]);

        // 7 units over a 2:1 split is 4.67 and 2.33. Both floor, so 6 units are
        // drawn and the seventh is left alone: handing it to one account would
        // decide which wrapper it leaves.
        let assigned = assign_accounts(
            &[line("vti", dec!(-700))],
            &[security],
            &HashMap::new(),
            true,
            Decimal::ZERO,
        );

        assert_eq!(assigned[0].quantity, dec!(-4));
        assert_eq!(assigned[1].quantity, dec!(-2));
        let total: Decimal = assigned.iter().map(|line| line.quantity).sum();
        assert_eq!(total, dec!(-6));
    }

    #[test]
    fn the_unit_a_split_left_behind_shows_up_in_the_remaining_cash() {
        let mut security = holding("vti", &[("EQUITY", dec!(4000))]);
        in_accounts(&mut security, &[("acc-1", dec!(20)), ("acc-2", dec!(10))]);

        let assigned = assign_accounts(
            &[line("vti", dec!(-700))],
            &[security],
            &HashMap::new(),
            true,
            Decimal::ZERO,
        );

        // The security-level line raised 700; placed in accounts it raises 600.
        assert_eq!(
            remaining_cash(&assigned, Decimal::ZERO, Decimal::ZERO),
            dec!(600)
        );
    }

    #[test]
    fn remaining_cash_goes_negative_when_a_split_underfunds_the_increases() {
        let assigned = vec![
            AssignedLine {
                asset_id: "vti".to_string(),
                account_id: Some("acc-1".to_string()),
                amount: dec!(700),
                quantity: dec!(7),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
            AssignedLine {
                asset_id: "bnd".to_string(),
                account_id: Some("acc-1".to_string()),
                amount: dec!(-600),
                quantity: dec!(-6),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
        ];

        // A funding gap to report, not something to redistribute.
        assert_eq!(
            remaining_cash(&assigned, Decimal::ZERO, Decimal::ZERO),
            dec!(-100)
        );
    }

    #[test]
    fn an_account_cannot_fund_an_increase_with_another_account_cash() {
        let lines = vec![AssignedLine {
            asset_id: "vti".to_string(),
            account_id: Some("acc-1".to_string()),
            amount: dec!(500),
            quantity: dec!(5),
            unit_price: dec!(100),
            is_below_minimum: false,
        }];
        let cash = HashMap::from([("acc-2".to_string(), dec!(1000))]);

        let shortfalls = account_funding_shortfalls(&lines, &cash, no_external_cash());

        assert_eq!(shortfalls.len(), 1);
        assert_eq!(shortfalls[0].account_id, "acc-1");
        assert_eq!(shortfalls[0].required, dec!(500));
        assert_eq!(shortfalls[0].available, Decimal::ZERO);
    }

    #[test]
    fn external_cash_funds_only_the_account_it_would_arrive_in() {
        // 5000 of external cash cannot cover 3000 in each of two accounts.
        // Counted globally both would pass, and the account left short could
        // only be filled by a transfer §6 rules out.
        let lines = vec![
            AssignedLine {
                asset_id: "vti".to_string(),
                account_id: Some("acc-1".to_string()),
                amount: dec!(3000),
                quantity: dec!(30),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
            AssignedLine {
                asset_id: "vti".to_string(),
                account_id: Some("acc-2".to_string()),
                amount: dec!(3000),
                quantity: dec!(30),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
        ];
        let external = HashMap::from([
            ("acc-1".to_string(), dec!(3000)),
            ("acc-2".to_string(), dec!(2000)),
        ]);

        let shortfalls = account_funding_shortfalls(&lines, &HashMap::new(), &external);

        assert_eq!(shortfalls.len(), 1);
        assert_eq!(shortfalls[0].account_id, "acc-2");
        assert_eq!(shortfalls[0].required, dec!(3000));
        assert_eq!(shortfalls[0].available, dec!(2000));
    }

    #[test]
    fn proceeds_raised_in_an_account_fund_increases_in_that_account() {
        let lines = vec![
            AssignedLine {
                asset_id: "vti".to_string(),
                account_id: Some("acc-1".to_string()),
                amount: dec!(500),
                quantity: dec!(5),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
            AssignedLine {
                asset_id: "bnd".to_string(),
                account_id: Some("acc-1".to_string()),
                amount: dec!(-500),
                quantity: dec!(-5),
                unit_price: dec!(100),
                is_below_minimum: false,
            },
        ];

        let shortfalls = account_funding_shortfalls(&lines, &HashMap::new(), no_external_cash());

        assert!(shortfalls.is_empty());
    }

    #[test]
    fn an_account_falls_short_only_by_a_cent_or_more() {
        // Amounts are entered and shown to the cent. Dividing by a price leaves
        // residue far past it, as these figures from a real worksheet did.
        let line = |amount: Decimal| AssignedLine {
            asset_id: "vti".to_string(),
            account_id: Some("acc-1".to_string()),
            amount,
            quantity: amount / dec!(100),
            unit_price: dec!(100),
            is_below_minimum: false,
        };
        let cash = HashMap::from([("acc-1".to_string(), dec!(28772.586529999999999999999997))]);

        let residue =
            account_funding_shortfalls(&[line(dec!(28772.58653))], &cash, no_external_cash());
        assert!(residue.is_empty());

        // Six tenths of a cent shows as a cent: the amounts no longer add up.
        let cent =
            account_funding_shortfalls(&[line(dec!(28772.59253))], &cash, no_external_cash());
        assert_eq!(cent.len(), 1);
    }

    // ── Review findings on #1612 ─────────────────────────────────────────────

    #[test]
    fn turnover_is_measured_on_what_is_actually_sold() {
        // +500 through equity and -300 through fixed income on one security is
        // a 200 purchase. Nothing is sold, so no turnover is consumed and a
        // 100 cap has nothing to bite on.
        let securities = vec![security(
            "blend",
            &[("EQUITY", dec!(6000)), ("FIXED_INCOME", dec!(4000))],
        )];
        let mut input = limits();
        input.tracked_cash = dec!(500);
        input.turnover_cap = Some(dec!(100));

        let result = apply_limits(
            vec![increase("blend", dec!(500))],
            vec![reduction("blend", dec!(300))],
            &securities,
            &input,
        );

        assert_eq!(result.lines.len(), 1);
        assert_eq!(result.lines[0].amount, dec!(200));
        assert_eq!(result.scaling.reduction_factor, None);
    }

    #[test]
    fn external_cash_arrives_in_the_sleeve_before_it_is_deployed() {
        // The 500 is not recorded anywhere yet, so deploying it must not push
        // the cash sleeve below zero.
        let categories = vec![
            category("CASH", 0, Decimal::ZERO),
            category("EQUITY", 10000, dec!(1000)),
        ];
        let securities = vec![holding("vti", &[("EQUITY", dec!(1000))])];
        let mut input = sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            dec!(500),
        );
        let external = HashMap::from([("acc-1".to_string(), dec!(500))]);
        input.cash_category_id = Some("CASH".to_string());
        input.external_cash = &external;

        let result = run_sequence(&input);

        assert!(result.reductions.is_empty(), "nothing should be sold here");
    }

    #[test]
    fn a_cash_sleeve_is_filled_by_proceeds_not_by_buying_a_security() {
        // No security carries cash. An underweight cash sleeve is filled by
        // what the reductions raise, so it is not an unresolved amount.
        let categories = vec![
            CategoryTarget {
                is_cash: true,
                ..category("CASH", 1000, Decimal::ZERO)
            },
            category("EQUITY", 9000, dec!(10000)),
        ];
        let securities = vec![holding("vti", &[("EQUITY", dec!(10000))])];

        let result = run_sequence(&sequence(
            WorksheetMode::Rebalance,
            &categories,
            &securities,
            Decimal::ZERO,
        ));

        assert!(
            result.unresolved.is_empty(),
            "cash is not an unresolved category: {:?}",
            result.unresolved
        );
        assert_eq!(result.reductions[0].amount, dec!(1000));
    }

    #[test]
    fn minimum_line_status_follows_the_lines_the_user_sees() {
        let mut security = holding("vti", &[("EQUITY", dec!(3000))]);
        in_accounts(
            &mut security,
            &[
                ("acc-1", dec!(10)),
                ("acc-2", dec!(10)),
                ("acc-3", dec!(10)),
            ],
        );

        // One 900 reduction clears a 500 minimum; split three ways it is 300 an
        // account, and the account line is what Review adjustments shows.
        let assigned = assign_accounts(
            &[LimitedLine {
                asset_id: "vti".to_string(),
                amount: dec!(-900),
                quantity: dec!(-9),
                unit_price: dec!(100),
                is_below_minimum: false,
            }],
            &[security],
            &HashMap::new(),
            false,
            dec!(500),
        );

        assert_eq!(assigned.len(), 3);
        assert!(assigned.iter().all(|line| line.is_below_minimum));
    }

    #[test]
    fn an_unallocated_increase_is_not_checked_for_funding() {
        let lines = vec![AssignedLine {
            asset_id: "vti".to_string(),
            account_id: None,
            amount: dec!(500),
            quantity: dec!(5),
            unit_price: dec!(100),
            is_below_minimum: false,
        }];

        let shortfalls = account_funding_shortfalls(&lines, &HashMap::new(), no_external_cash());

        assert!(shortfalls.is_empty());
    }

    #[test]
    fn every_account_in_scope_is_reported_even_with_nothing_placed_in_it() {
        let lines = vec![AssignedLine {
            asset_id: "vti".to_string(),
            account_id: Some("acc-2".to_string()),
            amount: dec!(700),
            quantity: dec!(7),
            unit_price: dec!(100),
            is_below_minimum: false,
        }];
        let cash = HashMap::from([
            ("acc-1".to_string(), dec!(1000)),
            ("acc-2".to_string(), dec!(500)),
        ]);
        let external = HashMap::from([("acc-2".to_string(), dec!(100))]);

        let funding = account_funding(
            &lines,
            &["acc-1".to_string(), "acc-2".to_string()],
            &cash,
            &external,
        );

        assert_eq!(funding.len(), 2);
        assert_eq!(funding[0].account_id, "acc-1");
        assert_eq!(funding[0].remaining, dec!(1000));
        assert_eq!(funding[1].increases, dec!(700));
        assert_eq!(funding[1].remaining, dec!(-100));
    }

    // ── Security weights (design note of PR #2600) ───────────────────────────
    //
    // Each test reproduces an example of the note's sections 3 and 4. The
    // planning total is what the securities hold plus the cash, with no cash
    // sleeve, as in the note's examples.

    const SPLIT: &[(&str, i32)] = &[("EQUITY", 6000), ("FIXED_INCOME", 4000)];

    fn equity(id: &str, value: Decimal) -> SecurityInput {
        holding(id, &[("EQUITY", value)])
    }

    fn fixed_income(id: &str, value: Decimal) -> SecurityInput {
        holding(id, &[("FIXED_INCOME", value)])
    }

    /// A security the selected accounts do not hold. Its taxonomy assignment
    /// comes with the weights ([`assigned`]).
    fn unheld(id: &str) -> SecurityInput {
        holding(id, &[])
    }

    fn categories_of(targets: &[(&str, i32)], securities: &[SecurityInput]) -> Vec<CategoryTarget> {
        targets
            .iter()
            .map(|(id, bps)| {
                category(
                    id,
                    *bps,
                    securities
                        .iter()
                        .map(|security| security.value_in(id))
                        .sum(),
                )
            })
            .collect()
    }

    fn weighted(entries: &[(&str, &str, i32)]) -> SecurityWeights {
        SecurityWeights {
            weights: entries
                .iter()
                .map(|(category_id, asset_id, weight_bps)| SecurityWeight {
                    category_id: category_id.to_string(),
                    asset_id: asset_id.to_string(),
                    weight_bps: *weight_bps,
                })
                .collect(),
            unheld_assignments: HashMap::new(),
        }
    }

    fn assigned(
        mut weights: SecurityWeights,
        asset_id: &str,
        category_id: &str,
    ) -> SecurityWeights {
        weights.unheld_assignments.insert(
            asset_id.to_string(),
            vec![(category_id.to_string(), Decimal::ONE)],
        );
        weights
    }

    fn run_weighted(
        mode: WorksheetMode,
        targets: &[(&str, i32)],
        securities: &[SecurityInput],
        cash: Decimal,
        weights: &SecurityWeights,
    ) -> SequenceOutput {
        let categories = categories_of(targets, securities);
        let planning_total = categories
            .iter()
            .map(|category| category.current_value)
            .sum::<Decimal>()
            + cash;
        let resolved = resolve_security_weights(weights, &categories, securities).unwrap();
        run_weighted_sequence(
            &SequenceInput {
                mode,
                categories: &categories,
                securities,
                planning_total,
                cash,
                external_cash: no_external_cash(),
                cash_category_id: None,
            },
            &resolved,
        )
    }

    /// One signed amount per security before the limits, to the cent.
    fn net(output: &SequenceOutput) -> Vec<(String, Decimal)> {
        let mut totals: HashMap<String, Decimal> = HashMap::new();
        for increase in &output.increases {
            *totals.entry(increase.asset_id.clone()).or_default() += increase.amount;
        }
        for reduction in &output.reductions {
            *totals.entry(reduction.asset_id.clone()).or_default() -= reduction.amount;
        }
        let mut netted: Vec<(String, Decimal)> = totals
            .into_iter()
            .map(|(asset_id, amount)| (asset_id, amount.round_dp(2)))
            .filter(|(_, amount)| *amount != Decimal::ZERO)
            .collect();
        netted.sort();
        netted
    }

    fn amounts(entries: &[(&str, Decimal)]) -> Vec<(String, Decimal)> {
        let mut amounts: Vec<(String, Decimal)> = entries
            .iter()
            .map(|(asset_id, amount)| (asset_id.to_string(), *amount))
            .collect();
        amounts.sort();
        amounts
    }

    fn unresolved_of(output: &SequenceOutput) -> Vec<(String, Decimal, UnresolvedReason)> {
        output
            .unresolved
            .iter()
            .map(|entry| {
                (
                    entry.category_id.clone(),
                    entry.amount.round_dp(2),
                    entry.reason.clone(),
                )
            })
            .collect()
    }

    fn limited_with(
        output: SequenceOutput,
        securities: &[SecurityInput],
        cash: Decimal,
        turnover_cap: Option<Decimal>,
        whole_shares_only: bool,
    ) -> LimitedAdjustments {
        apply_limits(
            output.increases,
            output.reductions,
            securities,
            &LimitsInput {
                tracked_cash: cash,
                turnover_cap,
                whole_shares_only,
                ..limits()
            },
        )
    }

    fn line_amounts(limited: &LimitedAdjustments) -> Vec<(String, Decimal)> {
        let mut lines: Vec<(String, Decimal)> = limited
            .lines
            .iter()
            .map(|line| (line.asset_id.clone(), line.amount.round_dp(2)))
            .collect();
        lines.sort();
        lines
    }

    /// What a category holds once the lines are applied, each spread by its
    /// security's own classification.
    fn class_after(
        securities: &[SecurityInput],
        lines: &[LimitedLine],
        category_id: &str,
    ) -> Decimal {
        let held: Decimal = securities
            .iter()
            .map(|security| security.value_in(category_id))
            .sum();
        let moved: Decimal = lines
            .iter()
            .filter_map(|line| {
                let security = securities
                    .iter()
                    .find(|security| security.asset_id == line.asset_id)?;
                let classified = classified_value(security);
                (classified > Decimal::ZERO)
                    .then(|| line.amount * security.value_in(category_id) / classified)
            })
            .sum();
        (held + moved).round_dp(2)
    }

    #[test]
    fn a_partial_category_fills_the_weighted_security_and_the_rest_toward_their_targets() {
        // Section 3.1: Equity 60 000 against 40 000 held, VWCE 50 % of Equity.
        let securities = vec![
            equity("vwce", dec!(20000)),
            equity("aapl", dec!(15000)),
            equity("msft", dec!(5000)),
            fixed_income("bnd", dec!(40000)),
        ];

        let result = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &weighted(&[("EQUITY", "vwce", 5000)]),
        );

        // VWCE +10 000 to its target; the rest's +10 000 split 15 : 5.
        assert_eq!(
            net(&result),
            amounts(&[
                ("aapl", dec!(7500)),
                ("msft", dec!(2500)),
                ("vwce", dec!(10000)),
            ])
        );
        assert!(result.unresolved.is_empty());
    }

    #[test]
    fn a_rest_without_a_security_leaves_the_category_gap_unresolved_in_invest_cash() {
        // Section 3.1 with §4.4: VWCE alone in Equity at 40 000, weighted 50 %.
        let securities = vec![
            equity("vwce", dec!(40000)),
            fixed_income("bnd", dec!(40000)),
        ];
        let weights = weighted(&[("EQUITY", "vwce", 5000)]);

        let result = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &weights,
        );

        // VWCE is above its 30 000 target and the rest has nothing to carry its
        // 30 000. Invest cash reports the category's 20 000, not the part's.
        assert!(result.increases.is_empty());
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(20000),
                UnresolvedReason::NoRecordedSecurity
            )]
        );
        let limited = limited_with(result, &securities, dec!(20000), None, false);
        assert_eq!(limited.remaining_cash, dec!(20000));

        // Without the weight, §4.2 puts the 20 000 on VWCE.
        let today = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &SecurityWeights::default(),
        );
        assert_eq!(net(&today), amounts(&[("vwce", dec!(20000))]));
    }

    #[test]
    fn an_empty_rest_is_never_reduced_by_invest_cash_and_can_be_by_rebalance() {
        // Section 3.1, rule 3: VWCE 100 % of Equity, so AAPL's target is 0.
        let securities = vec![
            equity("vwce", dec!(30000)),
            equity("aapl", dec!(10000)),
            fixed_income("bnd", dec!(40000)),
        ];
        let weights = weighted(&[("EQUITY", "vwce", 10000)]);

        let invest = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &weights,
        );
        assert_eq!(net(&invest), amounts(&[("vwce", dec!(20000))]));

        let rebalance = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(20000),
            &weights,
        );
        assert_eq!(
            net(&rebalance),
            amounts(&[("aapl", dec!(-10000)), ("vwce", dec!(30000))])
        );
    }

    #[test]
    fn an_explicit_zero_is_a_target_of_nothing_and_no_weight_is_the_rest() {
        // Section 3.1, rule 4.
        let securities = vec![
            equity("vwce", dec!(20000)),
            equity("aapl", dec!(20000)),
            fixed_income("bnd", dec!(40000)),
        ];

        let zero = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &weighted(&[("EQUITY", "aapl", 0)]),
        );
        assert_eq!(net(&zero), amounts(&[("vwce", dec!(20000))]));

        let no_weight = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(20000),
            &SecurityWeights::default(),
        );
        assert_eq!(
            net(&no_weight),
            amounts(&[("aapl", dec!(10000)), ("vwce", dec!(10000))])
        );
    }

    #[test]
    fn the_split_goes_toward_each_part_target_rather_than_gap_times_weight() {
        // Section 3.3: Equity +10 000 with VWCE 40 000 and AAPL 10 000, both
        // weighted 50 %. Gap × weight would give +5 000 each, adding to VWCE
        // while it is 10 000 above its target.
        let securities = vec![
            equity("vwce", dec!(40000)),
            equity("aapl", dec!(10000)),
            fixed_income("bnd", dec!(40000)),
        ];

        let result = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]),
        );
        assert_eq!(net(&result), amounts(&[("aapl", dec!(10000))]));

        let today = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &SecurityWeights::default(),
        );
        assert_eq!(
            net(&today),
            amounts(&[("aapl", dec!(2000)), ("vwce", dec!(8000))])
        );
    }

    /// Section 4.1: Equity target 60 000, VWCE 50 %, AAPL 30 %, MSFT 20 %,
    /// held 34 000 / 10 000 / 6 000.
    fn three_weighted() -> (Vec<SecurityInput>, SecurityWeights) {
        (
            vec![
                equity("vwce", dec!(34000)),
                equity("aapl", dec!(10000)),
                equity("msft", dec!(6000)),
                fixed_income("bnd", dec!(40000)),
            ],
            weighted(&[
                ("EQUITY", "vwce", 5000),
                ("EQUITY", "aapl", 3000),
                ("EQUITY", "msft", 2000),
            ]),
        )
    }

    #[test]
    fn an_excluded_weighted_security_hands_its_share_on_only_up_to_the_other_targets() {
        let (mut securities, weights) = three_weighted();

        let every = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );
        assert_eq!(
            net(&every),
            amounts(&[("aapl", dec!(5714.29)), ("msft", dec!(4285.71))])
        );

        securities[1].is_eligible_for_increase = false;
        let capped = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );
        // MSFT reaches its target, VWCE stays above its own, 4 000 is left.
        assert_eq!(net(&capped), amounts(&[("msft", dec!(6000))]));
        assert_eq!(
            unresolved_of(&capped),
            vec![(
                "EQUITY".to_string(),
                dec!(4000),
                UnresolvedReason::NoEligibleSecurity
            )]
        );

        // §4.2 hands AAPL's share to the others without a ceiling.
        let today = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &SecurityWeights::default(),
        );
        assert_eq!(
            net(&today),
            amounts(&[("msft", dec!(1500)), ("vwce", dec!(8500))])
        );
    }

    #[test]
    fn an_unpriced_weighted_security_hands_its_share_on_only_up_to_the_other_targets() {
        let (mut securities, weights) = three_weighted();
        securities[1].unit_price = None;

        let result = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );

        assert_eq!(net(&result), amounts(&[("msft", dec!(6000))]));
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(4000),
                UnresolvedReason::NoUsablePrice
            )]
        );
    }

    #[test]
    fn a_protected_weighted_security_gives_nothing_and_leaves_a_negative_amount() {
        // Section 4.1, second point. Equity 70 000 against 60 000: VWCE 5 000
        // and AAPL 12 000 above their targets, AAPL under a do-not-sell rule.
        let mut securities = vec![
            equity("vwce", dec!(35000)),
            equity("aapl", dec!(30000)),
            equity("msft", dec!(5000)),
            fixed_income("bnd", dec!(30000)),
        ];
        securities[1].positions[0].can_reduce = false;

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            Decimal::ZERO,
            &weighted(&[
                ("EQUITY", "vwce", 5000),
                ("EQUITY", "aapl", 3000),
                ("EQUITY", "msft", 2000),
            ]),
        );

        // VWCE comes down to its target and no further; AAPL takes no part in
        // the exchange, so MSFT gets nothing from it.
        assert_eq!(
            net(&result),
            amounts(&[("bnd", dec!(10000)), ("vwce", dec!(-5000))])
        );
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(-5000),
                UnresolvedReason::NoEligibleSecurity
            )]
        );
    }

    /// Section 3.3: Equity on target after the cash, split VWCE 40 000 /
    /// AAPL 10 000 against 50 / 50, and 10 000 of cash.
    fn uneven_equity() -> (Vec<SecurityInput>, SecurityWeights) {
        (
            vec![
                equity("vwce", dec!(40000)),
                equity("aapl", dec!(10000)),
                fixed_income("bnd", dec!(40000)),
            ],
            weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]),
        )
    }

    #[test]
    fn rebalance_step_two_exchanges_between_the_parts_of_a_category_on_target() {
        let (securities, weights) = uneven_equity();

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );

        // Step 1 puts the cash on AAPL; step 2 exchanges 10 000 from VWCE to
        // AAPL: 30 000 / 30 000 before limits.
        assert_eq!(
            net(&result),
            amounts(&[("aapl", dec!(20000)), ("vwce", dec!(-10000))])
        );
    }

    #[test]
    fn a_turnover_cap_shortens_the_exchange_with_both_factors_stated() {
        // Section 4.3: the same target with a 5 % cap.
        let (securities, weights) = uneven_equity();
        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );

        let limited = limited_with(result, &securities, dec!(10000), Some(dec!(5000)), false);

        assert_eq!(
            line_amounts(&limited),
            amounts(&[("aapl", dec!(15000)), ("vwce", dec!(-5000))])
        );
        assert_eq!(limited.scaling.reduction_factor, Some(dec!(0.5)));
        assert_eq!(limited.scaling.increase_factor, Some(dec!(0.75)));
        assert_eq!(
            class_after(&securities, &limited.lines, "EQUITY"),
            dec!(60000)
        );
    }

    #[test]
    fn rebalance_step_two_moves_the_category_then_exchanges_between_its_parts() {
        // Equity 10 000 below target with VWCE 10 000 above its own: the
        // category move fills AAPL by the category gap, the exchange does the
        // rest.
        let securities = vec![
            equity("vwce", dec!(40000)),
            equity("aapl", dec!(10000)),
            fixed_income("bnd", dec!(50000)),
        ];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]),
        );

        assert_eq!(
            net(&result),
            amounts(&[
                ("aapl", dec!(20000)),
                ("bnd", dec!(-10000)),
                ("vwce", dec!(-10000)),
            ])
        );
    }

    #[test]
    fn class_bound_leaves_an_overweight_part_alone_when_its_rest_cannot_take_anything() {
        // Section 3.3, first example of the bound: VWCE alone in Equity at
        // 40 000, weighted 50 %; Fixed income held at 50 000; 10 000 cash.
        let securities = vec![
            equity("vwce", dec!(40000)),
            fixed_income("bnd", dec!(50000)),
        ];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weighted(&[("EQUITY", "vwce", 5000)]),
        );

        // VWCE is not sold while Equity is 20 000 below target; Fixed income
        // comes down to 40 000.
        assert_eq!(net(&result), amounts(&[("bnd", dec!(-10000))]));
        // With unresolved parts (choice 2) the rest reports all it is short of,
        // 30 000. The note's 20 000 is Equity's gap, which is what
        // `category_unresolved` would report without that choice.
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(30000),
                UnresolvedReason::NoRecordedSecurity
            )]
        );
    }

    #[test]
    fn class_bound_keeps_a_category_on_target_whose_rest_has_no_security() {
        // Section 3.3, second example: AAPL and MSFT 10 % each of Equity, the
        // other 80 % with no security. Lines on their own would sell 24 000 of
        // each.
        let securities = vec![
            equity("aapl", dec!(30000)),
            equity("msft", dec!(30000)),
            fixed_income("bnd", dec!(40000)),
        ];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 1000), ("EQUITY", "msft", 1000)]),
        );

        assert!(net(&result).is_empty());
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(48000),
                UnresolvedReason::NoRecordedSecurity
            )]
        );
    }

    #[test]
    fn class_bound_does_not_sell_into_cash_what_no_part_of_the_class_can_take() {
        // Section 3.3, third example: the stock picker, AAPL left out.
        let mut securities = vec![equity("aapl", dec!(40000)), equity("msft", dec!(60000))];
        securities[0].is_eligible_for_increase = false;

        let result = run_weighted(
            WorksheetMode::Rebalance,
            &[("EQUITY", 10000)],
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 5000), ("EQUITY", "msft", 5000)]),
        );

        assert!(net(&result).is_empty());
        assert_eq!(
            unresolved_of(&result),
            vec![(
                "EQUITY".to_string(),
                dec!(10000),
                UnresolvedReason::NoEligibleSecurity
            )]
        );
    }

    #[test]
    fn unresolved_parts_are_reported_by_reason_in_a_category_on_target() {
        // Choice 2: Equity on target, AAPL left out 10 000 below its target and
        // a rest with no security 20 000 below its own.
        let mut securities = vec![equity("aapl", dec!(30000)), equity("msft", dec!(70000))];
        securities[0].is_eligible_for_increase = false;

        let result = run_weighted(
            WorksheetMode::Rebalance,
            &[("EQUITY", 10000)],
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 4000), ("EQUITY", "msft", 4000)]),
        );

        assert!(net(&result).is_empty());
        assert_eq!(
            unresolved_of(&result),
            vec![
                (
                    "EQUITY".to_string(),
                    dec!(20000),
                    UnresolvedReason::NoRecordedSecurity
                ),
                (
                    "EQUITY".to_string(),
                    dec!(10000),
                    UnresolvedReason::NoEligibleSecurity
                ),
            ]
        );
    }

    #[test]
    fn an_exchange_with_a_turnover_cap_leaves_the_class_above_its_target() {
        // Section 3.4, cap example.
        let securities = vec![
            equity("vwce", dec!(40000)),
            equity("aapl", dec!(20000)),
            fixed_income("bnd", dec!(30000)),
        ];
        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]),
        );

        let limited = limited_with(result, &securities, dec!(10000), Some(dec!(5000)), false);

        assert_eq!(
            line_amounts(&limited),
            amounts(&[
                ("aapl", dec!(7500)),
                ("bnd", dec!(7500)),
                ("vwce", dec!(-5000)),
            ])
        );
        assert_eq!(
            class_after(&securities, &limited.lines, "EQUITY"),
            dec!(62500)
        );
        assert_eq!(
            class_after(&securities, &limited.lines, "FIXED_INCOME"),
            dec!(37500)
        );
    }

    #[test]
    fn an_exchange_with_short_funding_leaves_the_class_below_its_target() {
        // Section 3.4, shortfall example: Gold under a do-not-sell rule.
        let mut securities = vec![
            equity("vwce", dec!(40000)),
            equity("aapl", dec!(20000)),
            fixed_income("bnd", dec!(20000)),
            holding("gld", &[("GOLD", dec!(20000))]),
        ];
        securities[3].positions[0].can_reduce = false;
        let targets = &[("EQUITY", 6000), ("FIXED_INCOME", 3000), ("GOLD", 1000)];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            targets,
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]),
        );
        let limited = limited_with(result, &securities, Decimal::ZERO, None, false);

        assert_eq!(
            line_amounts(&limited),
            amounts(&[
                ("aapl", dec!(5000)),
                ("bnd", dec!(5000)),
                ("vwce", dec!(-10000)),
            ])
        );
        assert_eq!(
            class_after(&securities, &limited.lines, "EQUITY"),
            dec!(55000)
        );
        assert_eq!(
            class_after(&securities, &limited.lines, "FIXED_INCOME"),
            dec!(25000)
        );

        // Without weights nothing happens: Fixed income has no funding.
        let today = run_weighted(
            WorksheetMode::Rebalance,
            targets,
            &securities,
            Decimal::ZERO,
            &SecurityWeights::default(),
        );
        let today = limited_with(today, &securities, Decimal::ZERO, None, false);
        assert!(today.lines.is_empty());
    }

    fn priced(id: &str, category_id: &str, value: Decimal, price: Decimal) -> SecurityInput {
        let mut security = holding(id, &[(category_id, value)]);
        security.unit_price = Some(price);
        security.positions[0].quantity = value / price;
        security
    }

    #[test]
    fn whole_units_give_the_same_results_within_one_unit() {
        // The examples of sections 3.3, 4.3 and 3.4 with uneven prices.
        let cases = [
            (dec!(10000), dec!(10000), None),
            (dec!(10000), dec!(10000), Some(dec!(5000))),
            (dec!(20000), dec!(30000), Some(dec!(5000))),
        ];
        for (aapl, bnd, cap) in cases {
            let securities = vec![
                priced("vwce", "EQUITY", dec!(40000), dec!(97.31)),
                priced("aapl", "EQUITY", aapl, dec!(183.17)),
                priced("bnd", "FIXED_INCOME", bnd, dec!(71.5)),
            ];
            let weights = weighted(&[("EQUITY", "vwce", 5000), ("EQUITY", "aapl", 5000)]);
            let run = || {
                run_weighted(
                    WorksheetMode::Rebalance,
                    SPLIT,
                    &securities,
                    dec!(10000),
                    &weights,
                )
            };

            let fractional = limited_with(run(), &securities, dec!(10000), cap, false);
            let whole = limited_with(run(), &securities, dec!(10000), cap, true);

            for line in &fractional.lines {
                let floored = whole
                    .lines
                    .iter()
                    .find(|candidate| candidate.asset_id == line.asset_id)
                    .map(|candidate| candidate.amount)
                    .unwrap_or(Decimal::ZERO);
                assert!(floored.abs() <= line.amount.abs(), "{}", line.asset_id);
                assert!(
                    line.amount.abs() - floored.abs() < line.unit_price,
                    "{}",
                    line.asset_id
                );
            }
        }
    }

    #[test]
    fn an_unheld_weighted_security_is_bought_and_moves_its_category() {
        // Section 4.1: MSFT 30 % of Equity, not held.
        let securities = vec![
            equity("vwce", dec!(50000)),
            unheld("msft"),
            fixed_income("bnd", dec!(40000)),
        ];
        let weights = assigned(weighted(&[("EQUITY", "msft", 3000)]), "msft", "EQUITY");

        let invest = run_weighted(
            WorksheetMode::InvestCash,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );
        assert_eq!(net(&invest), amounts(&[("msft", dec!(10000))]));

        // Step 1's 10 000 lands in Equity by MSFT's assignment, so step 2 sees
        // Equity on target and only exchanges: MSFT ends at its 18 000.
        let rebalance = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );
        assert_eq!(
            net(&rebalance),
            amounts(&[("msft", dec!(18000)), ("vwce", dec!(-8000))])
        );
    }

    /// Section 4.1, a class nothing is held in: Gold 10 %, carried by SGLN.
    fn new_class(weight_bps: Option<i32>) -> (Vec<SecurityInput>, SecurityWeights) {
        let securities = vec![
            equity("vwce", dec!(60000)),
            fixed_income("bnd", dec!(30000)),
            unheld("sgln"),
        ];
        let weights = match weight_bps {
            Some(bps) => assigned(weighted(&[("GOLD", "sgln", bps)]), "sgln", "GOLD"),
            None => SecurityWeights::default(),
        };
        (securities, weights)
    }

    const WITH_GOLD: &[(&str, i32)] = &[("EQUITY", 5000), ("FIXED_INCOME", 4000), ("GOLD", 1000)];

    fn gold_unresolved(amount: Decimal) -> Vec<(String, Decimal, UnresolvedReason)> {
        vec![(
            "GOLD".to_string(),
            amount,
            UnresolvedReason::NoRecordedSecurity,
        )]
    }

    #[test]
    fn a_weighted_security_carries_a_class_nothing_is_held_in() {
        let run = |mode: WorksheetMode, weight_bps: Option<i32>| {
            let (securities, weights) = new_class(weight_bps);
            run_weighted(mode, WITH_GOLD, &securities, dec!(10000), &weights)
        };

        let today = run(WorksheetMode::InvestCash, None);
        assert_eq!(net(&today), amounts(&[("bnd", dec!(10000))]));
        assert_eq!(unresolved_of(&today), gold_unresolved(dec!(10000)));
        let today = run(WorksheetMode::Rebalance, None);
        assert_eq!(
            net(&today),
            amounts(&[("bnd", dec!(10000)), ("vwce", dec!(-10000))])
        );
        assert_eq!(unresolved_of(&today), gold_unresolved(dec!(10000)));

        let full = run(WorksheetMode::InvestCash, Some(10000));
        assert_eq!(
            net(&full),
            amounts(&[("bnd", dec!(5000)), ("sgln", dec!(5000))])
        );
        assert!(full.unresolved.is_empty());
        let full = run(WorksheetMode::Rebalance, Some(10000));
        assert_eq!(
            net(&full),
            amounts(&[
                ("bnd", dec!(10000)),
                ("sgln", dec!(10000)),
                ("vwce", dec!(-10000)),
            ])
        );
        assert!(full.unresolved.is_empty());

        let partial = run(WorksheetMode::InvestCash, Some(6000));
        assert_eq!(
            net(&partial),
            amounts(&[("bnd", dec!(6250)), ("sgln", dec!(3750))])
        );
        assert_eq!(unresolved_of(&partial), gold_unresolved(dec!(4000)));
        let partial = run(WorksheetMode::Rebalance, Some(6000));
        assert_eq!(
            net(&partial),
            amounts(&[
                ("bnd", dec!(10000)),
                ("sgln", dec!(6000)),
                ("vwce", dec!(-10000)),
            ])
        );
        assert_eq!(unresolved_of(&partial), gold_unresolved(dec!(4000)));
        let (securities, _) = new_class(Some(6000));
        let limited = limited_with(partial, &securities, dec!(10000), None, false);
        assert_eq!(limited.remaining_cash, dec!(4000));
    }

    #[test]
    fn rebalance_runs_two_passes_and_no_more_with_weights() {
        // A 50/50 fund weighted 30 % of Equity: what it receives for Equity
        // also lands in Fixed income. The second pass works from the first
        // one's projection and nothing is recalculated after it, so Equity
        // ends below its target rather than being chased by a third pass.
        let securities = vec![
            equity("vwce", dec!(40000)),
            holding(
                "bal",
                &[("EQUITY", dec!(5000)), ("FIXED_INCOME", dec!(5000))],
            ),
            fixed_income("bnd", dec!(40000)),
        ];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weighted(&[("EQUITY", "bal", 3000)]),
        );

        assert_eq!(
            net(&result),
            amounts(&[
                ("bal", dec!(16296.30)),
                ("bnd", dec!(-8296.30)),
                ("vwce", dec!(2000)),
            ])
        );
        let limited = limited_with(result, &securities, dec!(10000), None, false);
        assert_eq!(
            class_after(&securities, &limited.lines, "EQUITY"),
            dec!(55148.15)
        );
    }

    fn assert_same_sequence(left: &SequenceOutput, right: &SequenceOutput) {
        assert_eq!(left.increases, right.increases);
        assert_eq!(left.reductions, right.reductions);
        assert_eq!(left.cash_factor, right.cash_factor);
        let unresolved = |output: &SequenceOutput| -> Vec<(String, Decimal, UnresolvedReason)> {
            output
                .unresolved
                .iter()
                .map(|entry| {
                    (
                        entry.category_id.clone(),
                        entry.amount,
                        entry.reason.clone(),
                    )
                })
                .collect()
        };
        assert_eq!(unresolved(left), unresolved(right));
    }

    #[test]
    fn a_target_without_weights_gives_today_results() {
        let (categories, securities) = tilted();
        let blend_categories = vec![
            category("EQUITY", 5000, dec!(6000)),
            category("FIXED_INCOME", 5000, dec!(4000)),
        ];
        let blend = vec![holding(
            "blend",
            &[("EQUITY", dec!(6000)), ("FIXED_INCOME", dec!(4000))],
        )];
        let unplaceable = vec![
            category("EQUITY", 8000, dec!(9000)),
            category("COMMODITIES", 2000, dec!(1000)),
        ];
        let vti = vec![holding("vti", &[("EQUITY", dec!(9000))])];
        // A weight on a security not classified in the category does not
        // apply (section 3.1, rule 6), so it changes nothing either.
        let stray = weighted(&[("EQUITY", "bnd", 5000)]);

        for mode in [WorksheetMode::InvestCash, WorksheetMode::Rebalance] {
            for (categories, securities, weights) in [
                (&categories, &securities, SecurityWeights::default()),
                (&categories, &securities, stray.clone()),
                (&blend_categories, &blend, SecurityWeights::default()),
                (&unplaceable, &vti, SecurityWeights::default()),
            ] {
                let input = sequence(mode.clone(), categories, securities, dec!(500));
                let resolved = resolve_security_weights(&weights, categories, securities).unwrap();
                assert!(resolved.by_category.is_empty());

                assert_same_sequence(
                    &run_weighted_sequence(&input, &resolved),
                    &run_sequence(&input),
                );
            }
        }
    }

    #[test]
    fn weights_that_cannot_be_worked_from_are_refused() {
        let mut categories = vec![
            category("CASH", 0, dec!(1000)),
            category("EQUITY", 10000, dec!(9000)),
        ];
        categories[0].is_cash = true;
        let securities = vec![equity("vti", dec!(4500)), equity("vxus", dec!(4500))];
        let refused = |entries: &[(&str, &str, i32)]| {
            resolve_security_weights(&weighted(entries), &categories, &securities).unwrap_err()
        };

        assert!(matches!(
            refused(&[("EQUITY", "vti", 10001)]),
            SecurityWeightError::OutOfRange { .. }
        ));
        assert!(matches!(
            refused(&[("EQUITY", "vti", -1)]),
            SecurityWeightError::OutOfRange { .. }
        ));
        assert!(matches!(
            refused(&[("EQUITY", "vti", 3000), ("EQUITY", "vti", 3000)]),
            SecurityWeightError::Duplicate { .. }
        ));
        assert!(matches!(
            refused(&[("EQUITY", "vti", 6000), ("EQUITY", "vxus", 5000)]),
            SecurityWeightError::AboveCategory { .. }
        ));
        assert!(matches!(
            refused(&[("BONDS", "vti", 5000)]),
            SecurityWeightError::UnknownCategory { .. }
        ));
        assert!(matches!(
            refused(&[("CASH", "vti", 5000)]),
            SecurityWeightError::CashCategory { .. }
        ));
    }

    #[test]
    fn a_weight_that_does_not_apply_falls_into_the_rest() {
        // Section 3.1, rule 6, and section 5.5: a security not in scope, not
        // classified in the category, or not held and given no assignment.
        let categories = vec![category("EQUITY", 10000, dec!(9000))];
        let securities = vec![
            equity("vti", dec!(9000)),
            fixed_income("bnd", dec!(1000)),
            unheld("msft"),
        ];

        let resolved = resolve_security_weights(
            &weighted(&[
                ("EQUITY", "gone", 2000),
                ("EQUITY", "bnd", 2000),
                ("EQUITY", "msft", 2000),
                ("EQUITY", "vti", 2000),
            ]),
            &categories,
            &securities,
        )
        .unwrap();

        assert_eq!(
            resolved.in_category("EQUITY"),
            Some(&[("vti".to_string(), dec!(0.2))][..])
        );
    }

    #[test]
    fn an_assignment_naming_a_category_twice_projects_like_one_naming_it_once() {
        // The weighted part and the category projection must read the same
        // share, or step 2 sees Equity on target with MSFT still short and
        // buys it past its 18 000 target.
        let securities = vec![
            equity("vwce", dec!(50000)),
            unheld("msft"),
            fixed_income("bnd", dec!(40000)),
        ];
        let mut weights = weighted(&[("EQUITY", "msft", 3000)]);
        weights.unheld_assignments.insert(
            "msft".to_string(),
            vec![
                ("EQUITY".to_string(), Decimal::ONE),
                ("EQUITY".to_string(), Decimal::ONE),
            ],
        );

        let result = run_weighted(
            WorksheetMode::Rebalance,
            SPLIT,
            &securities,
            dec!(10000),
            &weights,
        );

        assert_eq!(
            net(&result),
            amounts(&[("msft", dec!(18000)), ("vwce", dec!(-8000))])
        );
    }

    #[test]
    fn the_rest_offers_no_more_than_its_split_can_sell() {
        // Equity on target: AAPL 20 000 below its 40 % target, the rest 20 000
        // above. VXUS holds 40 000 but only 5 000 of it may be sold, and the
        // rest's sale is split 50 / 50 by holdings, so the rest can raise
        // 10 000 before VXUS runs out. Offering 20 000 would let the held
        // quantity cut the sale while AAPL was still bought for 20 000.
        let mut vxus = equity("vxus", dec!(40000));
        vxus.positions[0].quantity = dec!(50);
        vxus.positions.push(PositionInput {
            account_id: "acc-2".to_string(),
            quantity: dec!(350),
            can_reduce: false,
        });
        let securities = vec![
            equity("aapl", dec!(20000)),
            equity("vti", dec!(40000)),
            vxus,
        ];

        let result = run_weighted(
            WorksheetMode::Rebalance,
            &[("EQUITY", 10000)],
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 4000)]),
        );
        assert_eq!(
            net(&result),
            amounts(&[
                ("aapl", dec!(10000)),
                ("vti", dec!(-5000)),
                ("vxus", dec!(-5000)),
            ])
        );

        // The exchange delivers what it planned: nothing is cut or scaled.
        let limited = limited_with(result, &securities, Decimal::ZERO, None, false);
        assert_eq!(
            line_amounts(&limited),
            amounts(&[
                ("aapl", dec!(10000)),
                ("vti", dec!(-5000)),
                ("vxus", dec!(-5000)),
            ])
        );
        assert_eq!(limited.scaling.increase_factor, None);
    }

    /// Equity and Fixed income on target. BAL carries 40 000 of each but only
    /// 10 000 of it may be sold; VTI carries 40 000 of Equity, all sellable.
    fn half_sellable_blend() -> Vec<SecurityInput> {
        let mut bal = holding(
            "bal",
            &[("EQUITY", dec!(40000)), ("FIXED_INCOME", dec!(40000))],
        );
        bal.positions[0].quantity = dec!(100);
        bal.positions.push(PositionInput {
            account_id: "acc-2".to_string(),
            quantity: dec!(700),
            can_reduce: false,
        });
        vec![
            equity("aapl", dec!(20000)),
            bal,
            equity("vti", dec!(40000)),
            fixed_income("bnd", dec!(20000)),
        ]
    }

    const BLEND_SPLIT: &[(&str, i32)] = &[("EQUITY", 6250), ("FIXED_INCOME", 3750)];

    #[test]
    fn the_rest_offers_what_its_securities_can_sell_whole() {
        // AAPL 20 000 below its 40 % target, the rest (BAL and VTI) 20 000
        // above. The sale is split 50 / 50 and lands on each security whole,
        // so BAL's 10 000 covers a 20 000 exchange; measuring it in Equity
        // alone would have halved it.
        let securities = half_sellable_blend();

        let result = run_weighted(
            WorksheetMode::Rebalance,
            BLEND_SPLIT,
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 4000)]),
        );
        let expected = amounts(&[
            ("aapl", dec!(20000)),
            ("bal", dec!(-10000)),
            ("vti", dec!(-10000)),
        ]);
        assert_eq!(net(&result), expected);

        let limited = limited_with(result, &securities, Decimal::ZERO, None, false);
        assert_eq!(line_amounts(&limited), expected);
        assert_eq!(limited.scaling.increase_factor, None);
    }

    #[test]
    fn a_weighted_security_offers_what_it_can_sell_whole() {
        // BAL weighted 20 % of Equity, 20 000 above its target; AAPL 20 000
        // below its 40 %. BAL can sell 10 000 of the whole security, and the
        // exchange offers all of it.
        let securities = half_sellable_blend();

        let result = run_weighted(
            WorksheetMode::Rebalance,
            BLEND_SPLIT,
            &securities,
            Decimal::ZERO,
            &weighted(&[("EQUITY", "aapl", 4000), ("EQUITY", "bal", 2000)]),
        );
        let expected = amounts(&[("aapl", dec!(10000)), ("bal", dec!(-10000))]);
        assert_eq!(net(&result), expected);

        let limited = limited_with(result, &securities, Decimal::ZERO, None, false);
        assert_eq!(line_amounts(&limited), expected);
        assert_eq!(limited.scaling.increase_factor, None);
    }
}
