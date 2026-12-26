//! Traits for taxonomy repository and service.

use async_trait::async_trait;

use crate::Result;

use super::{
    AssetTaxonomyAssignment, Category, NewAssetTaxonomyAssignment, NewCategory, NewTaxonomy,
    Taxonomy, TaxonomyWithCategories,
};

/// Repository trait for taxonomy persistence operations.
#[async_trait]
pub trait TaxonomyRepositoryTrait: Send + Sync {
    // Taxonomy operations
    fn get_taxonomies(&self) -> Result<Vec<Taxonomy>>;
    fn get_taxonomy(&self, id: &str) -> Result<Option<Taxonomy>>;
    async fn create_taxonomy(&self, taxonomy: NewTaxonomy) -> Result<Taxonomy>;
    async fn update_taxonomy(&self, taxonomy: Taxonomy) -> Result<Taxonomy>;
    async fn delete_taxonomy(&self, id: &str) -> Result<usize>;

    // Category operations
    fn get_category_references(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<super::CategoryReferences>;
    fn get_categories(&self, taxonomy_id: &str) -> Result<Vec<Category>>;
    fn get_category(&self, taxonomy_id: &str, category_id: &str) -> Result<Option<Category>>;
    fn get_category_spending_reference_count(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<usize>;
    fn get_category_allocation_target_weight_count(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<usize>;
    async fn create_category(&self, category: NewCategory) -> Result<Category>;
    async fn update_category(&self, category: Category) -> Result<Category>;
    async fn update_category_reviewed(
        &self,
        expected: Category,
        category: Category,
    ) -> Result<Category>;
    async fn delete_category_reviewed(&self, expected: Category) -> Result<usize>;
    async fn delete_category(&self, taxonomy_id: &str, category_id: &str) -> Result<usize>;
    async fn bulk_create_categories(&self, categories: Vec<NewCategory>) -> Result<usize>;
    /// Applies an import merge in one transaction. `matches` pairs every matched
    /// category as the merge was planned from with the same category as the file
    /// leaves it; each must still have the planned id, name, colour and
    /// description and hold its key alone, and only its name, colour and
    /// description change. Its place is not compared: the merge leaves it where it
    /// is, and a new category goes under it there. `creates` are added parent first.
    async fn merge_categories(
        &self,
        taxonomy_id: &str,
        matches: Vec<(Category, Category)>,
        creates: Vec<NewCategory>,
    ) -> Result<usize>;

    // Assignment operations
    fn get_asset_assignments(&self, asset_id: &str) -> Result<Vec<AssetTaxonomyAssignment>>;
    fn get_asset_assignments_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<Vec<AssetTaxonomyAssignment>> {
        let mut assignments = Vec::new();
        for asset_id in asset_ids {
            assignments.extend(self.get_asset_assignments(asset_id)?);
        }
        Ok(assignments)
    }
    fn get_category_assignments(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<Vec<AssetTaxonomyAssignment>>;
    async fn upsert_assignment(
        &self,
        assignment: NewAssetTaxonomyAssignment,
    ) -> Result<AssetTaxonomyAssignment>;
    async fn replace_asset_assignments(
        &self,
        asset_id: &str,
        taxonomy_id: &str,
        assignments: Vec<NewAssetTaxonomyAssignment>,
    ) -> Result<Vec<AssetTaxonomyAssignment>>;
    async fn delete_assignment(&self, id: &str) -> Result<usize>;
    async fn delete_asset_assignments(&self, asset_id: &str, taxonomy_id: &str) -> Result<usize>;

    // Bulk operations
    fn get_taxonomy_with_categories(&self, id: &str) -> Result<Option<TaxonomyWithCategories>>;
    fn get_all_taxonomies_with_categories(&self) -> Result<Vec<TaxonomyWithCategories>>;
}

/// Service trait for taxonomy business logic.
#[async_trait]
pub trait TaxonomyServiceTrait: Send + Sync {
    // Taxonomy operations
    fn get_taxonomies(&self) -> Result<Vec<Taxonomy>>;
    fn get_taxonomy(&self, id: &str) -> Result<Option<TaxonomyWithCategories>>;
    fn get_taxonomies_with_categories(&self) -> Result<Vec<TaxonomyWithCategories>>;
    async fn create_taxonomy(&self, taxonomy: NewTaxonomy) -> Result<Taxonomy>;
    async fn update_taxonomy(&self, taxonomy: Taxonomy) -> Result<Taxonomy>;
    async fn delete_taxonomy(&self, id: &str) -> Result<usize>;

    // Category operations
    fn get_category_references(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<super::CategoryReferences>;
    async fn create_category(&self, category: NewCategory) -> Result<Category>;
    async fn update_category(&self, category: Category) -> Result<Category>;
    async fn update_category_reviewed(
        &self,
        expected: Category,
        category: Category,
    ) -> Result<Category>;
    async fn delete_category_reviewed(&self, expected: Category) -> Result<usize>;
    async fn delete_category(&self, taxonomy_id: &str, category_id: &str) -> Result<usize>;
    async fn move_category(
        &self,
        taxonomy_id: &str,
        category_id: &str,
        new_parent_id: Option<String>,
        position: i32,
    ) -> Result<Category>;

    // Import/Export
    async fn import_taxonomy_json(&self, json_str: &str) -> Result<Taxonomy>;
    /// Merges a taxonomy file into an existing taxonomy by category key.
    async fn merge_taxonomy_json(&self, taxonomy_id: &str, json_str: &str) -> Result<Taxonomy>;
    fn export_taxonomy_json(&self, id: &str) -> Result<String>;

    // Assignment operations
    fn get_asset_assignments(&self, asset_id: &str) -> Result<Vec<AssetTaxonomyAssignment>>;
    fn get_asset_assignments_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<Vec<AssetTaxonomyAssignment>> {
        let mut assignments = Vec::new();
        for asset_id in asset_ids {
            assignments.extend(self.get_asset_assignments(asset_id)?);
        }
        Ok(assignments)
    }
    fn get_category_assignments(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<Vec<AssetTaxonomyAssignment>>;
    async fn assign_asset_to_category(
        &self,
        assignment: NewAssetTaxonomyAssignment,
    ) -> Result<AssetTaxonomyAssignment>;
    async fn replace_asset_taxonomy_assignments(
        &self,
        asset_id: &str,
        taxonomy_id: &str,
        assignments: Vec<NewAssetTaxonomyAssignment>,
    ) -> Result<Vec<AssetTaxonomyAssignment>>;
    async fn remove_asset_assignment(&self, id: &str) -> Result<usize>;
}
