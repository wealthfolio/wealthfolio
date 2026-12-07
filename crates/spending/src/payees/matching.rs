//! What finds a payee for a new transaction without a rule: the bank texts
//! its history resolves to it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{normalize_payee_name, PayeeDirectory, PayeeHistory, PayeeHistoryLink};

/// A bank text that finds a payee, with how many of its transactions carry
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeBankText {
    /// As the newest of those transactions shows it.
    pub text: String,
    pub transaction_count: usize,
}

/// How a payee's history finds it for a new transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeMatching {
    /// The texts that find the payee, most transactions first.
    pub texts: Vec<PayeeBankText>,
    /// The payee's transactions whose text finds no payee or another one, so
    /// a new transaction with the same text would not get this payee.
    pub unmatched_count: usize,
    /// Words of the payee's name to offer as a "contains" rule, when the
    /// payee's texts keep changing: every one of those transactions' texts
    /// has it, and no other payee's does.
    pub suggested_pattern: Option<String>,
    /// A few of those transactions' texts, newest first, each once: what the
    /// offered rule is for.
    pub unmatched_examples: Vec<String>,
}

/// So few texts that miss may be chance, and a rule would not pay off.
const MIN_UNMATCHED_FOR_RULE: usize = 3;
/// A shorter word, such as `the` or `co`, is in too many texts.
const MIN_PATTERN_CHARS: usize = 4;
/// Texts shown with the offer.
const UNMATCHED_EXAMPLES: usize = 3;

impl PayeeMatching {
    /// Reads the payee's links, including those of payees merged into it, as
    /// [`PayeeHistory`] decides them. A text counts once it decides the payee
    /// on its own, so a description the user set once is unmatched until a
    /// second agrees.
    pub fn new(
        payee_id: &str,
        links: &[PayeeHistoryLink],
        directory: &PayeeDirectory,
        history: &PayeeHistory,
    ) -> Self {
        struct Found<'a> {
            text: &'a str,
            newest: chrono::DateTime<chrono::Utc>,
            count: usize,
        }
        let mut found: HashMap<String, Found> = HashMap::new();
        let mut unmatched: Vec<&PayeeHistoryLink> = Vec::new();
        let mut others: Vec<&str> = Vec::new();
        for link in links {
            let payee = link
                .payee_id
                .as_deref()
                .and_then(|id| directory.canonical_id(id));
            if payee != Some(payee_id) {
                others.push(&link.text);
                continue;
            }
            let resolved = if link.imported {
                history.payee_for(&link.text)
            } else {
                history.payee_for_description(&link.text)
            };
            if resolved != Some(payee_id) {
                unmatched.push(link);
                continue;
            }
            let entry = found
                .entry(normalize_payee_name(&link.text))
                .or_insert(Found {
                    text: &link.text,
                    newest: link.updated_at,
                    count: 0,
                });
            entry.count += 1;
            if link.updated_at > entry.newest {
                entry.text = &link.text;
                entry.newest = link.updated_at;
            }
        }
        let mut texts: Vec<PayeeBankText> = found
            .into_values()
            .map(|found| PayeeBankText {
                text: found.text.trim().to_string(),
                transaction_count: found.count,
            })
            .collect();
        texts.sort_by(|a, b| {
            b.transaction_count
                .cmp(&a.transaction_count)
                .then_with(|| a.text.cmp(&b.text))
        });
        unmatched.sort_by_key(|link| std::cmp::Reverse(link.updated_at));
        let unmatched_texts: Vec<&str> = unmatched.iter().map(|link| link.text.as_str()).collect();
        let suggested_pattern = directory
            .get(payee_id)
            .and_then(|payee| suggested_pattern(&payee.name, &unmatched_texts, &others));
        let mut unmatched_examples: Vec<String> = Vec::new();
        for text in &unmatched_texts {
            let text = text.trim();
            if unmatched_examples.len() == UNMATCHED_EXAMPLES {
                break;
            }
            if !unmatched_examples.iter().any(|shown| shown == text) {
                unmatched_examples.push(text.to_string());
            }
        }
        Self {
            texts,
            unmatched_count: unmatched.len(),
            suggested_pattern,
            unmatched_examples,
        }
    }
}

