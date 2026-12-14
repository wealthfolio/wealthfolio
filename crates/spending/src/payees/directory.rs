use std::collections::HashMap;

use super::{normalize_payee_name, ActivityPayee, Payee, PayeeMerge};

/// The payees of this device with their merges resolved.
#[derive(Debug, Clone, Default)]
pub struct PayeeDirectory {
    payees: HashMap<String, Payee>,
    /// Payee to the payee it is shown as, for every payee on this device.
    canonical: HashMap<String, String>,
    /// Normalized name to the payees that have it, merged ones included.
    by_name: HashMap<String, Vec<String>>,
}

impl PayeeDirectory {
    /// A merge whose source or target is not on this device is ignored, so a
    /// source whose target was deleted elsewhere stands alone again. A cycle,
    /// which opposite merges on two devices make, is its smallest ID.
    pub fn new(payees: Vec<Payee>, merges: &[PayeeMerge]) -> Self {
        let payees: HashMap<String, Payee> = payees
            .into_iter()
            .map(|payee| (payee.id.clone(), payee))
            .collect();
        let redirects: HashMap<&str, &str> = merges
            .iter()
            .filter(|merge| {
                payees.contains_key(&merge.source_id) && payees.contains_key(&merge.target_id)
            })
            .map(|merge| (merge.source_id.as_str(), merge.target_id.as_str()))
            .collect();
        let canonical = payees
            .keys()
            .map(|id| (id.clone(), follow(id, &redirects).to_string()))
            .collect();
        let mut by_name: HashMap<String, Vec<String>> = HashMap::new();
        for payee in payees.values() {
            by_name
                .entry(payee.normalized_name.clone())
                .or_default()
                .push(payee.id.clone());
        }
        Self {
            payees,
            canonical,
            by_name,
        }
    }

    /// The ID of the payee a stored reference stands for, or none when this
    /// device does not have the payee.
    pub fn canonical_id(&self, id: &str) -> Option<&str> {
        self.canonical.get(id).map(String::as_str)
    }

    /// The payee a stored reference stands for.
    pub fn get(&self, id: &str) -> Option<&Payee> {
        self.payees.get(self.canonical_id(id)?)
    }

    /// The payee a transaction shows.
    pub fn payee_of(&self, link: &ActivityPayee) -> Option<&Payee> {
        self.get(link.payee_id.as_deref()?)
    }

    /// Payees that are shown: those not merged into another.
    pub fn shown(&self) -> impl Iterator<Item = &Payee> {
        self.payees
            .values()
            .filter(|payee| self.canonical_id(&payee.id) == Some(payee.id.as_str()))
    }

    /// The shown payee and every payee merged into it, by any path.
    pub fn group(&self, canonical_id: &str) -> Vec<&str> {
        let mut ids: Vec<&str> = self
            .canonical
            .iter()
            .filter(|(_, canonical)| *canonical == canonical_id)
            .map(|(id, _)| id.as_str())
            .collect();
        ids.sort_unstable();
        ids
    }

    /// The payees merged into each shown one, by any path.
    pub fn merged_ids(&self) -> HashMap<&str, Vec<String>> {
        let mut merged: HashMap<&str, Vec<String>> = HashMap::new();
        for (id, canonical) in &self.canonical {
            if id != canonical {
                merged.entry(canonical).or_default().push(id.clone());
            }
        }
        for ids in merged.values_mut() {
            ids.sort_unstable();
        }
        merged
    }

    /// The shown payee for a name, the smallest ID when several match. A
    /// merged payee's name finds the payee it was merged into, unless a shown
    /// payee has the name itself, as after a rename to it.
    pub fn find_by_name(&self, name: &str) -> Option<&Payee> {
        let normalized = normalize_payee_name(name);
        if normalized.is_empty() {
            return None;
        }
        self.by_name
            .get(&normalized)?
            .iter()
            .filter_map(|id| Some((self.get(id)?, id)))
            .min_by_key(|(shown, named)| (&shown.id != *named, &shown.id))
            .map(|(shown, _)| shown)
    }

