use std::sync::Arc;

use anyhow::Result;

use super::{
    brands, validate_payee_name, NewPayee, PayeeListItem, PayeeRepositoryTrait, PayeeSummary,
    UpdatePayee,
};
use crate::error::SpendingError;

/// The payee catalog. Which payee a transaction has is set through
/// `CashActivityService`, which checks the Spending scope.
pub struct PayeeService {
    repo: Arc<dyn PayeeRepositoryTrait>,
}

impl PayeeService {
    pub fn new(repo: Arc<dyn PayeeRepositoryTrait>) -> Self {
        Self { repo }
    }

    /// The payees shown, by name.
    pub async fn list(&self) -> Result<Vec<PayeeListItem>> {
        let directory = self.repo.directory().await?;
        let mut merged_ids = directory.merged_ids();
        let mut payees: Vec<PayeeListItem> = directory
            .shown()
            .map(|payee| PayeeListItem {
                payee: payee.into(),
                merged_ids: merged_ids.remove(payee.id.as_str()).unwrap_or_default(),
            })
            .collect();
        payees.sort_by(|a, b| {
            let key =
                |item: &PayeeListItem| (item.payee.name.to_lowercase(), item.payee.id.clone());
            key(a).cmp(&key(b))
        });
        Ok(payees)
    }

    /// Returns the payee that already has this name, else creates it.
    pub async fn find_or_create(&self, mut new_payee: NewPayee) -> Result<PayeeSummary> {
        new_payee.name = validate_payee_name(&new_payee.name)?;
        Ok((&self.repo.find_or_create(new_payee).await?).into())
    }

    pub async fn update(&self, id: &str, mut patch: UpdatePayee) -> Result<PayeeSummary> {
        if let Some(name) = patch.name.as_mut() {
            *name = validate_payee_name(name)?;
        }
        if let Some(Some(key)) = &patch.brand_key {
            if brands::find(key).is_none() {
                return Err(SpendingError::NotFound {
                    entity: "Brand",
                    id: key.clone(),
                }
                .into());
            }
        }
        Ok((&self.repo.update(id, patch).await?).into())
    }

    /// Groups of payees that look like one, as
    /// [`super::PayeeDirectory::lookalikes`] finds them.
    pub async fn lookalikes(&self) -> Result<Vec<Vec<String>>> {
        Ok(self.repo.directory().await?.lookalikes())
    }

    pub async fn merge(&self, source_id: &str, target_id: &str) -> Result<()> {
        self.repo.merge(source_id, target_id).await
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.repo.delete(id).await
    }
}
