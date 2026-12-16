//! Windowed account-currency valuation. Only the daily reporting facts
//! are persisted. A currency can realize a gain on a different set of
//! disposals, so its lot book must never be joined to the portfolio's by ID.
use super::persist::{self, Resolved};
use crate::errors::{Error, Result};
use crate::portfolio::projection::WindowRows;
use crate::portfolio::valuation::AccountPerformanceDay;
use engine::model::{AccountId, DateRange, ProjectionState};
use std::collections::BTreeSet;
use wealthfolio_portfolio_engine as engine;

pub(super) fn unavailable() -> Error {
    Error::Unexpected("Account currency history is pending recalculation".into())
}

/// Each group carries its own checkpoint across windows. No prices are read
/// here. The same quote window feeds both views before either is written.
pub(super) struct AccountProjection {
    group: engine::AccountCurrency,
    state: Option<ProjectionState>,
    started: BTreeSet<AccountId>,
}

impl AccountProjection {
    pub fn new(group: engine::AccountCurrency) -> Self {
        Self {
            group,
            state: None,
            started: BTreeSet::new(),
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
        let active: BTreeSet<_> = rows
            .iter()
            .map(|row| AccountId::new(&row.account_id))
            .filter(|id| self.group.accounts().contains(id))
            .collect();
        if !active.is_empty() {
            let lots = engine::lot_records(&bundle, r.facts, &r.fx());
            let series = engine::value_window(
                &engine::ValueInputs {
                    resolved: r,
                    bundle: &bundle,
                    lots: Some(&lots),
                },
                &seed,
                Some(&active),
            );
            for row in rows {
                let id = AccountId::new(&row.account_id);
                if !active.contains(&id) || row.valuations.is_empty() {
                    continue;
                }
                let mut days = series.get(&id).ok_or_else(unavailable)?.days.iter();
                for v in &mut row.valuations {
                    let d = days
                        .find(|d| d.date == v.valuation_date)
                        .ok_or_else(unavailable)?
                        .stored();
                    #[cfg(test)]
                    assert_eq!(v.cost_basis, d.cost_basis_base, "account cost differs");
                    v.account_performance = Some(AccountPerformanceDay {
                        inflow: d.flow.inflow_base,
                        outflow: d.flow.outflow_base,
                        source: persist::flow_source(d.flow.source),
                        value_status: persist::value_status(d.value_status),
                        basis_status: persist::basis_status(d.basis_status),
                        net_contribution: d.net_contribution_base,
                    });
                }
            }
        }
        self.started.extend(bundle.keyframes.keys().cloned());
        self.state = Some(bundle.final_state);
        Ok(())
    }
}