    /// Groups of shown payees that look like one: joined by a brand or a
    /// name they share, as two devices can each create one, also through
    /// another payee of the group or one merged into it. Each group and the
    /// list are by ID.
    pub fn lookalikes(&self) -> Vec<Vec<String>> {
        let mut shown: Vec<&Payee> = self.shown().collect();
        shown.sort_by(|a, b| a.id.cmp(&b.id));
        // Each payee's group, as the first payee of it, joined by shared keys.
        let mut leader: Vec<usize> = (0..shown.len()).collect();
        fn root(leader: &mut [usize], mut at: usize) -> usize {
            while leader[at] != at {
                leader[at] = leader[leader[at]];
                at = leader[at];
            }
            at
        }
        let index: HashMap<&str, usize> = shown
            .iter()
            .enumerate()
            .map(|(at, payee)| (payee.id.as_str(), at))
            .collect();
        // A merged payee's brand and name stand for the payee it joined.
        let mut named: Vec<(usize, &Payee)> = self
            .payees
            .values()
            .filter_map(|payee| Some((*index.get(self.canonical_id(&payee.id)?)?, payee)))
            .collect();
        named.sort_by(|a, b| a.1.id.cmp(&b.1.id));
        let mut first_with: HashMap<(bool, &str), usize> = HashMap::new();
        for (at, payee) in named {
            let name = Some((false, payee.normalized_name.as_str()));
            let brand = payee.brand_key.as_deref().map(|key| (true, key));
            for key in [name, brand].into_iter().flatten() {
                let other = *first_with.entry(key).or_insert(at);
                let (a, b) = (root(&mut leader, at), root(&mut leader, other));
                leader[a.max(b)] = a.min(b);
            }
        }
        let mut groups: Vec<Vec<String>> = vec![Vec::new(); shown.len()];
        for (at, payee) in shown.iter().enumerate() {
            groups[root(&mut leader, at)].push(payee.id.clone());
        }
        groups.retain(|group| group.len() > 1);
        groups
    }
}

