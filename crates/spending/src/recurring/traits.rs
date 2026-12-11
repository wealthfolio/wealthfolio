use anyhow::Result;
use async_trait::async_trait;

use super::{NewSubscription, Subscription, UpdateSubscription};

#[async_trait]
pub trait SubscriptionRepositoryTrait: Send + Sync {
    /// Every saved subscription. One a newer app wrote, which this one cannot
    /// read, is left out.
    async fn list(&self) -> Result<Vec<Subscription>>;
    /// Saves a decision about a found series. If it was saved meanwhile, also
    /// in another window, that one takes the new status instead, so the last
    /// decision counts. The payee must exist when this writes. Its payments
    /// are kept with it.
    async fn decide(&self, decision: NewSubscription) -> Result<Subscription>;
    /// Also keeps these payments with it.
    async fn update(
        &self,
        id: &str,
        patch: UpdateSubscription,
        payments: Vec<String>,
    ) -> Result<Subscription>;
    /// Deletes the duplicates of a subscription as they are when this writes,
    /// and keeps the one that counts. Returns its ID.
    async fn merge_duplicates(&self, id: &str) -> Result<String>;
}
