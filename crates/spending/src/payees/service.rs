use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::Result;

use super::{
    brands, validate_payee_name, NewPayee, PayeeHistory, PayeeListItem, PayeeMatching,
    PayeeRepositoryTrait, PayeeSummary, UpdatePayee,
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

    /// The bank texts that find the payee a stored reference stands for, as
    /// [`PayeeMatching`] reads them.
    pub async fn matching(&self, id: &str) -> Result<PayeeMatching> {
        let directory = self.repo.directory().await?;
        let Some(payee_id) = directory.canonical_id(id) else {
            return Err(SpendingError::NotFound {
                entity: "Payee",
                id: id.to_string(),
            }
            .into());
        };
        let links = self.repo.history().await?;
        let history = PayeeHistory::new(&links, &directory);
        Ok(PayeeMatching::new(payee_id, &links, &directory, &history))
    }

    /// [`Self::matching`] for several payees, read from one history, by the
    /// ID asked for. A payee this device does not have is left out.
    pub async fn matching_many(&self, ids: &[String]) -> Result<HashMap<String, PayeeMatching>> {
        let directory = self.repo.directory().await?;
        let links = self.repo.history().await?;
        let history = PayeeHistory::new(&links, &directory);
        // Each payee once, however often it is asked for.
        let ids: HashSet<&String> = ids.iter().collect();
        Ok(ids
            .into_iter()
            .filter_map(|id| {
                let payee_id = directory.canonical_id(id)?;
                let matching = PayeeMatching::new(payee_id, &links, &directory, &history);
                Some((id.clone(), matching))
            })
            .collect())
    }

    pub async fn merge(&self, source_id: &str, target_id: &str) -> Result<()> {
        self.repo.merge(source_id, target_id).await
    }

    pub async fn delete(&self, id: &str) -> Result<()> {
        self.repo.delete(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payees::testing::MemoryPayees;
    use crate::payees::{PayeeBankText, PayeeMerge, PAYEE_SOURCE_MANUAL};

    #[tokio::test]
    async fn matching_reads_a_merged_payee_as_the_one_shown_and_refuses_an_unknown_one() {
        let repo = Arc::new(MemoryPayees::default());
        for id in ["shop", "old-shop"] {
            repo.add_payee(id);
        }
        repo.merges.lock().unwrap().push(PayeeMerge {
            source_id: "old-shop".into(),
            target_id: "shop".into(),
        });
        for (activity, payee) in [("a1", "shop"), ("a2", "old-shop")] {
            repo.set_link(activity, Some(payee), None, PAYEE_SOURCE_MANUAL);
            repo.texts
                .lock()
                .unwrap()
                .insert(activity.into(), "CORNER SHOP".into());
        }
        let service = PayeeService::new(repo);

        let matching = service.matching("old-shop").await.unwrap();
        assert_eq!(
            matching.texts,
            [PayeeBankText {
                text: "CORNER SHOP".into(),
                transaction_count: 2,
            }]
        );
        assert!(service.matching("gone").await.is_err());

        let ids = [
            "old-shop".to_string(),
            "shop".to_string(),
            "gone".to_string(),
        ];
        let many = service.matching_many(&ids).await.unwrap();
        assert_eq!(many.len(), 2);
        assert_eq!(many["old-shop"], matching);
        assert_eq!(many["shop"], matching);
    }
}