/// The longest run of words of the payee's name that every text that misses
/// has, as a "contains" rule reads it, and that no other payee's text has.
fn suggested_pattern(name: &str, unmatched: &[&str], others: &[&str]) -> Option<String> {
    if unmatched.len() < MIN_UNMATCHED_FOR_RULE {
        return None;
    }
    let upper =
        |texts: &[&str]| -> Vec<String> { texts.iter().map(|text| text.to_uppercase()).collect() };
    let (unmatched, others) = (upper(unmatched), upper(others));
    let normalized = normalize_payee_name(name).to_uppercase();
    let words: Vec<&str> = normalized.split(' ').collect();
    (0..words.len())
        .flat_map(|start| (start + 1..=words.len()).map(move |end| (start, end)))
        .map(|(start, end)| &words[start..end])
        .filter(|run| {
            run.iter()
                .all(|word| word.chars().all(char::is_alphanumeric))
        })
        .map(|run| run.join(" "))
        .filter(|phrase| {
            phrase.chars().filter(|c| c.is_alphanumeric()).count() >= MIN_PATTERN_CHARS
                && unmatched.iter().all(|text| text.contains(phrase.as_str()))
                && !others.iter().any(|text| text.contains(phrase.as_str()))
        })
        .fold(None, |longest: Option<String>, phrase| match longest {
            Some(longest) if longest.chars().count() >= phrase.chars().count() => Some(longest),
            _ => Some(phrase),
        })
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::payees::{Payee, PayeeMerge};

    fn directory(ids: &[&str], merges: &[(&str, &str)]) -> PayeeDirectory {
        let payee = |id: &str| Payee {
            id: id.into(),
            name: id.into(),
            normalized_name: normalize_payee_name(id),
            brand_key: None,
            icon: None,
            color: None,
            created_at: Default::default(),
            updated_at: Default::default(),
        };
        let merges: Vec<PayeeMerge> = merges
            .iter()
            .map(|(source, target)| PayeeMerge {
                source_id: (*source).into(),
                target_id: (*target).into(),
            })
            .collect();
        PayeeDirectory::new(ids.iter().map(|id| payee(id)).collect(), &merges)
    }

    fn link(text: &str, payee: &str, imported: bool, by_hand: bool, day: u32) -> PayeeHistoryLink {
        PayeeHistoryLink {
            text: text.into(),
            imported,
            payee_id: Some(payee.into()),
            by_hand,
            updated_at: Utc.with_ymd_and_hms(2026, 11, day, 0, 0, 0).unwrap(),
        }
    }

    fn matching(
        payee: &str,
        links: &[PayeeHistoryLink],
        directory: &PayeeDirectory,
    ) -> PayeeMatching {
        PayeeMatching::new(
            payee,
            links,
            directory,
            &PayeeHistory::new(links, directory),
        )
    }

    #[test]
    fn lists_the_texts_that_decide_the_payee_and_counts_the_rest() {
        let payees = directory(&["tesla", "amazon"], &[]);
        let links = vec![
            link("TESLA FINANCE AUTO LOAN", "tesla", false, true, 1),
            link("Tesla Finance Auto Loan ", "tesla", false, true, 4),
            link("TESLA FINANCE AUTO LOAN", "tesla", false, true, 3),
            // Set by hand once each: no description decides alone.
            link("AMAZON.COM*2K4LM0AB3", "amazon", false, true, 1),
            link("AMAZON MKTPL*7H2QW91Z0", "amazon", false, true, 2),
            // An imported name decides on one link.
            link("Amazon", "amazon", true, false, 3),
        ];

        let tesla = matching("tesla", &links, &payees);
        assert_eq!(
            tesla.texts,
            [PayeeBankText {
                text: "Tesla Finance Auto Loan".into(),
                transaction_count: 3,
            }]
        );
        assert_eq!(tesla.unmatched_count, 0);

        let amazon = matching("amazon", &links, &payees);
        assert_eq!(
            amazon.texts,
            [PayeeBankText {
                text: "Amazon".into(),
                transaction_count: 1,
            }]
        );
        assert_eq!(amazon.unmatched_count, 2);
    }

    #[test]
    fn a_text_another_payee_wins_is_unmatched_and_merged_payees_count() {
        let payees = directory(&["shop", "old-shop", "other"], &[("old-shop", "shop")]);
        let links = vec![
            link("CARD PAYMENT", "other", false, true, 1),
            link("CARD PAYMENT", "other", false, true, 2),
            link("CARD PAYMENT", "old-shop", false, true, 3),
            link("CORNER SHOP", "old-shop", false, true, 4),
            link("CORNER SHOP", "shop", false, true, 5),
        ];

        let shop = matching("shop", &links, &payees);
        assert_eq!(
            shop.texts,
            [PayeeBankText {
                text: "CORNER SHOP".into(),
                transaction_count: 2,
            }]
        );
        assert_eq!(shop.unmatched_count, 1);
        assert_eq!(
            matching("old-shop", &links, &payees),
            PayeeMatching::default()
        );
    }

    #[test]
    fn offers_a_word_of_the_name_every_missed_text_has_and_no_other_payee_has() {
        let payees = directory(&["amazon", "shop"], &[]);
        let missed = |count: u32| -> Vec<PayeeHistoryLink> {
            (1..=count)
                .map(|day| link(&format!("Amazon.com*REF{day}"), "amazon", false, true, day))
                .collect()
        };
        let pattern =
            |links: &[PayeeHistoryLink]| matching("amazon", links, &payees).suggested_pattern;

        assert_eq!(pattern(&missed(3)).as_deref(), Some("AMAZON"));
        assert_eq!(
            matching("amazon", &missed(4), &payees).unmatched_examples,
            ["Amazon.com*REF4", "Amazon.com*REF3", "Amazon.com*REF2"],
            "the newest three"
        );
        assert_eq!(pattern(&missed(2)), None, "two may be chance");

        let mut shared = missed(3);
        shared.push(link("AMAZON PRIME VIDEO", "shop", false, true, 9));
        assert_eq!(
            pattern(&shared),
            None,
            "a rule would take another payee's rows"
        );

        let mut elsewhere = missed(3);
        elsewhere.push(link("CARD 1234", "amazon", false, true, 9));
        assert_eq!(pattern(&elsewhere), None, "not every missed text has it");
    }

    #[test]
    fn offers_the_longest_run_of_the_names_words_rather_than_one_word() {
        let name = "Whole Foods Market";
        let payees = directory(&[name, "sprouts"], &[]);
        let mut links: Vec<PayeeHistoryLink> = (1..=3)
            .map(|day| {
                link(
                    &format!("WHOLE FOODS MARKET #{day}"),
                    name,
                    false,
                    true,
                    day,
                )
            })
            .collect();
        links.push(link("SPROUTS FARMERS MARKET", "sprouts", false, true, 9));

        assert_eq!(
            matching(name, &links, &payees).suggested_pattern.as_deref(),
            Some("WHOLE FOODS MARKET")
        );
    }
}
