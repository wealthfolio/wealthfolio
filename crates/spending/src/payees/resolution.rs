//! How a payee is found for a transaction without the user: from a rule, from
//! what its imported name was resolved to before, or from the name itself.

use std::cmp::Reverse;
use std::collections::HashMap;

use chrono::{DateTime, Utc};

use super::{
    normalize_payee_name, ActivityPayee, PayeeDirectory, PAYEE_SOURCE_IMPORT, PAYEE_SOURCE_MANUAL,
    PAYEE_SOURCE_RULE,
};

/// Hand-set links decide a name only when at least this many agree and they
/// are more than half of the hand-set links for the name.
const MIN_AGREEING_BY_HAND: usize = 2;

/// A payee an imported name was resolved to, by hand or by the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeHistoryLink {
    pub imported_name: String,
    pub payee_id: String,
    pub by_hand: bool,
    pub updated_at: DateTime<Utc>,
}

/// The payee each imported name resolves to, decided once before a pass
/// writes anything, so the result does not depend on the order of the rows.
#[derive(Debug, Clone, Default)]
pub struct PayeeHistory {
    payee_by_name: HashMap<String, String>,
}

#[derive(Default)]
struct Votes {
    total: usize,
    by_hand: usize,
    newest: Option<DateTime<Utc>>,
}

impl PayeeHistory {
    /// Links of merged payees vote for the payee shown; links of payees this
    /// device does not have do not vote.
    ///
    /// Links the app made are its own earlier results, so they must not
    /// outvote corrections that agree. They still vote otherwise: they keep a
    /// renamed payee attached to its imported name, and one hand-set link must
    /// not decide a name such as `PAYPAL *`, which belongs to a different
    /// payee each time.
    pub fn new(links: &[PayeeHistoryLink], directory: &PayeeDirectory) -> Self {
        let mut votes: HashMap<String, HashMap<&str, Votes>> = HashMap::new();
        for link in links {
            let name = normalize_payee_name(&link.imported_name);
            let Some(payee_id) = directory.canonical_id(&link.payee_id) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let votes = votes.entry(name).or_default().entry(payee_id).or_default();
            votes.total += 1;
            votes.by_hand += usize::from(link.by_hand);
            votes.newest = votes.newest.max(Some(link.updated_at));
        }
        Self {
            payee_by_name: votes
                .into_iter()
                .filter_map(|(name, payees)| Some((name, decide(&payees)?.to_string())))
                .collect(),
        }
    }

    pub fn payee_for(&self, imported_name: &str) -> Option<&str> {
        self.payee_by_name
            .get(&normalize_payee_name(imported_name))
            .map(String::as_str)
    }
}

fn decide<'a>(payees: &HashMap<&'a str, Votes>) -> Option<&'a str> {
    let by_hand: usize = payees.values().map(|votes| votes.by_hand).sum();
    payees
        .iter()
        .find(|(_, votes)| votes.by_hand >= MIN_AGREEING_BY_HAND && votes.by_hand * 2 > by_hand)
        .or_else(|| {
            payees
                .iter()
                .max_by_key(|(id, votes)| (votes.total, votes.newest, Reverse(**id)))
        })
        .map(|(id, _)| *id)
}

/// The payee an automatic pass found for a transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutomaticPayee {
    /// The payee a rule sets.
    Rule(String),
    /// The payee the imported name was resolved to before.
    History(String),
    /// The shown payee with the imported name, created when there is none.
    Named(String),
}

impl AutomaticPayee {
    /// The payee for a row: a rule first, then its imported name.
    pub fn find(
        rule_payee: Option<&str>,
        imported_name: Option<&str>,
        history: &PayeeHistory,
    ) -> Option<Self> {
        if let Some(payee_id) = rule_payee {
            return Some(Self::Rule(payee_id.to_string()));
        }
        let name = imported_name.filter(|name| !name.trim().is_empty())?;
        Some(match history.payee_for(name) {
            Some(payee_id) => Self::History(payee_id.to_string()),
            None => Self::Named(name.to_string()),
        })
    }

