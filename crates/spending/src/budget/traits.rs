use anyhow::Result;
use async_trait::async_trait;

use super::model::{
    BudgetGroup, BudgetGroupAssignment, BudgetRolloverSetting, BudgetTarget, NewBudgetGroup,
    NewBudgetGroupAssignment, NewBudgetRolloverSetting, NewBudgetTarget, UpdateBudgetGroup,
};

#[async_trait]
pub trait BudgetRepositoryTrait: Send + Sync {
    async fn apply_reviewed(
        &self,
        expected: super::model::BudgetSnapshotState,
        operation: super::model::BudgetOperation,
    ) -> Result<()>;
    async fn list_groups(&self) -> Result<Vec<BudgetGroup>>;
    async fn create_group(&self, new_group: NewBudgetGroup) -> Result<BudgetGroup>;
    async fn update_group(&self, id: &str, patch: UpdateBudgetGroup) -> Result<BudgetGroup>;
    async fn delete_group(&self, id: &str) -> Result<()>;
    async fn delete_group_and_reassign(&self, id: &str, reassign_to_group_id: &str) -> Result<()>;
    async fn upsert_system_groups(&self, groups: Vec<NewBudgetGroup>) -> Result<Vec<BudgetGroup>>;

    async fn reset_groups(&self) -> Result<()>;

    async fn list_group_assignments(&self) -> Result<Vec<BudgetGroupAssignment>>;
    async fn upsert_group_assignment(
        &self,
        assignment: NewBudgetGroupAssignment,
    ) -> Result<BudgetGroupAssignment>;
    async fn upsert_group_assignments(
        &self,
        assignments: Vec<NewBudgetGroupAssignment>,
    ) -> Result<Vec<BudgetGroupAssignment>>;
    async fn upsert_system_group_assignments(
        &self,
        assignments: Vec<NewBudgetGroupAssignment>,
    ) -> Result<Vec<BudgetGroupAssignment>>;

    async fn list_targets(&self) -> Result<Vec<BudgetTarget>>;
    async fn upsert_target(&self, target: NewBudgetTarget) -> Result<BudgetTarget>;
    /// `upsert_target` for many rows in one transaction.
    async fn upsert_targets(&self, targets: Vec<NewBudgetTarget>) -> Result<Vec<BudgetTarget>>;
    /// `upsert_targets`, first creating each of `system_groups` that doesn't
    /// exist yet (an existing group is left as it is), and returns every target
    /// of `period_key` as stored afterwards. A store with transactions does all
    /// of it in one, so a rejected batch creates no group and a committed one
    /// always returns its result.
    async fn set_period_targets(
        &self,
        period_key: &str,
        system_groups: Vec<NewBudgetGroup>,
        targets: Vec<NewBudgetTarget>,
    ) -> Result<Vec<BudgetTarget>> {
        self.upsert_system_groups(system_groups).await?;
        self.upsert_targets(targets).await?;
        Ok(self
            .list_targets()
            .await?
            .into_iter()
            .filter(|t| t.period_key == period_key)
            .collect())
    }
    async fn delete_target(&self, id: &str) -> Result<()>;
    /// Deletes all `ids` of `period_key` in one transaction. Fails, deleting
    /// nothing, when an id is missing or belongs to another period.
    async fn delete_targets(&self, period_key: &str, ids: Vec<String>) -> Result<()>;

    async fn list_rollover_settings(&self) -> Result<Vec<BudgetRolloverSetting>>;
    async fn upsert_rollover_setting(
        &self,
        setting: NewBudgetRolloverSetting,
    ) -> Result<BudgetRolloverSetting>;
    async fn delete_rollover_setting(&self, id: &str) -> Result<()>;
    async fn disable_category_rollovers(
        &self,
        taxonomy_id: &str,
        category_ids: &[String],
    ) -> Result<Vec<BudgetRolloverSetting>>;

    async fn copy_period_targets(
        &self,
        source_period_key: &str,
        target_period_key: &str,
        overwrite: bool,
    ) -> Result<Vec<BudgetTarget>>;
}

/// Service surface consumed directly by agent tools, shared by both hosts.
#[async_trait]
pub trait BudgetServiceTrait: Send + Sync {
    async fn prepare_change(
        &self,
        operation: super::model::BudgetOperation,
        period_key: Option<String>,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetReview>;
    async fn commit_change(
        &self,
        review: super::model::BudgetReview,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetSnapshot>;

    async fn get_readonly(
        &self,
        period_key: Option<String>,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetSnapshot>;
}

#[async_trait]
impl BudgetServiceTrait for super::service::BudgetService {
    async fn prepare_change(
        &self,
        operation: super::model::BudgetOperation,
        period_key: Option<String>,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetReview> {
        super::service::BudgetService::prepare_change(
            self, operation, period_key, currency, timezone,
        )
        .await
    }
    async fn commit_change(
        &self,
        review: super::model::BudgetReview,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetSnapshot> {
        super::service::BudgetService::commit_change(self, review, currency, timezone).await
    }

    async fn get_readonly(
        &self,
        period_key: Option<String>,
        currency: &str,
        timezone: &str,
    ) -> Result<super::model::BudgetSnapshot> {
        super::service::BudgetService::get_readonly(self, period_key, currency, timezone).await
    }
}
