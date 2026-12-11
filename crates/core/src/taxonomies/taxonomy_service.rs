//! Taxonomy service implementation.

use async_trait::async_trait;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

use crate::errors::{DatabaseError, ValidationError};
use crate::events::{DomainEvent, DomainEventSink, NoOpDomainEventSink};
use crate::Result;

use super::{
    AssetTaxonomyAssignment, Category, CategoryJson, NewAssetTaxonomyAssignment, NewCategory,
    NewTaxonomy, Taxonomy, TaxonomyJson, TaxonomyRepositoryTrait, TaxonomyServiceTrait,
    TaxonomyWithCategories, EXTENSIBLE_SYSTEM_TAXONOMY_IDS,
};

/// Checks a taxonomy file's categories as the category form would: each needs a
/// name, a key and a colour, and no key may appear twice. Collects the keys.
fn check_file_categories<'a>(
    categories: &'a [CategoryJson],
    keys: &mut HashSet<&'a str>,
) -> Result<()> {
    for category in categories {
        for (field, value) in [
            ("name", &category.name),
            ("key", &category.key),
            ("color", &category.color),
        ] {
            if value.trim().is_empty() {
                return Err(ValidationError::MissingField(format!("category {field}")).into());
            }
        }
        if !keys.insert(category.key.as_str()) {
            return Err(ValidationError::DuplicateCategoryKey(category.key.clone()).into());
        }
        check_file_categories(&category.children, keys)?;
    }
    Ok(())
}

/// Plans an import merge: a category whose key matches an existing one takes the
/// file's name, colour and description and keeps its place; any other is created
/// under its parent in the file, after the categories already there.
fn plan_merge(
    taxonomy_id: &str,
    categories: &[CategoryJson],
    parent_id: Option<&str>,
    existing_by_key: &HashMap<&str, &Category>,
    next_sort: &mut i32,
    matches: &mut Vec<(Category, Category)>,
    creates: &mut Vec<NewCategory>,
) {
    for category in categories {
        let id = match existing_by_key.get(category.key.as_str()) {
            Some(existing) => {
                matches.push((
                    (*existing).clone(),
                    Category {
                        name: category.name.clone(),
                        color: category.color.clone(),
                        description: category.description.clone(),
                        ..(*existing).clone()
                    },
                ));
                existing.id.clone()
            }
            None => {
                let id = Uuid::new_v4().to_string();
                creates.push(NewCategory {
                    id: Some(id.clone()),
                    taxonomy_id: taxonomy_id.to_string(),
                    parent_id: parent_id.map(str::to_string),
                    name: category.name.clone(),
                    key: category.key.clone(),
                    color: category.color.clone(),
                    description: category.description.clone(),
                    sort_order: *next_sort,
                    icon: None,
                });
                *next_sort = next_sort.saturating_add(1);
                id
            }
        };
        plan_merge(
            taxonomy_id,
            &category.children,
            Some(&id),
            existing_by_key,
            next_sort,
            matches,
            creates,
        );
    }
}

pub struct TaxonomyService {
    repository: Arc<dyn TaxonomyRepositoryTrait>,
    event_sink: Arc<dyn DomainEventSink>,
}

impl TaxonomyService {
    pub fn new(repository: Arc<dyn TaxonomyRepositoryTrait>) -> Self {
        Self {
            repository,
            event_sink: Arc::new(NoOpDomainEventSink),
        }
    }

    pub fn with_event_sink(mut self, event_sink: Arc<dyn DomainEventSink>) -> Self {
        self.event_sink = event_sink;
        self
    }

    fn emit_asset_classifications_changed(
        &self,
        asset_ids: Vec<String>,
        taxonomy_ids: Vec<String>,
    ) {
        self.event_sink
            .emit(DomainEvent::asset_classifications_changed(
                asset_ids,
                taxonomy_ids,
            ));
    }

