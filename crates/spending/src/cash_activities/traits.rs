use crate::activity_assignments::{ActivityTaxonomyAssignment, BulkCategoryAssignment};
use anyhow::Result;
use async_trait::async_trait;

use super::model::{
    AcceptedPayeeSuggestion, AppliedPayeeSuggestion, CashActivity, CashActivitySearchRequest,
    CashActivitySearchResponse, PayeeSuggestion, PayeeUsage, SpendingContext,
};
use super::service::CashActivityService;
use crate::payees::PayeeDirectory;

/// Surface of `CashActivityService` consumed by agent tools.
/// Mirrors the inherent method signatures exactly; extend (don't change)
/// when write tools need more of the service.
#[async_trait]
pub trait CashActivityServiceTrait: Send + Sync {
    async fn clear_allocations_reviewed(
        &self,
        _expected: crate::activity_splits::SplitReviewState,
        _taxonomy_id: &str,
    ) -> Result<()> {
        Err(anyhow::anyhow!("Reviewed allocation clearing unavailable"))
    }

    /// Full, classified Spending scope for the owning rule service. No FX and
    /// no payees, which it reads itself.
    async fn list_for_rules(&self, _account_ids: &[String]) -> Result<Vec<CashActivity>> {
        Err(anyhow::anyhow!("Rule source unavailable"))
    }

    /// Makes the transactions' payees automatic again and returns their
    /// accounts. Only the rule service finds the payees afterwards.
    async fn resume_payees(&self, _activity_ids: &[String]) -> Result<Vec<String>> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    /// The accounts of these transactions, when their payees may all be
    /// changed.
    async fn payee_accounts(&self, _activity_ids: &[String]) -> Result<Vec<String>> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    /// The payees, for reading a rule's references as they are shown.
    async fn payee_directory(&self) -> Result<PayeeDirectory> {
        Ok(PayeeDirectory::default())
    }

    /// How each payee is used over all Spending transactions.
    async fn payee_usage(&self, _base: &str, _timezone: &str) -> Result<Vec<PayeeUsage>> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    /// Sets the payee of these transactions by hand, or clears it by hand
    /// when none is given.
    async fn set_payee(&self, _activity_ids: &[String], _payee_id: Option<String>) -> Result<()> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    /// The payees proposed for transactions without one.
    async fn payee_suggestions(
        &self,
        _base: &str,
        _timezone: &str,
    ) -> Result<Vec<PayeeSuggestion>> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    /// Creates the payees of the accepted suggestions and sets them on the
    /// transactions of each that still have none.
    async fn accept_payee_suggestions(
        &self,
        _accepted: Vec<AcceptedPayeeSuggestion>,
    ) -> Result<Vec<AppliedPayeeSuggestion>> {
        Err(anyhow::anyhow!("Payees unavailable"))
    }

    async fn set_event_reviewed(
        &self,
        activity_id: &str,
        expected: Option<String>,
        event_id: Option<String>,
    ) -> Result<()>;

    async fn search(&self, req: CashActivitySearchRequest) -> Result<CashActivitySearchResponse>;
    async fn get_by_activity_ids(&self, activity_ids: &[String]) -> Result<Vec<CashActivity>>;
    async fn bulk_assign_categories(
        &self,
        items: &[BulkCategoryAssignment],
    ) -> Result<Vec<ActivityTaxonomyAssignment>>;
    async fn spending_account_ids(&self) -> Result<Vec<String>>;
    async fn context(&self) -> Result<SpendingContext>;
    async fn validate_splits(
        &self,
        activity_id: &str,
        splits: &[crate::activity_splits::NewActivitySplit],
    ) -> Result<()>;
    async fn replace_splits_reviewed(
        &self,
        expected: crate::activity_splits::SplitReviewState,
        splits: Vec<crate::activity_splits::NewActivitySplit>,
    ) -> Result<Vec<crate::activity_splits::ActivitySplit>>;
}

#[async_trait]
impl CashActivityServiceTrait for CashActivityService {
    async fn clear_allocations_reviewed(
        &self,
        expected: crate::activity_splits::SplitReviewState,
        taxonomy_id: &str,
    ) -> Result<()> {
        CashActivityService::clear_allocations_reviewed(self, expected, taxonomy_id).await
    }

