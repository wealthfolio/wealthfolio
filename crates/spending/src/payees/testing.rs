//! An in-memory payee store for service tests. It applies the same checks as
//! the storage crate, without its transactions.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use chrono::Utc;

use super::*;

#[derive(Default)]
pub(crate) struct MemoryPayees {
    pub payees: Mutex<Vec<Payee>>,
    pub merges: Mutex<Vec<PayeeMerge>>,
    pub links: Mutex<HashMap<String, ActivityPayee>>,
    /// Each activity's description, else its note, as the history reads them
    /// from the activities.
    pub texts: Mutex<HashMap<String, String>>,
    pub fail_reads: AtomicBool,
    pub fail_writes: AtomicBool,
    pub writes: AtomicUsize,
    /// How many times the payee links were read.
    pub link_reads: AtomicUsize,
}

impl MemoryPayees {
    pub fn add_payee(&self, id: &str) {
        self.payees.lock().unwrap().push(Payee {
            id: id.into(),
            name: id.into(),
            normalized_name: normalize_payee_name(id),
            brand_key: None,
            icon: None,
            color: None,
            created_at: Default::default(),
            updated_at: Default::default(),
        });
    }

    pub fn set_link(&self, activity: &str, payee: Option<&str>, name: Option<&str>, source: &str) {
        self.links.lock().unwrap().insert(
            activity.into(),
            ActivityPayee {
                activity_id: activity.into(),
                payee_id: payee.map(str::to_string),
                imported_name: name.map(str::to_string),
                source: source.into(),
                subscription_id: None,
            },
        );
    }

    /// The stored payee and source of an activity's row.
    pub fn link(&self, activity: &str) -> Option<(Option<String>, String)> {
        let links = self.links.lock().unwrap();
        let link = links.get(activity)?;
        Some((link.payee_id.clone(), link.source.clone()))
    }

    fn snapshot(&self) -> PayeeDirectory {
        PayeeDirectory::new(
            self.payees.lock().unwrap().clone(),
            &self.merges.lock().unwrap(),
        )
    }

    fn check(&self, fails: &AtomicBool) -> Result<()> {
        if fails.load(Ordering::SeqCst) {
            return Err(anyhow!("payees unavailable"));
        }
        Ok(())
    }
}

#[async_trait]
impl PayeeRepositoryTrait for MemoryPayees {
    async fn directory(&self) -> Result<PayeeDirectory> {
        self.check(&self.fail_reads)?;
        Ok(self.snapshot())
    }

    async fn find_or_create(&self, new_payee: NewPayee) -> Result<Payee> {
        if let Some(existing) = self.snapshot().find_by_name(&new_payee.name) {
            return Ok(existing.clone());
        }
        // The ID is the name, so tests can name a created payee.
        self.add_payee(&new_payee.name);
        Ok(self.payees.lock().unwrap().last().unwrap().clone())
    }

    async fn update(&self, _: &str, _: UpdatePayee) -> Result<Payee> {
        unimplemented!()
    }
    async fn merge(&self, _: &str, _: &str) -> Result<()> {
        unimplemented!()
    }
    async fn delete(&self, id: &str) -> Result<()> {
        self.check(&self.fail_writes)?;
        let group: Vec<String> = self
            .snapshot()
            .group(id)
            .into_iter()
            .map(str::to_string)
            .collect();
        self.payees
            .lock()
            .unwrap()
            .retain(|payee| payee.id != id && !group.contains(&payee.id));
        Ok(())
    }

    async fn delete_if_unused(&self, id: &str) -> Result<bool> {
        self.check(&self.fail_writes)?;
        let merged = self
            .merges
            .lock()
            .unwrap()
            .iter()
            .any(|merge| merge.source_id == id || merge.target_id == id);
        let linked = self
            .links
            .lock()
            .unwrap()
            .values()
            .any(|link| link.payee_id.as_deref() == Some(id));
        let mut payees = self.payees.lock().unwrap();
        if merged || linked || !payees.iter().any(|payee| payee.id == id) {
            return Ok(false);
        }
        payees.retain(|payee| payee.id != id);
        Ok(true)
    }

