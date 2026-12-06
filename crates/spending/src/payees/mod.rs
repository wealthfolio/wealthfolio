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
/// punctuation and spaces read as one space, trimmed, so `Joe's`, `JOES` and
/// `Joe’s` are one name. `+` and `&` are kept: they tell `Disney+` from
/// `Disney`. Letters, digits and marks of every script are kept, also a mark
/// written apart from its letter, so `नमक़` is not `नमक`. The frontend's
/// `normalizePayeeName` must give the same.
pub fn normalize_payee_name(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| !is_apostrophe(*c))
        .map(|c| if is_separator(c) { ' ' } else { c })
        .collect::<String>()
        .split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Punctuation and spaces outside ASCII, by code point, as both sides read
/// them without Unicode tables. The frontend's `SEPARATORS` lists the same.
// Letters and numbers inside these blocks stay: ª µ º, ² ³ ¹ ¼ ½ ¾, the
// zero-width joiners Persian and Indic words need, and 々 〆 〇 〻 〼.
const SEPARATORS: [(char, char); 25] = [
    ('\u{85}', '\u{85}'),
    ('\u{a0}', '\u{a9}'),
    ('\u{ab}', '\u{b1}'),
    ('\u{b4}', '\u{b4}'),
    ('\u{b6}', '\u{b8}'),
    ('\u{bb}', '\u{bb}'),
    ('\u{bf}', '\u{bf}'),
    ('\u{60c}', '\u{60c}'),
    ('\u{61b}', '\u{61b}'),
    ('\u{61f}', '\u{61f}'),
    ('\u{66a}', '\u{66d}'),
    ('\u{6d4}', '\u{6d4}'),
    ('\u{1680}', '\u{1680}'),
    ('\u{2000}', '\u{200b}'),
    ('\u{200e}', '\u{206f}'),
    ('\u{2e00}', '\u{2e7f}'),
    ('\u{3000}', '\u{3004}'),
    ('\u{3008}', '\u{303a}'),
    ('\u{303d}', '\u{303f}'),
    ('\u{fe10}', '\u{fe1f}'),
    ('\u{fe30}', '\u{fe4f}'),
    ('\u{ff01}', '\u{ff0f}'),
    ('\u{ff1a}', '\u{ff20}'),
    ('\u{ff3b}', '\u{ff40}'),
    ('\u{ff5b}', '\u{ff65}'),
];

/// Whether a character reads as a space: in ASCII, all but letters, digits,
/// `+` and `&`; beyond it, [`SEPARATORS`].
pub(crate) fn is_separator(c: char) -> bool {
    if c.is_ascii() {
        return !(c.is_ascii_alphanumeric() || c == '+' || c == '&');
    }
    SEPARATORS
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
            // Every script's marks stay: a Devanagari nukta, written apart.
            (
                "\u{928}\u{92e}\u{915}\u{93c}",
                "\u{928}\u{92e}\u{915}\u{93c}",
            ),
            ("\u{928}\u{92e}\u{915}", "\u{928}\u{92e}\u{915}"),
            // Full-width punctuation is a space.
            ("Joe\u{2019}s\u{ff08}Diner\u{ff09}", "joes diner"),
            // Letters and numbers in punctuation blocks stay.
            ("\u{4f50}\u{3005}\u{6728}", "\u{4f50}\u{3005}\u{6728}"),
            ("Caf\u{e9} \u{b5}", "caf\u{e9} \u{b5}"),
            ("Studio\u{b2}", "studio\u{b2}"),
            (
                "\u{645}\u{6cc}\u{200c}\u{631}\u{648}\u{645}",
                "\u{645}\u{6cc}\u{200c}\u{631}\u{648}\u{645}",
            ),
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
