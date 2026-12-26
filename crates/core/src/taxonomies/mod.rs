//! Taxonomies module - domain models, services, and traits.
//!
//! Provides asset classification taxonomies with hierarchical categories.

mod taxonomy_model;
mod taxonomy_service;
mod taxonomy_traits;

/// Built-in activity taxonomies whose categories classify transactions.
pub const TRANSACTION_CATEGORY_TAXONOMY_IDS: [&str; 3] = [
    "spending_categories",
    "income_sources",
    "savings_categories",
];

/// Seeded asset taxonomies that also take categories a user adds. Every install
/// ships the same seeded rows; only the rows a user adds are user data.
pub const EXTENSIBLE_SYSTEM_TAXONOMY_IDS: [&str; 5] = [
    "asset_classes",
    "industries_gics",
    "regions",
    "instrument_type",
    "risk_category",
];

/// Hierarchical asset taxonomies whose allocation targets weight top-level
/// categories only; their sub-categories roll up into them.
pub const TOP_LEVEL_TARGET_TAXONOMY_IDS: [&str; 4] = [
    "asset_classes",
    "industries_gics",
    "regions",
    "instrument_type",
];

/// Why a category a target gives a share in one of those taxonomies may not move
/// beneath another.
pub const WEIGHTED_CATEGORY_MOVE: &str = "An allocation target gives this category a share above 0%, so it must stay at the top level. Set its share to 0% first.";

/// Whether a category id is one a user created. Categories created in the app
/// get a hyphenated UUID; seeded ones carry readable codes such as `R1010` or
/// `EQUITY_SECURITY`.
pub fn is_user_category_id(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
}

pub use taxonomy_model::{
    AssetTaxonomyAssignment, Category, CategoryJson, CategoryReferences, InstrumentMappingJson,
    NewAssetTaxonomyAssignment, NewCategory, NewTaxonomy, Taxonomy, TaxonomyJson,
    TaxonomyWithCategories,
};
pub use taxonomy_service::TaxonomyService;
pub use taxonomy_traits::{TaxonomyRepositoryTrait, TaxonomyServiceTrait};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uuid_is_a_user_category_and_a_seeded_code_is_not() {
        assert!(is_user_category_id("0b6f8f3e-6a43-4d36-9f43-2f7a1d5c9e01"));
        assert!(!is_user_category_id("0b6f8f3e6a434d369f432f7a1d5c9e01"));
        assert!(!is_user_category_id("R1010"));
        assert!(!is_user_category_id("country_DZ"));
        assert!(!is_user_category_id("EQUITY_SECURITY"));
        assert!(!is_user_category_id("101010"));
    }
}
