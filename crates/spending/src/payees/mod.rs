//! Payees: who a transaction was with, in both directions, and the
//! per-activity row that names one.
//!
//! A reference to a payee is a plain ID. [`PayeeDirectory`] turns a stored
//! reference into the payee to show: merges are followed, and a payee this
//! device does not have is no payee. Every read goes through it.

mod activity_payees;
pub mod brands;
mod directory;
mod model;
mod resolution;
mod service;
mod suggestions;
#[cfg(test)]
pub(crate) mod testing;
mod traits;

pub use activity_payees::{ActivityPayees, NO_PAYEE_FILTER};
pub use directory::PayeeDirectory;
pub use model::{
    validate_payee_name, ActivityPayee, NewPayee, Payee, PayeeListItem, PayeeMerge, PayeeSummary,
    UpdatePayee, PAYEE_SOURCE_IMPORT, PAYEE_SOURCE_MANUAL, PAYEE_SOURCE_RULE,
};
pub use resolution::{
    accepts_automatic_payee, AutomaticPayee, AutomaticPayeeAssignment, PayeeHistory,
    PayeeHistoryLink,
};
pub use service::PayeeService;
pub use suggestions::{
    bank_text, suggested_payee, suggested_payee_name, SuggestedPayee, MIN_SUGGESTED_TRANSACTIONS,
};
pub use traits::PayeeRepositoryTrait;

/// The form payee names are compared in: lowercase, without apostrophes, with
/// other punctuation read as a space, trimmed and single-spaced, so `Joe's`,
/// `JOES` and `Joe’s` are one name. `+` and `&` are kept: they tell `Disney+`
/// from `Disney`, and so are combining accents. The frontend's
/// `normalizePayeeName` must give the same.
pub fn normalize_payee_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| !is_apostrophe(*c))
        .map(|c| {
            if c.is_alphanumeric() || c == '+' || c == '&' || is_combining_mark(c) {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Combining marks, such as the accent of an `á` written as `a` and U+0301,
/// or the voicing mark of a `ぎ` written as `き` and U+3099: part of their
/// letter, never a space. The frontend's `COMBINING_MARKS` lists the same.
const COMBINING_MARKS: [(char, char); 6] = [
    ('\u{300}', '\u{36f}'),
    ('\u{1ab0}', '\u{1aff}'),
    ('\u{1dc0}', '\u{1dff}'),
    ('\u{20d0}', '\u{20ff}'),
    ('\u{3099}', '\u{309a}'),
    ('\u{fe20}', '\u{fe2f}'),
];

fn is_combining_mark(c: char) -> bool {
    COMBINING_MARKS
        .iter()
        .any(|&(first, last)| (first..=last).contains(&c))
}

fn is_apostrophe(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2019}' | '\u{2018}' | '`' | '\u{b4}' | '\u{2bc}'
    )
}

/// A key that groups texts of one payee: lowercase, without the parts that
/// are only digits and symbols, and only the first three left. Much looser
/// than [`normalize_payee_name`]: it finds similar texts and never names or
/// resolves a payee.
pub fn normalize_payee(text: &str) -> String {
    text.to_lowercase()
        .split_whitespace()
        .filter(|tok| {
            !tok.chars()
                .all(|c| c.is_ascii_digit() || c == '*' || c == '#')
        })
        .take(3)
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{normalize_payee, normalize_payee_name};

    /// The same table is in the frontend's `lib/payee.test.ts`: both sides
    /// must compare names alike.
    #[test]
    fn names_compare_without_case_punctuation_or_extra_spaces() {
        for (name, normalized) in [
            ("  Café   NERO ", "café nero"),
            ("Cafe*3021", "cafe 3021"),
            (" \t ", ""),
            ("Joe's Diner", "joes diner"),
            ("JOES DINER", "joes diner"),
            ("Joe\u{2019}s Diner", "joes diner"),
            ("Amazon.com", "amazon com"),
            ("7-Eleven", "7 eleven"),
            ("Disney+", "disney+"),
            ("AT&T", "at&t"),
            ("-- ** --", ""),
            ("ＳＨＯＰ １２３", "ｓｈｏｐ １２３"),
            ("مقهى، النخيل", "مقهى النخيل"),
            // A combining accent stays on its letter, so a name written
            // decomposed keeps its accent and is no other name.
            ("Ma\u{303}i", "ma\u{303}i"),
            ("Ma\u{301}i", "ma\u{301}i"),
            ("M\u{e3}i", "m\u{e3}i"),
            ("M\u{e1}i", "m\u{e1}i"),
            // A Japanese voicing mark, written apart: かぎ is not かき.
            ("\u{304b}\u{304d}\u{3099}", "\u{304b}\u{304d}\u{3099}"),
            ("\u{304b}\u{304d}", "\u{304b}\u{304d}"),
        ] {
            assert_eq!(normalize_payee_name(name), normalized, "{name:?}");
        }
    }

    #[test]
    fn similar_texts_share_a_key() {
        for (text, key) in [
            ("SQ *MORNING OWL TORONTO #5523", "sq *morning owl"),
            ("AMAZON.COM*A1B2", "amazon.com*a1b2"),
            ("COBS BREAD", "cobs bread"),
            ("", ""),
            ("   \t  ", ""),
        ] {
            assert_eq!(normalize_payee(text), key, "{text:?}");
        }
    }
}
