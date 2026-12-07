use std::collections::HashMap;

use anyhow::Result;

use super::{
    accepts_automatic_payee, ActivityPayee, Payee, PayeeDirectory, PayeeLinkState,
    PayeeRepositoryTrait, PAYEE_SOURCE_MANUAL,
};

/// In a payee filter, the transactions without a payee: not resolved, cleared
/// by the user, or naming one this device does not have.
pub const NO_PAYEE_FILTER: &str = "__none__";

/// The payees of a set of transactions, read together.
#[derive(Debug, Clone, Default)]
pub struct ActivityPayees {
    pub links: HashMap<String, ActivityPayee>,
    pub directory: PayeeDirectory,
}

impl ActivityPayees {
    pub async fn load(repo: &dyn PayeeRepositoryTrait, activity_ids: &[String]) -> Result<Self> {
        Ok(Self {
            links: repo.links_for_activities(activity_ids).await?,
            directory: repo.directory().await?,
        })
    }

    /// The payee shown for a transaction.
    pub fn payee(&self, activity_id: &str) -> Option<&Payee> {
        self.directory.payee_of(self.links.get(activity_id)?)
    }

    /// Whether no payee was found for a transaction yet. One the user cleared,
    /// or whose payee this device does not have, is settled.
    pub fn is_unresolved(&self, activity_id: &str) -> bool {
        accepts_automatic_payee(self.links.get(activity_id), &self.directory, false)
    }

    /// Whether the user set or cleared the transaction's payee by hand.
    pub fn by_hand(&self, activity_id: &str) -> bool {
        self.links
            .get(activity_id)
            .is_some_and(|link| link.source == PAYEE_SOURCE_MANUAL)
    }

    /// The payee and source of the transaction's row, as stored.
    pub fn stored(&self, activity_id: &str) -> Option<PayeeLinkState> {
        let link = self.links.get(activity_id)?;
        Some(PayeeLinkState {
            payee_id: link.payee_id.clone(),
            source: link.source.clone(),
        })
    }

    /// The recurring payment the transaction is kept with, as stored.
    pub fn subscription_id(&self, activity_id: &str) -> Option<&str> {
        self.links.get(activity_id)?.subscription_id.as_deref()
    }

    /// The name the transaction's source gave its payee.
    pub fn imported_name(&self, activity_id: &str) -> Option<&str> {
        self.links.get(activity_id)?.imported_name.as_deref()
    }

    /// Whether a filter has the transaction's payee. A merged payee's ID
    /// stands for the one shown, and one this device does not have matches
    /// nothing.
    pub fn matches(&self, activity_id: &str, filter: &[String]) -> bool {
        match self.payee(activity_id) {
            Some(payee) => filter
                .iter()
                .any(|id| self.directory.canonical_id(id) == Some(payee.id.as_str())),
            None => filter.iter().any(|id| id == NO_PAYEE_FILTER),
        }
    }
}