    async fn list_for_rules(&self, account_ids: &[String]) -> Result<Vec<CashActivity>> {
        CashActivityService::list_without_payees(
            self,
            super::model::CashActivityFilter {
                account_ids: Some(account_ids.to_vec()),
                ..Default::default()
            },
        )
        .await
    }

    async fn resume_payees(&self, activity_ids: &[String]) -> Result<Vec<String>> {
        CashActivityService::resume_payees(self, activity_ids).await
    }

    async fn payee_accounts(&self, activity_ids: &[String]) -> Result<Vec<String>> {
        CashActivityService::payee_accounts(self, activity_ids).await
    }

    async fn payee_directory(&self) -> Result<PayeeDirectory> {
        CashActivityService::payee_directory(self).await
    }

    async fn payee_usage(&self, base: &str, timezone: &str) -> Result<Vec<PayeeUsage>> {
        CashActivityService::payee_usage(self, base, timezone).await
    }

    async fn set_payee(&self, activity_ids: &[String], payee_id: Option<String>) -> Result<()> {
        CashActivityService::set_payee(self, activity_ids, payee_id).await
    }

    async fn payee_suggestions(&self, base: &str, timezone: &str) -> Result<Vec<PayeeSuggestion>> {
        CashActivityService::payee_suggestions(self, base, timezone).await
    }

    async fn accept_payee_suggestions(
        &self,
        accepted: Vec<AcceptedPayeeSuggestion>,
    ) -> Result<Vec<AppliedPayeeSuggestion>> {
        CashActivityService::accept_payee_suggestions(self, accepted).await
    }

    async fn set_event_reviewed(
        &self,
        activity_id: &str,
        expected: Option<String>,
        event_id: Option<String>,
    ) -> Result<()> {
        CashActivityService::set_event_reviewed(self, activity_id, expected, event_id).await
    }

    async fn validate_splits(
        &self,
        activity_id: &str,
        splits: &[crate::activity_splits::NewActivitySplit],
    ) -> Result<()> {
        CashActivityService::validate_splits(self, activity_id, splits)
            .await
            .map(|_| ())
    }
    async fn replace_splits_reviewed(
        &self,
        expected: crate::activity_splits::SplitReviewState,
        splits: Vec<crate::activity_splits::NewActivitySplit>,
    ) -> Result<Vec<crate::activity_splits::ActivitySplit>> {
        CashActivityService::replace_splits_reviewed(self, expected, splits).await
    }

    async fn context(&self) -> Result<SpendingContext> {
        CashActivityService::context(self).await
    }
    async fn search(&self, req: CashActivitySearchRequest) -> Result<CashActivitySearchResponse> {
        // `None`: the agent surface reads rows, not a headline figure, so it has
        // no base currency to convert into and skips FX entirely — which also
        // makes the timezone moot, since nothing is dated for a rate lookup.
        CashActivityService::search(self, req, None, "").await
    }

    async fn get_by_activity_ids(&self, activity_ids: &[String]) -> Result<Vec<CashActivity>> {
        CashActivityService::get_by_activity_ids(self, activity_ids).await
    }

    async fn bulk_assign_categories(
        &self,
        items: &[BulkCategoryAssignment],
    ) -> Result<Vec<ActivityTaxonomyAssignment>> {
        CashActivityService::bulk_assign_categories(self, items).await
    }

    async fn spending_account_ids(&self) -> Result<Vec<String>> {
        CashActivityService::spending_account_ids(self).await
    }
}

/// Sets the payee of transactions by hand, or clears it by hand when none is
/// given, as the app's payee picker does. Setting one also lets the payee's
/// rules fill the rows' categories when `categorize` allows it; clearing
/// leaves the category as the user left it.
pub async fn set_activity_payees(
    cash: &dyn CashActivityServiceTrait,
    rules: &dyn crate::categorization_rules::CategorizationRulesServiceTrait,
    activity_ids: &[String],
    payee_id: Option<String>,
    categorize: bool,
) -> Result<()> {
    let categorize = payee_id.is_some() && categorize;
    cash.set_payee(activity_ids, payee_id).await?;
    if categorize {
        rules.categorize_by_payee(activity_ids).await;
    }
    Ok(())
}
