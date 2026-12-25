//! What finds a payee for a new transaction without a rule: the bank texts
//! its history resolves to it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{normalize_payee_name, PayeeDirectory, PayeeHistory, PayeeHistoryLink, SuggestedPayee};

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
    /// Words of the payee's name, as its bank texts spell them, to suggest as
    /// a "contains" rule: every text that misses has them, or every text of
    /// the payee while few miss. Those no other payee's text has come first.
    pub suggested_pattern: Option<String>,
    /// A few of the texts that miss, newest first, each once: what the
    /// suggested rule is for.
    pub unmatched_examples: Vec<String>,
}

/// So few texts may be chance, and a rule would not pay off.
const MIN_TEXTS_FOR_RULE: usize = 3;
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
        let mut mine: Vec<&str> = Vec::new();
        let mut others: Vec<&str> = Vec::new();
        for link in links {
            let payee = link
                .payee_id
                .as_deref()
                .and_then(|id| directory.canonical_id(id));
            if payee != Some(payee_id) {
                // A note's tail is the user's words, not the bank's.
                others.push(link.text.split(" · ").next().unwrap_or_default());
                continue;
            }
            mine.push(&link.text);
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
        // Texts that repeat find the payee now, but a new one with a reference
        // number in it would not.
        let for_rule = match unmatched_texts.len() >= MIN_TEXTS_FOR_RULE {
            true => &unmatched_texts,
            false => &mine,
        };
        let suggested_pattern = directory
            .get(payee_id)
            .and_then(|payee| suggested_pattern(&payee.name, for_rule, &others));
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

/// The longest run of words of the payee's name that every one of these
/// texts has, as a "contains" rule reads it, spelled as the texts spell it, so
/// `Joe's` is `JOE'S` where the texts say so. A run no other payee's text has
/// comes first; one they share is still suggested, and its rule's preview
/// shows the other payee's rows it would match.
fn suggested_pattern(name: &str, texts: &[&str], others: &[&str]) -> Option<String> {
    if texts.len() < MIN_TEXTS_FOR_RULE {
        return None;
    }
    let upper =
        |texts: &[&str]| -> Vec<String> { texts.iter().map(|text| text.to_uppercase()).collect() };
    let (raw, others) = (upper(texts), upper(others));
    let compared: Vec<String> = texts
        .iter()
        .map(|text| normalize_payee_name(text).to_uppercase())
        .collect();
    let normalized = normalize_payee_name(name).to_uppercase();
    let words: Vec<&str> = normalized.split(' ').collect();
    let mut best: Option<(bool, usize, String)> = None;
    for (start, end) in
        (0..words.len()).flat_map(|start| (start + 1..=words.len()).map(move |end| (start, end)))
    {
        let run = &words[start..end];
        if !run
            .iter()
            .all(|word| word.chars().all(char::is_alphanumeric))
        {
            continue;
        }
        let phrase = run.join(" ");
        let chars = phrase.chars().filter(|c| c.is_alphanumeric()).count();
        if chars < MIN_PATTERN_CHARS || !compared.iter().all(|text| text.contains(&phrase)) {
            continue;
        }
        // Each text must spell it alike, or the rule would miss some.
        let Some(pattern) = spelled_as(&raw[0], &phrase) else {
            continue;
        };
        if !raw.iter().all(|text| text.contains(&pattern)) {
            continue;
        }
        let alone = !others.iter().any(|text| text.contains(&pattern));
        let length = phrase.chars().count();
        if best.as_ref().is_none_or(|(best_alone, best_length, _)| {
            (alone, length) > (*best_alone, *best_length)
        }) {
            best = Some((alone, length, pattern));
        }
    }
    best.map(|(_, _, pattern)| pattern)
}

/// The words of a bank text that name its merchant, spelled as the text spells
/// them, for a "contains" rule. None when they are too short to tell it from
/// others, or do not stand together in the text.
pub fn merchant_pattern(text: &str, merchant: &SuggestedPayee) -> Option<String> {
    // `DISNEY+` is found by its letters.
    let phrase = merchant.words.to_uppercase();
    let phrase = phrase.trim_matches(|c: char| !c.is_alphanumeric());
    let chars = phrase.chars().filter(|c| c.is_alphanumeric()).count();
    if chars < MIN_PATTERN_CHARS {
        return None;
    }
    spelled_as(text, phrase)
}

/// The part of `text` that compares as `phrase`, from its first letter or
/// digit to its last: `JOE'S` for `JOES`.
fn spelled_as(text: &str, phrase: &str) -> Option<String> {
    let starts = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .map(|(index, _)| index);
    for start in starts {
        let rest = &text[start..];
        // Apostrophes and doubled spaces only make it a little longer.
        let ends = rest
            .char_indices()
            .filter(|(_, c)| c.is_alphanumeric())
            .map(|(index, c)| index + c.len_utf8())
            .take_while(|end| *end <= phrase.len() * 3);
        for end in ends {
            let candidate = &rest[..end];
            if normalize_payee_name(candidate).to_uppercase() == phrase {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::payees::{suggested_payee, Payee, PayeeMerge};

    #[test]
    fn a_merchant_pattern_is_the_merchants_words_as_the_text_spells_them() {
        for (text, pattern) in [
            (
                "POS PURCHASE CORNER COFFEE #12 TORONTO ON",
                Some("CORNER COFFEE"),
            ),
            (
                "VISA DEBIT 4021 Corner  Coffee 12/11",
                Some("Corner  Coffee"),
            ),
            (
                "SQ *CORNER COFFEE TORONTO ON",
                Some("CORNER COFFEE TORONTO"),
            ),
            ("PAYPAL *SPOTIFY 4029357733", Some("SPOTIFY")),
            ("DOMINO S 9996", Some("DOMINO S")),
            ("DOMINO'S 9996", Some("DOMINO'S")),
            ("DISNEY+ 8885", Some("DISNEY")),
            // A brand by the words the text has, not by its name.
            ("WM SUPERCENTER #1234 AUSTIN TX", Some("WM SUPERCENTER")),
            (
                "COMPRA TARJ. 4021XXXXXXXX1234 MERCADONA VALENCIA",
                Some("MERCADONA VALENCIA"),
            ),
            (
                "CARTE 12/11/26 BOULANGERIE PAUL CB*4021",
                Some("BOULANGERIE PAUL CB"),
            ),
            ("PAYPAL INST XFER", None),
            ("CHEQUE 104", None),
            ("BP 1234", None),
        ] {
            let found = suggested_payee(text).and_then(|payee| merchant_pattern(text, &payee));
            assert_eq!(found.as_deref(), pattern, "{text:?}");
        }
    }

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
    fn suggests_a_word_of_the_name_every_missed_text_has() {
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
            pattern(&shared).as_deref(),
            Some("AMAZON"),
            "still suggested: its preview shows the other payee's rows"
        );

        let mut elsewhere = missed(3);
        elsewhere.push(link("CARD 1234", "amazon", false, true, 9));
        assert_eq!(pattern(&elsewhere), None, "not every missed text has it");
    }

    /// Texts that repeat find the payee now, but a new one with a reference
    /// number would not, so a payee with few texts that miss gets a rule
    /// every one of its texts matches.
    #[test]
    fn suggests_a_rule_for_texts_that_repeat_too() {
        let payees = directory(&["cafe"], &[]);
        let links: Vec<PayeeHistoryLink> = (1..=3)
            .map(|day| link("CORNER CAFE", "cafe", true, false, day))
            .collect();
        let found = matching("cafe", &links, &payees);
        assert_eq!(found.unmatched_count, 0);
        assert_eq!(found.suggested_pattern.as_deref(), Some("CAFE"));

        let two: Vec<PayeeHistoryLink> = links.into_iter().take(2).collect();
        assert_eq!(matching("cafe", &two, &payees).suggested_pattern, None);
    }

    /// A rule reads the text as the bank wrote it, so the words are spelled
    /// as the texts spell them; a word they spell in two ways is left out.
    #[test]
    fn spells_the_words_as_the_texts_do() {
        let name = "Joe's Pizza";
        let payees = directory(&[name], &[]);
        let texts = |texts: &[&str]| -> Vec<PayeeHistoryLink> {
            texts
                .iter()
                .zip(1..)
                .map(|(text, day)| link(text, name, false, true, day))
                .collect()
        };
        let pattern = |links: &[PayeeHistoryLink]| matching(name, links, &payees).suggested_pattern;
        let apostrophe = texts(&["JOE'S PIZZA #1", "JOE'S PIZZA #2", "Joe's Pizza 3"]);
        assert_eq!(pattern(&apostrophe).as_deref(), Some("JOE'S PIZZA"));
        let mixed = texts(&["JOE'S PIZZA #1", "JOES PIZZA #2", "JOE'S PIZZA #3"]);
        assert_eq!(pattern(&mixed).as_deref(), Some("PIZZA"));
        let one_word = directory(&["Joe's"], &[]);
        let joes: Vec<PayeeHistoryLink> = (1..=3)
            .map(|day| link(&format!("JOE'S #{day}"), "Joe's", false, true, day))
            .collect();
        assert_eq!(
            matching("Joe's", &joes, &one_word)
                .suggested_pattern
                .as_deref(),
            Some("JOE'S")
        );
    }

    #[test]
    fn suggests_the_longest_run_of_the_names_words_rather_than_one_word() {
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

    #[test]
    fn another_payees_note_does_not_share_a_word() {
        let name = "Cafe Bean";
        let payees = directory(&[name, "shop"], &[]);
        let mut links: Vec<PayeeHistoryLink> = (1..=3)
            .map(|day| link(&format!("CAFE ROASTED BEAN {day}"), name, false, true, day))
            .collect();
        // Only its note says CAFE: CAFE is not shared, and comes first.
        links.push(link(
            "CORNER SHOP · coffee at the cafe",
            "shop",
            false,
            true,
            9,
        ));

        assert_eq!(
            matching(name, &links, &payees).suggested_pattern.as_deref(),
            Some("CAFE")
        );
    }
}