    pub fn source(&self) -> &'static str {
        match self {
            Self::Rule(_) => PAYEE_SOURCE_RULE,
            Self::History(_) | Self::Named(_) => PAYEE_SOURCE_IMPORT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomaticPayeeAssignment {
    pub activity_id: String,
    pub payee: AutomaticPayee,
}

/// Whether an automatic pass may set the payee of a row. One without a payee
/// that the user did not clear is unresolved and may be set in any mode. A
/// payee set by a rule or an import may change only when a run overwrites.
/// What the user chose or cleared never changes, and neither does a row whose
/// payee this device does not have, so a deleted payee stays deleted.
pub fn accepts_automatic_payee(
    link: Option<&ActivityPayee>,
    directory: &PayeeDirectory,
    overwrite: bool,
) -> bool {
    let Some(link) = link else {
        return true;
    };
    if link.source == PAYEE_SOURCE_MANUAL {
        return false;
    }
    match link.payee_id.as_deref() {
        None => overwrite || link.source == PAYEE_SOURCE_IMPORT,
        Some(id) => overwrite && directory.canonical_id(id).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payees::{Payee, PayeeMerge};
    use chrono::TimeZone;

    fn directory(ids: &[&str], merges: &[(&str, &str)]) -> PayeeDirectory {
        let payees = ids
            .iter()
            .map(|id| Payee {
                id: id.to_string(),
                name: id.to_string(),
                normalized_name: id.to_string(),
                brand_key: None,
                icon: None,
                color: None,
                created_at: Default::default(),
                updated_at: Default::default(),
            })
            .collect();
        let merges: Vec<PayeeMerge> = merges
            .iter()
            .map(|(source, target)| PayeeMerge {
                source_id: source.to_string(),
                target_id: target.to_string(),
            })
            .collect();
        PayeeDirectory::new(payees, &merges)
    }

    fn link(payee: &str, by_hand: bool, day: u32) -> PayeeHistoryLink {
        PayeeHistoryLink {
            imported_name: "PAYPAL *".into(),
            payee_id: payee.into(),
            by_hand,
            updated_at: Utc.with_ymd_and_hms(2026, 3, day, 0, 0, 0).unwrap(),
        }
    }

    fn links(payee: &str, by_hand: bool, count: usize) -> Vec<PayeeHistoryLink> {
        vec![link(payee, by_hand, 1); count]
    }

    /// The decision, which must not depend on the order of the links.
    fn decided(directory: &PayeeDirectory, mut links: Vec<PayeeHistoryLink>) -> Option<String> {
        let decide = |links: &[PayeeHistoryLink]| {
            PayeeHistory::new(links, directory)
                .payee_for(" paypal  * ")
                .map(str::to_string)
        };
        let forward = decide(&links);
        links.reverse();
        assert_eq!(forward, decide(&links));
        forward
    }

    #[test]
    fn agreeing_corrections_decide_and_a_lone_one_does_not_outvote_imports() {
        let payees = directory(&["a", "b", "c"], &[]);
        let mixed = |by_hand: usize, imported: usize| {
            [links("a", true, by_hand), links("b", false, imported)].concat()
        };
        assert_eq!(decided(&payees, mixed(1, 2)).as_deref(), Some("b"));
        assert_eq!(decided(&payees, mixed(2, 8)).as_deref(), Some("a"));
        assert_eq!(
            decided(&payees, mixed(1, 0)).as_deref(),
            Some("a"),
            "a lone link still counts"
        );

        // Two of four corrections agree: not more than half, so all vote.
        let split = [
            links("a", true, 2),
            links("b", true, 1),
            links("c", true, 1),
            links("b", false, 3),
        ]
        .concat();
        assert_eq!(decided(&payees, split).as_deref(), Some("b"));
    }

    #[test]
    fn a_tie_goes_to_the_newest_link_then_the_smaller_id() {
        let payees = directory(&["a", "b"], &[]);
        assert_eq!(
            decided(&payees, vec![link("a", false, 1), link("b", false, 2)]).as_deref(),
            Some("b")
        );
        assert_eq!(
            decided(&payees, vec![link("b", false, 2), link("a", true, 2)]).as_deref(),
            Some("a")
        );
    }

    #[test]
    fn merged_payees_vote_together_and_missing_ones_do_not_vote() {
        let payees = directory(&["a", "b", "c"], &[("a", "b")]);
        let votes = [
            links("a", false, 1),
            links("b", false, 1),
            links("c", false, 1),
            links("gone", true, 5),
        ]
        .concat();
        assert_eq!(decided(&payees, votes).as_deref(), Some("b"));
        assert_eq!(decided(&payees, links("gone", false, 3)), None);
    }

    #[test]
    fn a_rule_comes_before_the_history_and_the_history_before_the_name() {
        let payees = directory(&["a"], &[]);
        let history = PayeeHistory::new(&[link("a", false, 1)], &payees);
        let find = |rule, name| AutomaticPayee::find(rule, name, &history);
        let by_rule = find(Some("r"), Some("PAYPAL *"));
        assert_eq!(by_rule, Some(AutomaticPayee::Rule("r".into())));
        assert_eq!(by_rule.unwrap().source(), "rule");
        let known = find(None, Some("paypal *"));
        assert_eq!(known, Some(AutomaticPayee::History("a".into())));
        assert_eq!(known.unwrap().source(), "import");
        let new = find(None, Some("Cafe"));
        assert_eq!(new, Some(AutomaticPayee::Named("Cafe".into())));
        assert_eq!(new.unwrap().source(), "import");
        assert_eq!(find(None, Some("  ")), None);
        assert_eq!(find(None, None), None);
    }

    #[test]
    fn only_unresolved_rows_are_set_unless_a_run_overwrites() {
        let payees = directory(&["a"], &[]);
        let accepts = |payee: Option<&str>, source: &str| {
            let link = ActivityPayee {
                activity_id: "act".into(),
                payee_id: payee.map(str::to_string),
                imported_name: Some("Cafe".into()),
                source: source.into(),
                subscription_id: None,
            };
            [false, true].map(|overwrite| accepts_automatic_payee(Some(&link), &payees, overwrite))
        };
        assert!(accepts_automatic_payee(None, &payees, false));
        assert_eq!(accepts(None, "import"), [true, true]);
        assert_eq!(accepts(Some("a"), "import"), [false, true]);
        assert_eq!(accepts(Some("a"), "rule"), [false, true]);
        assert_eq!(accepts(Some("a"), "manual"), [false, false]);
        assert_eq!(accepts(None, "manual"), [false, false], "cleared by hand");
        assert_eq!(accepts(Some("gone"), "import"), [false, false], "deleted");
        assert_eq!(accepts(Some("gone"), "rule"), [false, false], "deleted");
    }
}
