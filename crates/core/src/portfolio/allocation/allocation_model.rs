//! Allocation models for portfolio breakdown by taxonomy.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Allocation breakdown for a single category within a taxonomy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryAllocation {
    /// Category ID (from taxonomy_categories table)
    pub category_id: String,
    /// Display name of the category
    pub category_name: String,
    /// Color for visualization (hex code)
    pub color: String,
    /// Total value in base currency
    pub value: Decimal,
    /// Percentage of total portfolio (0-100)
    pub percentage: Decimal,
    /// Child category allocations (for drill-down). Only populated for rolled-up categories.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub children: Vec<CategoryAllocation>,
    /// True for the synthetic child holding the part of a parent that carries no sub-category
    /// assignment. Consumers should label it after its parent rather than trusting
    /// `category_name`, which is an English fallback.
    #[serde(default)]
    pub is_residual: bool,
}

/// Allocation breakdown for a single taxonomy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomyAllocation {
    /// Taxonomy ID
    pub taxonomy_id: String,
    /// Display name of the taxonomy
    pub taxonomy_name: String,
    /// Taxonomy color for UI
    pub color: String,
    /// Allocations per category, sorted by value descending
    pub categories: Vec<CategoryAllocation>,
}

impl TaxonomyAllocation {
    /// Creates an empty allocation for a taxonomy.
    pub fn empty(taxonomy_id: &str, taxonomy_name: &str, color: &str) -> Self {
        Self {
            taxonomy_id: taxonomy_id.to_string(),
            taxonomy_name: taxonomy_name.to_string(),
            color: color.to_string(),
            categories: Vec::new(),
        }
    }
}

/// Category of the asset classes taxonomy that holds cash.
const CASH_CLASS: &str = "CASH";

impl TaxonomyAllocation {
    /// The asset classes of investments alone: without cash, which the net
    /// worth breakdown lists on its own, and with the shares of what is left.
    pub fn without_cash(mut self) -> Self {
        self.categories
            .retain(|category| category.category_id != CASH_CLASS);
        let total: Decimal = self.categories.iter().map(|category| category.value).sum();
        rescale(&mut self.categories, total);
        self
    }
}

fn rescale(categories: &mut [CategoryAllocation], total: Decimal) {
    for category in categories {
        category.percentage = if total > Decimal::ZERO {
            category.value / total * Decimal::ONE_HUNDRED
        } else {
            Decimal::ZERO
        };
        rescale(&mut category.children, total);
    }
}

/// Complete portfolio allocation breakdown across all taxonomies.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioAllocations {
    /// Asset class allocation (Equity, Debt, Cash, Real Estate, Commodity)
    pub asset_classes: TaxonomyAllocation,
    /// GICS sector allocation (rolled up to top 11 sectors)
    pub sectors: TaxonomyAllocation,
    /// Regional allocation (rolled up to top-level regions)
    pub regions: TaxonomyAllocation,
    /// Risk category allocation (Low, Medium, High, Unknown)
    pub risk_category: TaxonomyAllocation,
    /// Security type allocation (Stock, ETF, Fund, Bond, etc.)
    pub security_types: TaxonomyAllocation,
    /// Custom user-defined taxonomy allocations
    pub custom_groups: Vec<TaxonomyAllocation>,
    /// Total portfolio value in base currency
    pub total_value: Decimal,
}

impl Default for PortfolioAllocations {
    fn default() -> Self {
        Self {
            asset_classes: TaxonomyAllocation::empty("asset_classes", "Asset Classes", "#879a39"),
            sectors: TaxonomyAllocation::empty("industries_gics", "Sectors", "#da702c"),
            regions: TaxonomyAllocation::empty("regions", "Regions", "#8b7ec8"),
            risk_category: TaxonomyAllocation::empty("risk_category", "Risk Category", "#d14d41"),
            security_types: TaxonomyAllocation::empty(
                "instrument_type",
                "Instrument Type",
                "#4385be",
            ),
            custom_groups: Vec::new(),
            total_value: Decimal::ZERO,
        }
    }
}

/// Holdings within an allocation category.
/// Returned by get_holdings_by_allocation for drill-down views.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationHoldings {
    /// Taxonomy ID (e.g., "industries_gics", "asset_classes")
    pub taxonomy_id: String,
    /// Display name of the taxonomy (e.g., "Sectors", "Asset Classes")
    pub taxonomy_name: String,
    /// Category ID within the taxonomy (e.g., "45", "EQUITY")
    pub category_id: String,
    /// Display name of the category (e.g., "Information Technology", "Equity")
    pub category_name: String,
    /// Category color for UI
    pub color: String,
    /// Holdings in this category
    pub holdings: Vec<crate::portfolio::holdings::HoldingSummary>,
    /// Total value of holdings in this category
    pub total_value: Decimal,
    /// Base currency
    pub currency: String,
}

/// A single holding's weighted contribution to one taxonomy category.
/// Split funds can produce multiple rows for the same holding.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoldingAllocationContribution {
    /// Unique row ID for this holding/category contribution.
    pub id: String,
    /// Original holding ID.
    pub holding_id: String,
    /// Asset ID used for navigation. Cash falls back to the holding ID.
    pub asset_id: String,
    pub account_id: String,
    /// Source account IDs for aggregated holdings.
    #[serde(default)]
    pub source_account_ids: Vec<String>,
    pub symbol: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange_mic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_type: Option<crate::assets::InstrumentType>,
    pub holding_type: crate::portfolio::holdings::HoldingType,
    pub quantity: Decimal,
    pub category_id: String,
    pub category_name: String,
    pub category_color: String,
    /// Weighted market value in base currency.
    pub value: Decimal,
}

/// Holding-level category contributions for one taxonomy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxonomyHoldingContributions {
    pub taxonomy_id: String,
    pub taxonomy_name: String,
    pub total_value: Decimal,
    pub currency: String,
    pub contributions: Vec<HoldingAllocationContribution>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn class(id: &str, value: Decimal, children: Vec<CategoryAllocation>) -> CategoryAllocation {
        CategoryAllocation {
            category_id: id.into(),
            category_name: id.into(),
            color: String::new(),
            value,
            percentage: dec!(1),
            children,
            is_residual: false,
        }
    }

    #[test]
    fn investments_by_class_leave_cash_out_and_share_what_is_left() {
        let allocation = |categories| TaxonomyAllocation {
            taxonomy_id: "asset_classes".into(),
            taxonomy_name: String::new(),
            color: String::new(),
            categories,
        };
        let classes = allocation(vec![
            class(
                "EQUITY",
                dec!(300),
                vec![class("STOCKS", dec!(100), vec![])],
            ),
            class("CASH", dec!(500), vec![]),
            class("FIXED_INCOME", dec!(100), vec![]),
        ])
        .without_cash();
        let shares: Vec<_> = classes
            .categories
            .iter()
            .map(|category| (category.category_id.as_str(), category.percentage))
            .collect();
        assert_eq!(shares, [("EQUITY", dec!(75)), ("FIXED_INCOME", dec!(25))]);
        assert_eq!(classes.categories[0].children[0].percentage, dec!(25));

        let only_cash = allocation(vec![class("CASH", dec!(500), vec![])]).without_cash();
        assert!(only_cash.categories.is_empty());
    }
}
