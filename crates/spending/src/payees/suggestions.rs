//! The payee the app proposes for a transaction's bank text. Only the user
//! creates it: automatic passes never name a payee from a description or a
//! note.

use wealthfolio_core::activities::MAX_PAYEE_NAME_CHARS;

use super::{brands, normalize_payee_name};

/// A name is proposed for a group of at least this many transactions. Texts
/// seen once are left to the user.
pub const MIN_SUGGESTED_TRANSACTIONS: usize = 2;

/// Payment services whose text names the merchant after a `*`, as in
/// `SQ *MORNING OWL`. Without a merchant there, the text names no payee.
const AGGREGATORS: &[&str] = &[
    "paypal", "pp", "sq", "squ", "sp", "tst", "iz", "sumup", "zettle", "google",
];

/// Words that say how a card was used rather than who was paid.
const NOISE: &[&str] = &[
    "store", "pos", "purchase", "debit", "credit", "card", "visa", "mc", "ach",
];

/// Words that say what kind of movement it was. A text made of only these
/// names no payee.
const GENERIC: &[&str] = &[
    "transfer",
    "e-transfer",
    "etransfer",
    "interac",
    "atm",
    "withdrawal",
    "deposit",
    "cheque",
    "check",
    "payment",
    "fee",
    "fees",
    "monthly",
    "annual",
    "yearly",
    "interest",
    "refund",
    "paid",
    "received",
    "paypal",
    "online",
    "mobile",
    "bank",
    "banking",
    "bill",
    "service",
    "charge",
    "from",
    "to",
];

/// At most this many words of a text make the name.
const MAX_NAME_WORDS: usize = 3;

/// The text a transaction's payee is proposed from: the name its source gave,
/// else its description, else its note.
pub fn bank_text<'a>(
    imported_name: Option<&'a str>,
    description: Option<&'a str>,
    notes: Option<&'a str>,
) -> Option<&'a str> {
    [imported_name, description, notes]
        .into_iter()
        .flatten()
        .find(|text| !text.trim().is_empty())
}

/// The payee name proposed for a bank text: a bundled brand when the text
/// starts with one, else its first words without numbers, in title case.
/// Leading words that only say what kind of movement it was are left out, so
/// `ONLINE BILL PAYMENT HYDRO` is `Hydro`. None when the text names no payee:
/// only such words, an aggregator alone, or a name too long to be one.
pub fn suggested_payee_name(text: &str) -> Option<String> {
    let text = text.to_lowercase();
    // Leading words such as `POS` or `PAYMENT` go first, so the aggregator or
    // brand after them is found as it is written.
    let mut text = text.trim_start();
    while let Some((word, rest)) = text.split_once(char::is_whitespace) {
        if !NOISE.contains(&word) && !GENERIC.contains(&word) {
            break;
        }
        text = rest.trim_start();
    }
    let merchant = match text.split_once('*') {
        Some((prefix, rest)) if AGGREGATORS.contains(&prefix.trim()) => rest,
        _ => text,
    };
    // A brand whose name has digits or signs, such as `Microsoft 365` or
    // `Disney+`, is matched before the words are cleaned.
    let raw: Vec<&str> = merchant
        .split(|c: char| c.is_whitespace() || c == '*')
        .filter(|word| !word.is_empty())
        .collect();
    if let Some(brand) = leading_brand(&raw) {
        return Some(brand.name.clone());
    }
    let words: Vec<&str> = merchant
        .split(|c: char| c.is_whitespace() || c == '*')
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| {
            !word.is_empty() && !word.chars().any(char::is_numeric) && !NOISE.contains(word)
        })
        .collect();
    let start = words.iter().position(|word| !GENERIC.contains(word))?;
    let words = &words[start..];
    if let Some(brand) = leading_brand(words) {
        return Some(brand.name.clone());
    }
    if words.iter().all(|word| AGGREGATORS.contains(word)) {
        return None;
    }
    let name = words
        .iter()
        .take(MAX_NAME_WORDS)
        .map(|word| title_case(word))
        .collect::<Vec<_>>()
        .join(" ");
    (name.chars().count() <= MAX_PAYEE_NAME_CHARS).then_some(name)
}

/// The brand the longest run of leading words names.
fn leading_brand(words: &[&str]) -> Option<&'static brands::Brand> {
    (1..=words.len().min(MAX_NAME_WORDS + 1))
        .rev()
        .find_map(|count| brands::match_name(&words[..count].join(" ")))
}