    async fn links_for_activities(&self, ids: &[String]) -> Result<HashMap<String, ActivityPayee>> {
        self.check(&self.fail_reads)?;
        self.link_reads.fetch_add(1, Ordering::SeqCst);
        let ids: HashSet<&String> = ids.iter().collect();
        let links = self.links.lock().unwrap();
        Ok(links
            .iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(id, link)| (id.clone(), link.clone()))
            .collect())
    }

    async fn set_manual(&self, _: &[String], _: Option<String>) -> Result<()> {
        unimplemented!()
    }
    async fn set_manual_if_unresolved(
        &self,
        activity_ids: &[String],
        payee_id: String,
    ) -> Result<Vec<String>> {
        self.check(&self.fail_writes)?;
        let directory = self.snapshot();
        let mut set = Vec::new();
        for activity_id in activity_ids {
            let current = self.links.lock().unwrap().get(activity_id).cloned();
            if !accepts_automatic_payee(current.as_ref(), &directory, false) {
                continue;
            }
            let name = current.and_then(|link| link.imported_name);
            self.set_link(
                activity_id,
                Some(&payee_id),
                name.as_deref(),
                PAYEE_SOURCE_MANUAL,
            );
            set.push(activity_id.clone());
        }
        Ok(set)
    }
    async fn resume_automatic(&self, activity_ids: &[String]) -> Result<()> {
        self.check(&self.fail_writes)?;
        let mut links = self.links.lock().unwrap();
        for activity_id in activity_ids {
            let Some(link) = links.get_mut(activity_id) else {
                continue;
            };
            // As in SQLite, a row that holds a recurring payment stays.
            if link.imported_name.is_some() || link.subscription_id.is_some() {
                link.payee_id = None;
                link.source = PAYEE_SOURCE_IMPORT.into();
            } else {
                links.remove(activity_id);
            }
        }
        Ok(())
    }

    async fn restore_cleared(&self, cleared: Vec<ClearedPayee>) -> Result<usize> {
        self.check(&self.fail_writes)?;
        let mut links = self.links.lock().unwrap();
        let mut restored = 0;
        for ClearedPayee { activity_id, link } in cleared {
            let Some(existing) = links.get_mut(&activity_id) else {
                continue;
            };
            if existing.source != PAYEE_SOURCE_MANUAL || existing.payee_id.is_some() {
                continue;
            }
            match link {
                Some(link) if link.payee_id.is_none() && link.source == PAYEE_SOURCE_MANUAL => {
                    continue
                }
                Some(link) => {
                    existing.payee_id = link.payee_id;
                    existing.source = link.source;
                }
                None if existing.imported_name.is_some() || existing.subscription_id.is_some() => {
                    existing.source = PAYEE_SOURCE_IMPORT.into();
                }
                None => {
                    links.remove(&activity_id);
                }
            }
            restored += 1;
        }
        Ok(restored)
    }

    async fn clear_rule_payees(&self, activity_ids: &[String]) -> Result<usize> {
        let by_rule: Vec<String> = {
            let links = self.links.lock().unwrap();
            activity_ids
                .iter()
                .filter(|id| {
                    links.get(*id).is_some_and(|link| {
                        link.source == PAYEE_SOURCE_RULE && link.payee_id.is_some()
                    })
                })
                .cloned()
                .collect()
        };
        self.resume_automatic(&by_rule).await?;
        self.writes.fetch_add(by_rule.len(), Ordering::SeqCst);
        Ok(by_rule.len())
    }

    async fn history(&self) -> Result<Vec<PayeeHistoryLink>> {
        self.check(&self.fail_reads)?;
        let links = self.links.lock().unwrap();
        let texts = self.texts.lock().unwrap();
        Ok(links
            .values()
            .filter(|link| link.source != PAYEE_SOURCE_RULE)
            .filter(|link| link.payee_id.is_some() || link.source == PAYEE_SOURCE_MANUAL)
            .filter_map(|link| {
                let text = bank_text(
                    link.imported_name.as_deref(),
                    texts.get(&link.activity_id).map(String::as_str),
                    None,
                )?;
                Some(PayeeHistoryLink {
                    text: text.to_string(),
                    imported: bank_text(link.imported_name.as_deref(), None, None).is_some(),
                    payee_id: link.payee_id.clone(),
                    by_hand: link.source == PAYEE_SOURCE_MANUAL,
                    updated_at: Utc::now(),
                })
            })
            .collect())
    }

    async fn assign_automatic(
        &self,
        assignments: Vec<AutomaticPayeeAssignment>,
        overwrite: bool,
    ) -> Result<usize> {
        self.check(&self.fail_writes)?;
        let mut changed = 0;
        for AutomaticPayeeAssignment { activity_id, payee } in assignments {
            let directory = self.snapshot();
            let current = self.links.lock().unwrap().get(&activity_id).cloned();
            if !accepts_automatic_payee(current.as_ref(), &directory, overwrite) {
                continue;
            }
            let source = payee.source();
            let payee_id = match payee {
                AutomaticPayee::Rule(id) | AutomaticPayee::History(id) => {
                    directory.canonical_id(&id).map(str::to_string)
                }
                AutomaticPayee::Named(name) => {
                    let new_payee = NewPayee {
                        name,
                        ..NewPayee::default()
                    };
                    Some(self.find_or_create(new_payee).await?.id)
                }
            };
            let shown = current.as_ref().and_then(|link| directory.payee_of(link));
            if payee_id.is_none() || shown.map(|payee| &payee.id) == payee_id.as_ref() {
                continue;
            }
            let name = current.and_then(|link| link.imported_name);
            self.set_link(&activity_id, payee_id.as_deref(), name.as_deref(), source);
            self.writes.fetch_add(1, Ordering::SeqCst);
            changed += 1;
        }
        Ok(changed)
    }
}
