//! Payees: who a transaction was with, in both directions, and the
//! per-activity row that names one.
//!
//! A reference to a payee is a plain ID. [`PayeeDirectory`] turns a stored
//! reference into the payee to show: merges are followed, and a payee this
//! device does not have is no payee. Every read goes through it.

pub mod brands;
mod directory;
mod model;
mod service;
mod traits;

pub use directory::PayeeDirectory;
pub use model::{
    validate_payee_name, ActivityPayee, NewPayee, Payee, PayeeMerge, PayeeSummary, UpdatePayee,
    PAYEE_SOURCE_IMPORT, PAYEE_SOURCE_MANUAL, PAYEE_SOURCE_RULE,
};
pub use service::PayeeService;
pub use traits::PayeeRepositoryTrait;

/// The form payee names are compared in: trimmed, single-spaced, lowercase.
pub fn normalize_payee_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::normalize_payee_name;

    #[test]
    fn names_compare_without_case_or_extra_spaces() {
        assert_eq!(normalize_payee_name("  Café   NERO "), "café nero");
        assert_eq!(normalize_payee_name("Cafe*3021"), "cafe*3021");
        assert_eq!(normalize_payee_name(" \t "), "");
    }
}