    /// Recursively flatten category JSON into NewCategory records
    #[allow(clippy::only_used_in_recursion)]
    fn flatten_categories(
        &self,
        taxonomy_id: &str,
        categories: &[CategoryJson],
        parent_id: Option<String>,
        sort_start: &mut i32,
    ) -> Vec<NewCategory> {
        let mut result = Vec::new();

        for cat in categories {
            let id = Uuid::new_v4().to_string();
            let current_sort = *sort_start;
            *sort_start += 1;

            result.push(NewCategory {
                id: Some(id.clone()),
                taxonomy_id: taxonomy_id.to_string(),
                parent_id: parent_id.clone(),
                name: cat.name.clone(),
                key: cat.key.clone(),
                color: cat.color.clone(),
                description: cat.description.clone(),
                sort_order: current_sort,
                icon: None,
            });

            // Recurse for children
            if !cat.children.is_empty() {
                let children =
                    self.flatten_categories(taxonomy_id, &cat.children, Some(id), sort_start);
                result.extend(children);
            }
        }

        result
    }

    /// Convert categories to JSON tree structure
    fn categories_to_json(&self, categories: &[Category]) -> Vec<CategoryJson> {
        // Build a map of parent_id -> children
        let mut children_map: std::collections::HashMap<Option<String>, Vec<&Category>> =
            std::collections::HashMap::new();

        for cat in categories {
            children_map
                .entry(cat.parent_id.clone())
                .or_default()
                .push(cat);
        }

        // Sort children by sort_order
        for children in children_map.values_mut() {
            children.sort_by_key(|c| c.sort_order);
        }

        // Recursively build JSON tree
        self.build_category_tree(&children_map, None)
    }

    #[allow(clippy::only_used_in_recursion)]
    fn build_category_tree(
        &self,
        children_map: &std::collections::HashMap<Option<String>, Vec<&Category>>,
        parent_id: Option<String>,
    ) -> Vec<CategoryJson> {
        let Some(children) = children_map.get(&parent_id) else {
            return Vec::new();
        };

        children
            .iter()
            .map(|cat| CategoryJson {
                name: cat.name.clone(),
                key: cat.key.clone(),
                color: cat.color.clone(),
                description: cat.description.clone(),
                children: self.build_category_tree(children_map, Some(cat.id.clone())),
            })
            .collect()
    }

    fn validate_asset_assignment_replacement(
        &self,
        asset_id: &str,
        taxonomy_id: &str,
        assignments: &[NewAssetTaxonomyAssignment],
    ) -> Result<()> {
        let taxonomy_with_categories =
            self.repository
                .get_taxonomy_with_categories(taxonomy_id)?
                .ok_or_else(|| DatabaseError::NotFound("Taxonomy not found".to_string()))?;
        let category_ids = taxonomy_with_categories
            .categories
            .iter()
            .map(|category| category.id.as_str())
            .collect::<HashSet<_>>();
        let mut seen_categories = HashSet::new();
        let mut total_weight = 0;

        for assignment in assignments {
            if assignment.asset_id != asset_id {
                return Err(ValidationError::InvalidInput(
                    "Assignment asset_id must match the replacement asset".to_string(),
                )
                .into());
            }
            if assignment.taxonomy_id != taxonomy_id {
                return Err(ValidationError::InvalidInput(
                    "Assignment taxonomy_id must match the replacement taxonomy".to_string(),
                )
                .into());
            }
            if !(1..=10000).contains(&assignment.weight) {
                return Err(ValidationError::InvalidInput(format!(
                    "Weight for category '{}' must be between 1 and 10000 basis points",
                    assignment.category_id
                ))
                .into());
            }
            if !category_ids.contains(assignment.category_id.as_str()) {
                return Err(ValidationError::InvalidInput(format!(
                    "Category '{}' does not belong to taxonomy '{}'",
                    assignment.category_id, taxonomy_id
                ))
                .into());
            }
            if !seen_categories.insert(assignment.category_id.as_str()) {
                return Err(ValidationError::InvalidInput(format!(
                    "Duplicate category ID '{}'",
                    assignment.category_id
                ))
                .into());
            }
            total_weight += assignment.weight;
        }

        if taxonomy_with_categories.taxonomy.is_single_select && assignments.len() > 1 {
            return Err(ValidationError::InvalidInput(
                "Single-select taxonomies allow only one category".to_string(),
            )
            .into());
        }
        if taxonomy_with_categories.taxonomy.is_single_select {
            if let Some(assignment) = assignments.first() {
                if assignment.weight != 10000 {
                    return Err(ValidationError::InvalidInput(
                        "Single-select taxonomies require 10000 basis points".to_string(),
                    )
                    .into());
                }
            }
        } else if total_weight > 10000 {
            return Err(ValidationError::InvalidInput(
                "Asset taxonomy assignments cannot exceed 10000 basis points".to_string(),
            )
            .into());
        }

        Ok(())
    }
}

