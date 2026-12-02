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
    bank_text, suggested_payee_name, suggestion_key, MIN_SUGGESTED_TRANSACTIONS,
};
pub use traits::PayeeRepositoryTrait;

/// The form payee names are compared in: trimmed, single-spaced, lowercase.
pub fn normalize_payee_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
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

    #[test]
    fn names_compare_without_case_or_extra_spaces() {
        assert_eq!(normalize_payee_name("  Café   NERO "), "café nero");
        assert_eq!(normalize_payee_name("Cafe*3021"), "cafe*3021");
        assert_eq!(normalize_payee_name(" \t "), "");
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