fn follow<'a>(start: &'a str, redirects: &HashMap<&'a str, &'a str>) -> &'a str {
    let mut path = vec![start];
    let mut current = start;
    while let Some(&next) = redirects.get(current) {
        if let Some(position) = path.iter().position(|id| *id == next) {
            return path[position..].iter().copied().min().unwrap_or(next);
        }
        path.push(next);
        current = next;
    }
    current
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payee(id: &str, name: &str) -> Payee {
        Payee {
            id: id.into(),
            name: name.into(),
            normalized_name: normalize_payee_name(name),
            brand_key: None,
            icon: None,
            color: None,
            created_at: Default::default(),
            updated_at: Default::default(),
        }
    }

    fn directory(ids: &[&str], merges: &[(&str, &str)]) -> PayeeDirectory {
        let merges: Vec<PayeeMerge> = merges
            .iter()
            .map(|(source, target)| PayeeMerge {
                source_id: source.to_string(),
                target_id: target.to_string(),
            })
            .collect();
        PayeeDirectory::new(ids.iter().map(|id| payee(id, id)).collect(), &merges)
    }

    #[test]
    fn merges_are_followed_to_the_end_and_merged_payees_are_hidden() {
        let payees = directory(&["a", "b", "c"], &[("a", "b"), ("b", "c")]);
        assert_eq!(payees.canonical_id("a"), Some("c"));
        assert_eq!(payees.get("a").unwrap().id, "c");
        assert_eq!(payees.group("c"), ["a", "b", "c"]);
        assert_eq!(payees.merged_ids()["c"], ["a", "b"]);
        let shown: Vec<_> = payees.shown().map(|payee| payee.id.as_str()).collect();
        assert_eq!(shown, ["c"]);
    }

    #[test]
    fn a_missing_payee_is_no_payee_and_undoes_merges_through_it() {
        let payees = directory(&["a", "c"], &[("a", "b"), ("b", "c"), ("missing", "c")]);
        assert_eq!(payees.canonical_id("b"), None);
        assert!(payees.get("b").is_none());
        assert_eq!(payees.canonical_id("a"), Some("a"), "a stands alone again");
        assert_eq!(payees.group("c"), ["c"]);
        assert!(payees.merged_ids().is_empty());
    }

    #[test]
    fn a_cycle_and_what_leads_into_it_is_its_smallest_id() {
        let payees = directory(
            &["a", "b", "c", "0-tail"],
            &[("a", "b"), ("b", "c"), ("c", "b"), ("0-tail", "a")],
        );
        for id in ["a", "b", "c", "0-tail"] {
            assert_eq!(payees.canonical_id(id), Some("b"), "{id}");
        }
        assert_eq!(
            directory(&["a"], &[("a", "a")]).canonical_id("a"),
            Some("a")
        );
    }

    #[test]
    fn a_name_finds_the_smallest_shown_payee_through_merges() {
        let merges = [PayeeMerge {
            source_id: "p1".into(),
            target_id: "p9".into(),
        }];
        let payees = PayeeDirectory::new(
            vec![
                payee("p1", "AMZN"),
                payee("p9", "Amazon"),
                payee("p3", "amzn"),
                payee("p5", "Other"),
            ],
            &merges,
        );
        assert_eq!(payees.find_by_name(" Amzn ").unwrap().id, "p3");
        assert_eq!(payees.find_by_name("amazon").unwrap().id, "p9");
        assert!(payees.find_by_name("  ").is_none());

        let merged_only =
            PayeeDirectory::new(vec![payee("p1", "AMZN"), payee("p9", "Amazon")], &merges);
        assert_eq!(merged_only.find_by_name("AMZN").unwrap().id, "p9");
    }

    /// A payee renamed to the name of one merged away is found by that name,
    /// whatever the order of their IDs.
    #[test]
    fn a_name_finds_the_shown_payee_that_has_it_before_a_merged_one() {
        let merges = [PayeeMerge {
            source_id: "p1".into(),
            target_id: "p0".into(),
        }];
        let payees = PayeeDirectory::new(
            vec![
                payee("p0", "Amazon"),
                payee("p1", "AMZN"),
                payee("p3", "amzn"),
            ],
            &merges,
        );
        assert_eq!(payees.find_by_name("AMZN").unwrap().id, "p3");
        assert_eq!(payees.find_by_name("Amazon").unwrap().id, "p0");
    }

    #[test]
    fn payees_that_share_a_brand_or_a_name_are_grouped() {
        let branded = |id: &str, name: &str, brand: Option<&str>| Payee {
            brand_key: brand.map(str::to_string),
            ..payee(id, name)
        };
        let payees = PayeeDirectory::new(
            vec![
                branded("a", "Netflix", Some("netflix")),
                branded("b", "Netflix Intl", Some("netflix")),
                // Through b's name.
                branded("c", "NETFLIX  intl", None),
                branded("d", "Corner Cafe", None),
                branded("e", "Other", Some("ikea")),
                branded("f", "corner cafe", None),
            ],
            &[],
        );
        assert_eq!(payees.lookalikes(), [vec!["a", "b", "c"], vec!["d", "f"]]);

        // Once b joins a, c still looks like a through b's name.
        let merged_b = PayeeDirectory::new(
            vec![
                branded("a", "Netflix", Some("netflix")),
                branded("b", "Netflix Intl", Some("netflix")),
                branded("c", "NETFLIX  intl", None),
            ],
            &[PayeeMerge {
                source_id: "b".into(),
                target_id: "a".into(),
            }],
        );
        assert_eq!(merged_b.lookalikes(), [vec!["a", "c"]]);

        let merged = PayeeDirectory::new(
            vec![payee("a", "One"), payee("b", "One")],
            &[PayeeMerge {
                source_id: "a".into(),
                target_id: "b".into(),
            }],
        );
        assert!(merged.lookalikes().is_empty());
    }
}