#[async_trait]
impl TaxonomyServiceTrait for TaxonomyService {
    fn get_category_references(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<super::CategoryReferences> {
        self.repository
            .get_category_references(taxonomy_id, category_id)
    }

    fn get_taxonomies(&self) -> Result<Vec<Taxonomy>> {
        self.repository.get_taxonomies()
    }

    fn get_taxonomy(&self, id: &str) -> Result<Option<TaxonomyWithCategories>> {
        self.repository.get_taxonomy_with_categories(id)
    }

    fn get_taxonomies_with_categories(&self) -> Result<Vec<TaxonomyWithCategories>> {
        self.repository.get_all_taxonomies_with_categories()
    }

    async fn create_taxonomy(&self, taxonomy: NewTaxonomy) -> Result<Taxonomy> {
        self.repository.create_taxonomy(taxonomy).await
    }

    async fn update_taxonomy(&self, taxonomy: Taxonomy) -> Result<Taxonomy> {
        self.repository.update_taxonomy(taxonomy).await
    }

    async fn delete_taxonomy(&self, id: &str) -> Result<usize> {
        // Check if taxonomy is a system taxonomy
        if let Some(taxonomy) = self.repository.get_taxonomy(id)? {
            if taxonomy.is_system {
                return Err(ValidationError::InvalidInput(
                    "Cannot delete system taxonomy".to_string(),
                )
                .into());
            }
        }
        self.repository.delete_taxonomy(id).await
    }

    async fn create_category(&self, category: NewCategory) -> Result<Category> {
        self.repository.create_category(category).await
    }

    async fn update_category_reviewed(
        &self,
        expected: Category,
        category: Category,
    ) -> Result<Category> {
        if expected.id != category.id || expected.taxonomy_id != category.taxonomy_id {
            return Err(ValidationError::InvalidInput(
                "Reviewed category identity cannot change".to_string(),
            )
            .into());
        }
        self.repository
            .update_category_reviewed(expected, category)
            .await
    }

    async fn delete_category_reviewed(&self, expected: Category) -> Result<usize> {
        self.repository.delete_category_reviewed(expected).await
    }

    async fn update_category(&self, category: Category) -> Result<Category> {
        self.repository.update_category(category).await
    }

    async fn delete_category(&self, taxonomy_id: &str, category_id: &str) -> Result<usize> {
        // Check for child categories
        let categories = self.repository.get_categories(taxonomy_id)?;
        let has_children = categories
            .iter()
            .any(|c| c.parent_id.as_deref() == Some(category_id));
        if has_children {
            return Err(ValidationError::InvalidInput(
                "Cannot delete category with children".to_string(),
            )
            .into());
        }

        // Check for assignments
        let assignments = self
            .repository
            .get_category_assignments(taxonomy_id, category_id)?;
        if !assignments.is_empty() {
            return Err(ValidationError::InvalidInput(format!(
                "Cannot delete category with {} asset assignments",
                assignments.len()
            ))
            .into());
        }
        let spending_references = self
            .repository
            .get_category_spending_reference_count(taxonomy_id, category_id)?;
        if spending_references > 0 {
            return Err(ValidationError::InvalidInput(format!(
                "Cannot delete category with {} spending references",
                spending_references
            ))
            .into());
        }
        let allocation_target_references = self
            .repository
            .get_category_allocation_target_weight_count(taxonomy_id, category_id)?;
        if allocation_target_references > 0 {
            return Err(ValidationError::InvalidInput(format!(
                "Cannot delete category with {} allocation target references",
                allocation_target_references
            ))
            .into());
        }

        self.repository
            .delete_category(taxonomy_id, category_id)
            .await
    }

    async fn move_category(
        &self,
        taxonomy_id: &str,
        category_id: &str,
        new_parent_id: Option<String>,
        position: i32,
    ) -> Result<Category> {
        let category = self
            .repository
            .get_category(taxonomy_id, category_id)?
            .ok_or_else(|| DatabaseError::NotFound("Category not found".to_string()))?;

        let updated = Category {
            parent_id: new_parent_id,
            sort_order: position,
            ..category
        };

        self.repository.update_category(updated).await
    }

    async fn import_taxonomy_json(&self, json_str: &str) -> Result<Taxonomy> {
        let taxonomy_json: TaxonomyJson = serde_json::from_str(json_str)
            .map_err(|e| ValidationError::InvalidInput(format!("Invalid JSON: {}", e)))?;
        check_file_categories(&taxonomy_json.categories, &mut HashSet::new())?;

        // Create taxonomy (user-imported taxonomies are never system taxonomies)
        let taxonomy = self
            .repository
            .create_taxonomy(NewTaxonomy {
                id: None,
                name: taxonomy_json.name,
                color: taxonomy_json.color,
                description: None,
                is_system: false,
                is_single_select: false,
                sort_order: 0,
                scope: "asset".to_string(),
            })
            .await?;

        // Flatten and create categories
        let mut sort_order = 0;
        let categories = self.flatten_categories(
            &taxonomy.id,
            &taxonomy_json.categories,
            None,
            &mut sort_order,
        );

        if !categories.is_empty() {
            self.repository.bulk_create_categories(categories).await?;
        }

        Ok(taxonomy)
    }

    async fn merge_taxonomy_json(&self, taxonomy_id: &str, json_str: &str) -> Result<Taxonomy> {
        let taxonomy_json: TaxonomyJson = serde_json::from_str(json_str)
            .map_err(|e| ValidationError::InvalidInput(format!("Invalid JSON: {}", e)))?;
        let existing = self
            .repository
            .get_taxonomy_with_categories(taxonomy_id)?
            .ok_or_else(|| DatabaseError::NotFound("Taxonomy not found".to_string()))?;
        // The taxonomies a user can add categories to: their own, Custom Groups,
        // and the seeded asset taxonomies that take user categories.
        let taxonomy = &existing.taxonomy;
        if taxonomy.is_system
            && taxonomy.id != "custom_groups"
            && !EXTENSIBLE_SYSTEM_TAXONOMY_IDS.contains(&taxonomy.id.as_str())
        {
            return Err(ValidationError::InvalidInput(
                "This classification does not take an import".to_string(),
            )
            .into());
        }

        // A key must name one category in the file and at most one in the taxonomy.
        let mut file_keys = HashSet::new();
        check_file_categories(&taxonomy_json.categories, &mut file_keys)?;
        let mut existing_by_key: HashMap<&str, &Category> = HashMap::new();
        for category in &existing.categories {
            let key = category.key.as_str();
            if file_keys.contains(key) && existing_by_key.insert(key, category).is_some() {
                return Err(ValidationError::AmbiguousCategoryKey(key.to_string()).into());
            }
        }

        let mut next_sort = existing
            .categories
            .iter()
            .map(|c| c.sort_order)
            .max()
            .map_or(0, |max| max.saturating_add(1));
        let mut matches = Vec::new();
        let mut creates = Vec::new();
        plan_merge(
            taxonomy_id,
            &taxonomy_json.categories,
            None,
            &existing_by_key,
            &mut next_sort,
            &mut matches,
            &mut creates,
        );
        self.repository
            .merge_categories(taxonomy_id, matches, creates)
            .await?;
        Ok(existing.taxonomy)
    }

    fn export_taxonomy_json(&self, id: &str) -> Result<String> {
        let taxonomy_with_cats = self
            .repository
            .get_taxonomy_with_categories(id)?
            .ok_or_else(|| DatabaseError::NotFound("Taxonomy not found".to_string()))?;

        let json = TaxonomyJson {
            name: taxonomy_with_cats.taxonomy.name,
            color: taxonomy_with_cats.taxonomy.color,
            categories: self.categories_to_json(&taxonomy_with_cats.categories),
            instruments: Vec::new(),
        };

        serde_json::to_string_pretty(&json)
            .map_err(|e| ValidationError::InvalidInput(format!("Failed to serialize: {}", e)))
            .map_err(Into::into)
    }

    fn get_asset_assignments(&self, asset_id: &str) -> Result<Vec<AssetTaxonomyAssignment>> {
        self.repository.get_asset_assignments(asset_id)
    }

    fn get_asset_assignments_for_assets(
        &self,
        asset_ids: &[String],
    ) -> Result<Vec<AssetTaxonomyAssignment>> {
        self.repository.get_asset_assignments_for_assets(asset_ids)
    }

    fn get_category_assignments(
        &self,
        taxonomy_id: &str,
        category_id: &str,
    ) -> Result<Vec<AssetTaxonomyAssignment>> {
        self.repository
            .get_category_assignments(taxonomy_id, category_id)
    }

    async fn assign_asset_to_category(
        &self,
        assignment: NewAssetTaxonomyAssignment,
    ) -> Result<AssetTaxonomyAssignment> {
        let asset_id = assignment.asset_id.clone();
        let taxonomy_id = assignment.taxonomy_id.clone();

        // Check if taxonomy is single-select
        if let Some(taxonomy) = self.repository.get_taxonomy(&assignment.taxonomy_id)? {
            if taxonomy.is_single_select {
                // Delete any existing assignments for this asset+taxonomy before creating new one
                self.repository
                    .delete_asset_assignments(&assignment.asset_id, &assignment.taxonomy_id)
                    .await?;
            }
        }

        let created = self.repository.upsert_assignment(assignment).await?;
        self.emit_asset_classifications_changed(vec![asset_id], vec![taxonomy_id]);
        Ok(created)
    }

    async fn replace_asset_taxonomy_assignments(
        &self,
        asset_id: &str,
        taxonomy_id: &str,
        assignments: Vec<NewAssetTaxonomyAssignment>,
    ) -> Result<Vec<AssetTaxonomyAssignment>> {
        self.validate_asset_assignment_replacement(asset_id, taxonomy_id, &assignments)?;
        let replaced = self
            .repository
            .replace_asset_assignments(asset_id, taxonomy_id, assignments)
            .await?;
        self.emit_asset_classifications_changed(
            vec![asset_id.to_string()],
            vec![taxonomy_id.to_string()],
        );
        Ok(replaced)
    }

    async fn remove_asset_assignment(&self, id: &str) -> Result<usize> {
        let deleted = self.repository.delete_assignment(id).await?;
        if deleted > 0 {
            self.emit_asset_classifications_changed(Vec::new(), Vec::new());
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;

    /// The merge transaction checks every matched row it is given, and a new
    /// category may sit under one the file leaves unchanged, so that one is
    /// planned too rather than dropped as a no-op.
    #[test]
    fn a_merge_plans_an_unchanged_match_that_parents_a_new_category() {
        let metals = Category {
            id: "metals-id".to_string(),
            taxonomy_id: "custom_groups".to_string(),
            parent_id: None,
            name: "metals".to_string(),
            key: "metals".to_string(),
            color: "#808080".to_string(),
            description: None,
            sort_order: 0,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
            icon: None,
        };
        let file = [CategoryJson {
            name: "metals".to_string(),
            key: "metals".to_string(),
            color: "#808080".to_string(),
            description: None,
            children: vec![CategoryJson {
                name: "gold".to_string(),
                key: "gold".to_string(),
                color: "#808080".to_string(),
                description: None,
                children: Vec::new(),
            }],
        }];
        let existing = HashMap::from([("metals", &metals)]);
        let (mut matches, mut creates) = (Vec::new(), Vec::new());

        plan_merge(
            "custom_groups",
            &file,
            None,
            &existing,
            &mut 1,
            &mut matches,
            &mut creates,
        );

        assert_eq!(matches, vec![(metals.clone(), metals)]);
        assert_eq!(creates.len(), 1);
        assert_eq!(creates[0].parent_id.as_deref(), Some("metals-id"));
    }
}
