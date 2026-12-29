//! Asset classification service for taxonomy-based lookups.

use crate::taxonomies::{Category, TaxonomyServiceTrait, TaxonomyWithCategories};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Represents an asset's classifications across all taxonomies
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetClassifications {
    /// Primary type (from instrument_type taxonomy) - single value
    pub asset_type: Option<Category>,
    /// Risk level (from risk_category taxonomy) - single value
    pub risk_category: Option<Category>,
    /// Asset class allocations (from asset_classes taxonomy) - weighted
    pub asset_classes: Vec<CategoryWithWeight>,
    /// Sector allocations (from industries_gics taxonomy) - weighted
    pub sectors: Vec<CategoryWithWeight>,
    /// Regional allocations (from regions taxonomy) - weighted
    pub regions: Vec<CategoryWithWeight>,
    /// Custom group assignments - weighted
    pub custom_groups: Vec<CategoryWithWeight>,
}

/// A simple reference to a category with just id and name (for top-level lookups)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryWithWeight {
    pub category: Category,
    /// The top-level ancestor category (for hierarchical taxonomies like GICS)
    /// This is used for filtering when allocations are rolled up to top-level
    pub top_level_category: CategoryRef,
    pub weight: f64, // 0-100 percentage
}

pub struct AssetClassificationService {
    taxonomy_service: Arc<dyn TaxonomyServiceTrait>,
}

impl AssetClassificationService {
    pub fn new(taxonomy_service: Arc<dyn TaxonomyServiceTrait>) -> Self {
        Self { taxonomy_service }
    }

    /// Get all classifications for an asset
    pub fn get_classifications(&self, asset_id: &str) -> Result<AssetClassifications, String> {
        let assignments = self
            .taxonomy_service
            .get_asset_assignments(asset_id)
            .map_err(|e| e.to_string())?;

        let mut classifications = AssetClassifications::default();

        for assignment in assignments {
            // Get taxonomy with categories to find the category
            let taxonomy_with_cats = self
                .taxonomy_service
                .get_taxonomy(&assignment.taxonomy_id)
                .map_err(|e| e.to_string())?;

            if let Some(twc) = taxonomy_with_cats {
                // Build category lookup maps for finding top-level ancestor
                let categories = &twc.categories;

                // Find the category in the taxonomy
                let category = categories
                    .iter()
                    .find(|c| c.id == assignment.category_id)
                    .cloned();

                if let Some(cat) = category {
                    let weight = assignment.weight as f64 / 100.0; // Convert basis points to percentage

                    // Find the top-level ancestor
                    let top_level = self.find_top_level_ancestor(&cat, categories);
                    let top_level_ref = CategoryRef {
                        id: top_level.id.clone(),
                        name: top_level.name.clone(),
                    };

                    let cat_with_weight = CategoryWithWeight {
                        category: cat.clone(),
                        top_level_category: top_level_ref,
                        weight,
                    };

                    match assignment.taxonomy_id.as_str() {
                        "instrument_type" => classifications.asset_type = Some(cat),
                        "risk_category" => classifications.risk_category = Some(cat),
                        "asset_classes" => classifications.asset_classes.push(cat_with_weight),
                        "industries_gics" => classifications.sectors.push(cat_with_weight),
                        "regions" => classifications.regions.push(cat_with_weight),
                        "custom_groups" => classifications.custom_groups.push(cat_with_weight),
                        _ => {}
                    }
                }
            }
        }

        Ok(classifications)
    }

