//! Write-side account reporting. One scoped projection per foreign currency
//! shares the compiled ledger, quotes, splits and FX with the portfolio.
//! Project linked senders too: the receiver cannot reconstruct adjusted book
//! costs or execution rates from a portfolio-currency disposal after the fact.
use std::collections::{BTreeMap, BTreeSet};

use crate::model::*;
use crate::{
    project_accounts, CompiledLedger, EngineError, FxResolver, Resolved, ResolvedSurfaces,
};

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
                let scope = crate::scope::transfer_closure(facts, accounts.iter().cloned());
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
