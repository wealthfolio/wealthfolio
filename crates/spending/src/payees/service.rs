use std::sync::Arc;

use anyhow::Result;

use super::{
    brands, validate_payee_name, NewPayee, Payee, PayeeDirectory, PayeeRepositoryTrait, UpdatePayee,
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

    pub async fn directory(&self) -> Result<PayeeDirectory> {
        self.repo.directory().await
    }

    pub async fn find_or_create(&self, mut new_payee: NewPayee) -> Result<Payee> {
        new_payee.name = validate_payee_name(&new_payee.name)?;
        self.repo.find_or_create(new_payee).await
    }

    pub async fn update(&self, id: &str, mut patch: UpdatePayee) -> Result<Payee> {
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
        self.repo.update(id, patch).await
    }

    pub async fn merge(&self, source_id: &str, target_id: &str) -> Result<()> {
        self.repo.merge(source_id, target_id).await
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.repo.delete(id).await
    }
}
