//! Supplementary facts for the account page. Derived rows are written with
//! the normal projection, so their lifetime, invalidation and commit are the
//! same as the portfolio rows. The read path never replays transactions.
use super::persist::Resolved;
use crate::errors::{Error, Result};
use crate::portfolio::projection::{LotBook, WindowRows};
use engine::model::{
    decimal_serde, AccountId, AccountState, BasisStatus, DailyFlow, DateRange, LotDisposal,
    LotRecord, ProjectionBundle, ProjectionState, ValuationSeries, ValueStatus,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use wealthfolio_portfolio_engine as engine;

// Store the currency-dependent part only. Amounts must stay decimal strings
// across SQLite, including FX rates with more than eight decimal places.
#[derive(Serialize, Deserialize)]
pub(super) struct Day {
    pub flow: DailyFlow,
    #[serde(with = "decimal_serde")]
    pub eligible: Decimal,
    pub value: ValueStatus,
    pub basis: BasisStatus,
    #[serde(with = "decimal_serde")]
    pub cost: Decimal,
    #[serde(with = "decimal_serde")]
    pub net: Decimal,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Lot {
    #[serde(with = "decimal_serde")]
    pub original: Decimal,
    #[serde(with = "decimal_serde")]
    pub remaining: Decimal,
    #[serde(with = "decimal_serde")]
    pub fee: Decimal,
    #[serde(with = "decimal_serde")]
    pub tax: Decimal,
    #[serde(with = "decimal_serde")]
    pub rate: Decimal,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Disposal {
    #[serde(with = "decimal_serde")]
    pub proceeds: Decimal,
    #[serde(with = "decimal_serde")]
    pub cost: Decimal,
    #[serde(with = "decimal_serde")]
    pub realized: Decimal,
    #[serde(with = "decimal_serde")]
    pub rate: Decimal,
    pub proceeds_known: bool,
    pub cost_known: bool,
}

pub(super) fn unavailable() -> Error {
    Error::Unexpected("Account currency history is pending recalculation".into())
}

/// Each group carries its own checkpoint across windows. No prices are read
/// here. The same quote window feeds both views before either is written.
pub(super) struct NativeBook {
    pub group: engine::AccountCurrency,
    state: Option<ProjectionState>,
    started: BTreeSet<AccountId>,
    lots: BTreeMap<String, String>,
    disposals: BTreeMap<String, String>,
}

impl NativeBook {
    pub fn new(group: engine::AccountCurrency) -> Self {
        Self {
            group,
            state: None,
            started: BTreeSet::new(),
            lots: BTreeMap::new(),
            disposals: BTreeMap::new(),
        }
    }

    pub fn fold(
        &mut self,
        resolved: &Resolved,
        range: DateRange,
        surfaces: &engine::ResolvedSurfaces,
        rows: &mut [WindowRows],
    ) -> Result<()> {
        let seed = self
            .state
            .as_ref()
            .map(|s| {
                s.accounts
                    .iter()
                    .filter(|(id, _)| self.started.contains(*id))
                    .map(|(id, account)| (id.clone(), account.without_lots()))
                    .collect()
            })
            .unwrap_or_default();
        let bundle = self
            .group
            .project(&resolved.ledger, surfaces, self.state.take(), range)?;
        let r = self.group.resolved(&resolved.ledger, surfaces, range);
        let lots = engine::lot_records(&bundle, r.facts, &r.fx());
        let active: BTreeSet<_> = rows
            .iter()
            .map(|row| AccountId::new(&row.account_id))
            .filter(|id| self.group.accounts().contains(id))
            .collect();
        if !active.is_empty() {
            let series = engine::value_window(
                &engine::ValueInputs {
                    resolved: r,
                    bundle: &bundle,
                    lots: Some(&lots),
                },
                &seed,
                Some(&active),
            );
            attach_days(rows, &series)?;
        }
        // Closed lots disappear from the next window's checkpoint.
        for lot in lots.iter().filter(|l| {
            self.group.accounts().contains(&l.account)
                && (l.is_closed() || range.end == resolved.facts.policy().as_of)
        }) {
            self.lots.insert(
                lot.id.clone(),
                serde_json::to_string(&Lot {
                    original: lot.original_cost_basis_base,
                    remaining: lot.remaining_cost_basis_base,
                    fee: lot.fee_allocated_base,
                    tax: lot.tax_allocated_base,
                    rate: lot.fx_rate_to_base,
                })?,
            );
        }
        for d in bundle
            .disposals
            .iter()
            .filter(|d| self.group.accounts().contains(&d.account))
        {
            self.disposals.insert(
                d.id.clone(),
                serde_json::to_string(&Disposal {
                    proceeds: d.proceeds_base,
                    cost: d.cost_basis_base,
                    realized: d.realized_pnl_base,
                    rate: d.fx_rate_to_base,
                    proceeds_known: d.proceeds_base_known,
                    cost_known: d.cost_basis_base_known,
                })?,
            );
        }
        self.started.extend(bundle.keyframes.keys().cloned());
        self.state = Some(bundle.final_state);
        Ok(())
    }

    pub fn attach(&mut self, book: &mut LotBook) -> Result<()> {
        for l in &mut book.lots {
            l.account_performance = Some(self.lots.remove(&l.id).ok_or_else(unavailable)?);
        }
        for d in &mut book.disposals {
            d.account_performance = Some(self.disposals.remove(&d.id).ok_or_else(unavailable)?);
        }
        Ok(())
    }
}

fn attach_days(
    rows: &mut [WindowRows],
    series: &BTreeMap<AccountId, ValuationSeries>,
) -> Result<()> {
    for row in rows {
        let Some(native) = series.get(&AccountId::new(&row.account_id)) else {
            continue;
        };
        let mut days = native.days.iter();
        for v in &mut row.valuations {
            let d = days
                .find(|day| day.date == v.valuation_date)
                .ok_or_else(unavailable)?
                .stored();
            v.account_performance = Some(serde_json::to_string(&Day {
                flow: d.flow,
                eligible: d.performance_eligible_value_base,
                value: d.value_status,
                basis: d.basis_status,
                cost: d.cost_basis_base,
                net: d.net_contribution_base,
            })?);
        }
    }
    Ok(())
}

/// On a quote-only update, use the same stored snapshot totals as the
/// portfolio revaluation. No lots are refolded or activity facts changed.
pub(super) fn revalue(
    resolved: engine::Resolved<'_>,
    group: &engine::AccountCurrency,
    seed: &BTreeMap<AccountId, AccountState>,
    bundle: &ProjectionBundle,
    lots: &[LotRecord],
    disposals: &[LotDisposal],
    rows: &mut [WindowRows],
) -> Result<()> {
    let active: BTreeSet<_> = rows
        .iter()
        .map(|row| AccountId::new(&row.account_id))
        .filter(|id| group.accounts().contains(id))
        .collect();
    if active.is_empty() {
        return Ok(());
    }
    let local = |state: &AccountState| {
        let mut state = state.without_lots();
        state.net_contribution_base = state.net_contribution;
        state.cash_total_base = state.cash_total_account;
        for p in state.positions.values_mut() {
            p.cost_basis_base = p.cost_basis_account;
        }
        state
    };
    let seed = seed
        .iter()
        .filter(|(id, _)| active.contains(*id))
        .map(|(id, s)| (id.clone(), local(s)))
        .collect();
    let keyframes = bundle
        .keyframes
        .iter()
        .filter(|(id, _)| active.contains(*id))
        .map(|(id, frames)| {
            (
                id.clone(),
                frames
                    .iter()
                    .map(|f| engine::model::Keyframe {
                        date: f.date,
                        state: local(&f.state),
                    })
                    .collect(),
            )
        })
        .collect();
    let bundle = ProjectionBundle {
        keyframes,
        final_state: bundle.final_state.clone(),
        disposals: disposals
            .iter()
            .filter(|d| active.contains(&d.account))
            .cloned()
            .collect(),
        closures: vec![],
        diagnostics: bundle.diagnostics.clone(),
    };
    let r = group.resolved(resolved.ledger, resolved.surfaces, resolved.range);
    let series = engine::value_window(
        &engine::ValueInputs {
            resolved: r,
            bundle: &bundle,
            lots: Some(lots),
        },
        &seed,
        Some(&active),
    );
    attach_days(rows, &series)
}