    /// Get classifications for multiple assets in one batched assignment lookup.
    pub fn get_classifications_batch(
        &self,
        asset_ids: &[String],
    ) -> HashMap<String, AssetClassifications> {
        let mut result: HashMap<String, AssetClassifications> = HashMap::new();
        if asset_ids.is_empty() {
            return result;
        }

        let mut seen = std::collections::HashSet::with_capacity(asset_ids.len());
        let unique_ids: Vec<String> = asset_ids
            .iter()
            .filter(|id| seen.insert(id.as_str()))
            .cloned()
            .collect();

        let assignments = match self
            .taxonomy_service
            .get_asset_assignments_for_assets(&unique_ids)
        {
            Ok(assignments) => assignments,
            Err(_) => {
                let mut recovered = Vec::new();
                for asset_id in &unique_ids {
                    if let Ok(asset_assignments) =
                        self.taxonomy_service.get_asset_assignments(asset_id)
                    {
                        recovered.extend(asset_assignments);
                    }
                }
                recovered
            }
        };
        if assignments.is_empty() {
            return result;
        }

        // Load only the taxonomies referenced by the returned assignments so
        // unrelated taxonomies (such as spending categories) are never queried.
        let mut taxonomy_cache: HashMap<String, TaxonomyWithCategories> = HashMap::new();
        let mut missing_taxonomies = std::collections::HashSet::new();
        for assignment in &assignments {
            if taxonomy_cache.contains_key(&assignment.taxonomy_id)
                || missing_taxonomies.contains(assignment.taxonomy_id.as_str())
            {
                continue;
            }
            match self.taxonomy_service.get_taxonomy(&assignment.taxonomy_id) {
                Ok(Some(twc)) => {
                    taxonomy_cache.insert(assignment.taxonomy_id.clone(), twc);
                }
                Ok(None) => {
                    missing_taxonomies.insert(assignment.taxonomy_id.clone());
                }
                Err(_) => {}
            }
        }

        let category_maps: HashMap<&str, HashMap<&str, &Category>> = taxonomy_cache
            .iter()
            .map(|(tax_id, twc)| {
                let by_id = twc
                    .categories
                    .iter()
                    .map(|category| (category.id.as_str(), category))
                    .collect();
                (tax_id.as_str(), by_id)
            })
            .collect();

        for assignment in assignments {
            let Some(categories_by_id) = category_maps.get(assignment.taxonomy_id.as_str()) else {
                continue;
            };
            let Some(&category) = categories_by_id.get(assignment.category_id.as_str()) else {
                continue;
            };

            let weight = assignment.weight as f64 / 100.0;
            let top_level = Self::find_top_level_ancestor_in_map(category, categories_by_id);
            let top_level_ref = CategoryRef {
                id: top_level.id.clone(),
                name: top_level.name.clone(),
            };

            let cat_with_weight = CategoryWithWeight {
                category: category.clone(),
                top_level_category: top_level_ref,
                weight,
            };

            let classifications = result.entry(assignment.asset_id).or_default();
            match assignment.taxonomy_id.as_str() {
                "instrument_type" => classifications.asset_type = Some(category.clone()),
                "risk_category" => classifications.risk_category = Some(category.clone()),
                "asset_classes" => classifications.asset_classes.push(cat_with_weight),
                "industries_gics" => classifications.sectors.push(cat_with_weight),
                "regions" => classifications.regions.push(cat_with_weight),
                _ => {
                    // Custom taxonomies
                    classifications.custom_groups.push(cat_with_weight);
                }
            }
        }

        result
    }

    /// Walk up parent links in O(depth) using the pre-built category index.
    fn find_top_level_ancestor_in_map<'a>(
        category: &'a Category,
        categories_by_id: &HashMap<&str, &'a Category>,
    ) -> &'a Category {
        let mut current = category;
        let mut visited = 0usize;
        while let Some(ref parent_id) = current.parent_id {
            if visited >= categories_by_id.len() {
                break;
            }
            if let Some(&parent) = categories_by_id.get(parent_id.as_str()) {
                current = parent;
                visited += 1;
            } else {
                break;
            }
        }
        current
    }

    /// Find the top-level ancestor of a category (the one with no parent)
    fn find_top_level_ancestor<'a>(
        &self,
        category: &'a Category,
        all_categories: &'a [Category],
    ) -> &'a Category {
        Self::find_top_level_ancestor_static(category, all_categories)
    }

    /// Static version for use in batch method
    fn find_top_level_ancestor_static<'a>(
        category: &'a Category,
        all_categories: &'a [Category],
    ) -> &'a Category {
        match &category.parent_id {
            None => category, // This is already top-level
            Some(parent_id) => {
                // Find the parent category
                if let Some(parent) = all_categories.iter().find(|c| &c.id == parent_id) {
                    Self::find_top_level_ancestor_static(parent, all_categories)
                } else {
                    // Parent not found, return current category as fallback
                    category
                }
            }
        }
    }
}
