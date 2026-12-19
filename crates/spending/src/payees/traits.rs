use std::collections::HashMap;

use anyhow::Result;
use async_trait::async_trait;

use super::{
    ActivityPayee, AutomaticPayeeAssignment, ClearedPayee, NewPayee, Payee, PayeeDirectory,
    PayeeHistoryLink, UpdatePayee,
};

/// Writes check the payees they select inside their own transaction, in place
/// of the foreign keys that references to payees do not have.
#[async_trait]
pub trait PayeeRepositoryTrait: Send + Sync {
    async fn directory(&self) -> Result<PayeeDirectory>;
    /// Returns the shown payee that already has this name, else creates one
    /// and matches its brand.
    async fn find_or_create(&self, new_payee: NewPayee) -> Result<Payee>;
    /// Rejects a name another shown payee has.
    async fn update(&self, id: &str, patch: UpdatePayee) -> Result<Payee>;
    /// Redirects `source_id` to the payee `target_id` is shown as. Both must
    /// exist, `source_id` must not be merged already, and the two must differ.
    async fn merge(&self, source_id: &str, target_id: &str) -> Result<()>;
    /// Deletes a shown payee and every payee merged into it. What names them
    /// is left as it is.
    async fn delete(&self, id: &str) -> Result<()>;
    /// Deletes a payee that nothing names: no transaction, rule, recurring
    /// payment or merge. Returns whether it was deleted.
    async fn delete_if_unused(&self, id: &str) -> Result<bool>;

    async fn links_for_activities(&self, ids: &[String]) -> Result<HashMap<String, ActivityPayee>>;
    /// Sets the payee by hand, or clears it by hand when none is given. The
    /// imported name is kept.
    async fn set_manual(&self, activity_ids: &[String], payee_id: Option<String>) -> Result<()>;
    /// [`Self::set_manual`] for the rows that are still unresolved when it
    /// writes. Returns the ones it set.
    async fn set_manual_if_unresolved(
        &self,
        activity_ids: &[String],
        payee_id: String,
    ) -> Result<Vec<String>>;
    /// Makes the rows unresolved again, so the next pass can assign a payee.
    async fn resume_automatic(&self, activity_ids: &[String]) -> Result<()>;
    /// Puts back what the rows held before the user cleared their payee: the
    /// payee and its source as given, or no payee yet for one that had no
    /// row. Only a row that is still cleared by hand when this writes is
    /// changed. Returns how many were.
    async fn restore_cleared(&self, cleared: Vec<ClearedPayee>) -> Result<usize>;
    /// [`Self::resume_automatic`] for the rows whose payee a rule still set
    /// when it writes. Returns how many it made unresolved.
    async fn clear_rule_payees(&self, activity_ids: &[String]) -> Result<usize>;

    /// Every link that says which payee a row's bank text was resolved to:
    /// set by hand or from an import, never by a rule, and rows the user
    /// cleared, with no payee. Each carries the text [`super::bank_text`]
    /// picks from the row's imported name, description and note; a row with
    /// none of them has no link here.
    async fn history(&self) -> Result<Vec<PayeeHistoryLink>>;
    /// Sets the payees a pass found, all or none. Each row is checked again
    /// in the transaction: it must still accept one
    /// ([`super::accepts_automatic_payee`]), its activity and the payee must
    /// still exist, and a link that already stands for the payee, also through
    /// a merge, is left as it is. Returns how many rows changed.
    async fn assign_automatic(
        &self,
        assignments: Vec<AutomaticPayeeAssignment>,
        overwrite: bool,
    ) -> Result<usize>;
}