/// What groups transactions under one proposed payee.
pub fn suggestion_key(name: &str) -> String {
    normalize_payee_name(name)
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_cleaned_from_the_bank_text() {
        for (text, name) in [
            ("STARBUCKS STORE 04287", Some("Starbucks")),
            ("STARBUCKS 1123 TORONTO ON", Some("Starbucks")),
            ("AMAZON.COM*A1B2C3", Some("Amazon")),
            (
                "POS PURCHASE JOES CAFE #12 TORONTO ON",
                Some("Joes Cafe Toronto"),
            ),
            ("COBS BREAD", Some("Cobs Bread")),
            ("Café Nero 0045", Some("Café Nero")),
            ("MICROSOFT 365 MSBILL.INFO", Some("Microsoft 365")),
            ("DISNEY+ 8885", Some("Disney+")),
            ("PAYMENT MICROSOFT 365", Some("Microsoft 365")),
            ("POS GOOGLE *SPOTIFY", Some("Spotify")),
            ("POS SQ *MORNING OWL", Some("Morning Owl")),
            ("ATM WITHDRAWAL ١٢٣٤", None),
            ("ＳＨＯＰ １２３", Some("Ｓｈｏｐ")),
            ("1234 5678", None),
            ("", None),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn a_brand_is_named_as_banks_write_it() {
        for (text, name) in [
            ("AMZN MKTP US*2K4AB1", "Amazon"),
            ("WM SUPERCENTER #1234 AUSTIN TX", "Walmart"),
            ("WAL-MART #0512", "Walmart"),
            ("TESCO STORES 6521", "Tesco"),
            ("APPLE.COM/BILL ICLOUD", "Apple"),
            ("ITUNES.COM/BILL 866-712-7753", "Apple"),
            ("SOUTHWES 5262345678", "Southwest Airlines"),
            ("MICROSOFT*XBOX", "Xbox"),
            ("DELTA AIR LINES 0062", "Delta Air Lines"),
            // A word that also leads other payees' text is no brand alone.
            ("ROGERS CENTRE CONCESSIONS", "Rogers Centre Concessions"),
            ("ROGERS WIRELESS 0412", "Rogers Wireless"),
            ("PUMA ENERGY #123", "Puma Energy"),
            ("TELEKOM DEUTSCHLAND GMBH 0815", "Telekom Deutschland"),
            ("TELEKOM SLOVENIJE, D.D.", "Telekom Slovenije D.d"),
            ("INTACT DENTAL CLINIC", "Intact Dental Clinic"),
            ("DELTA DENTAL OF CA", "Delta Dental Of"),
            ("E-TRANSFER ROSS SMITH", "Ross Smith"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_name_too_long_for_a_payee_is_not_proposed() {
        let word = "a".repeat(MAX_PAYEE_NAME_CHARS);
        assert_eq!(
            suggested_payee_name(&word).as_deref(),
            Some(title_case(&word).as_str())
        );
        assert_eq!(suggested_payee_name(&format!("{word} b")), None);
    }

    #[test]
    fn store_numbers_fold_into_one_key() {
        let key = |text| suggestion_key(&suggested_payee_name(text).unwrap());
        assert_eq!(
            key("STARBUCKS STORE 04287"),
            key("STARBUCKS 1123 TORONTO ON")
        );
        assert_eq!(key("COBS BREAD #12"), key("COBS BREAD 0099"));
        assert_ne!(key("COBS BREAD"), key("COBS CAFE"));
    }

    #[test]
    fn an_aggregator_is_named_by_its_merchant_or_not_at_all() {
        for (text, name) in [
            ("SQ *MORNING OWL TORONTO #5523", Some("Morning Owl Toronto")),
            ("PAYPAL *SPOTIFY 4029357733", Some("Spotify")),
            ("GOOGLE *YouTube", Some("Youtube")),
            ("PAYPAL *", None),
            ("PAYPAL *12345", None),
            ("PAYPAL TRANSFER", None),
            ("SQ * 0042", None),
            ("SQ", None),
            ("SQ 0042", None),
        ] {
            assert_eq!(suggested_payee_name(text).as_deref(), name, "{text:?}");
        }
    }

    #[test]
    fn a_text_that_only_says_what_kind_of_movement_names_no_payee() {
        for text in [
            "E-TRANSFER 0123",
            "INTERAC E-TRANSFER",
            "ATM WITHDRAWAL 4411",
            "Online banking transfer",
            "MONTHLY FEE",
            "INTEREST PAID",
            "ANNUAL FEE 2026",
        ] {
            assert_eq!(suggested_payee_name(text), None, "{text:?}");
        }
        // The words after them name someone, and keep payees apart.
        for (text, name) in [
            ("ONLINE BILL PAYMENT HYDRO", "Hydro"),
            ("ONLINE BILL PAYMENT TELCO", "Telco"),
            ("PAYMENT NETFLIX.COM", "Netflix"),
        ] {
            assert_eq!(
                suggested_payee_name(text).as_deref(),
                Some(name),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_text_comes_from_the_import_then_the_description_then_the_note() {
        assert_eq!(bank_text(Some("A"), Some("B"), Some("C")), Some("A"));
        assert_eq!(bank_text(Some(" "), Some("B"), Some("C")), Some("B"));
        assert_eq!(bank_text(None, None, Some("C")), Some("C"));
        assert_eq!(bank_text(None, Some(""), None), None);
    }
}
