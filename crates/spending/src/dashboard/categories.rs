//! Where the money went: spending by top-level category, and by budget group.

use std::collections::HashMap;

use wealthfolio_core::taxonomies::Category;

use super::model::{
    CategoryAmount, CategoryGroup, SpendingCategoryKind, SpendingDistribution, SpendingGroupKind,
};
use crate::analytics::CategoryBreakdownRow;
use crate::budget::service::top_category_id;
use crate::budget::BudgetGroupRow;

pub(super) const SPENDING_TAXONOMY: &str = "spending_categories";
pub(super) const UNCATEGORIZED: &str = "__uncategorized__";
const SAVINGS: &str = "__savings__";
const SAVINGS_COLOR: &str = "#6B8E54";
const OTHER: &str = "__other__";
/// Spending beyond the listed categories smaller than this is rounding.
const REMAINDER_FLOOR: f64 = 0.01;

/// Sums a breakdown by top-level category as (amount, transactions).
pub(super) fn by_top_category(
    breakdown: &[CategoryBreakdownRow],
    meta: &HashMap<String, Category>,
) -> HashMap<String, (f64, usize)> {
    let mut totals: HashMap<String, (f64, usize)> = HashMap::new();
    for row in breakdown {
        let total = totals
            .entry(top_category_id(&row.category_id, meta))
            .or_default();
        total.0 += row.amount;
        total.1 += row.count;
    }
    totals
}

/// Splits `spent` by category and lists `saved` beside it, so money set aside
/// doesn't read as nothing having happened.
pub(super) fn distribution(
    breakdown: &[CategoryBreakdownRow],
    spent: f64,
    saved: f64,
    meta: &HashMap<String, Category>,
    group_rows: &[BudgetGroupRow],
) -> SpendingDistribution {
    let total = spent + saved;
    let mut categories: Vec<CategoryAmount> = by_top_category(breakdown, meta)
        .into_iter()
        .map(|(id, (amount, count))| category_amount(id, amount, count, total, meta))
        .collect();
    if saved > 0.0 {
        categories.push(CategoryAmount {
            kind: SpendingCategoryKind::Savings,
            category_id: SAVINGS.into(),
            name: String::new(),
            color: Some(SAVINGS_COLOR.into()),
            icon: None,
            amount: saved,
            share: share(saved, total),
            transaction_count: 0,
        });
    }
    categories.retain(|category| category.amount > 0.0);
    if categories.is_empty() || total <= 0.0 {
        return SpendingDistribution::default();
    }
    sort_largest_first(&mut categories);

    // What the breakdown doesn't account for still has to add up to the total.
    let listed: f64 = categories.iter().map(|category| category.amount).sum();
    if total - listed > REMAINDER_FLOOR {
        categories.push(category_amount(
            UNCATEGORIZED.into(),
            total - listed,
            0,
            total,
            meta,
        ));
    }
    SpendingDistribution {
        total,
        groups: grouped(&categories, total, group_rows),
        categories,
    }
}

fn share(amount: f64, total: f64) -> f64 {
    if total > 0.0 {
        amount / total
    } else {
        0.0
    }
}

fn category_amount(
    id: String,
    amount: f64,
    transaction_count: usize,
    total: f64,
    meta: &HashMap<String, Category>,
) -> CategoryAmount {
    let known = meta.get(&id);
    let is_uncategorized = id == UNCATEGORIZED;
    CategoryAmount {
        kind: if is_uncategorized {
            SpendingCategoryKind::Uncategorized
        } else {
            SpendingCategoryKind::Category
        },
        name: match known {
            Some(category) => category.name.clone(),
            None if is_uncategorized => String::new(),
            None => id.clone(),
        },
        color: known.map(|category| category.color.clone()),
        icon: known.and_then(|category| category.icon.clone()),
        amount,
        share: share(amount, total),
        transaction_count,
        category_id: id,
    }
}

fn sort_largest_first(categories: &mut [CategoryAmount]) {
    categories.sort_by(|a, b| {
        b.amount
            .total_cmp(&a.amount)
            .then_with(|| a.category_id.cmp(&b.category_id))
    });
}

/// Lists the categories under their budget groups, in the user's order. What
/// belongs to none goes under the "Other" system group.
fn grouped(
    categories: &[CategoryAmount],
    total: f64,
    group_rows: &[BudgetGroupRow],
) -> Vec<CategoryGroup> {
    // A savings category may share an id with a spending one.
    let group_of: HashMap<&str, usize> = group_rows
        .iter()
        .enumerate()
        .flat_map(|(index, row)| {
            row.categories
                .iter()
                .filter(|category| category.taxonomy_id == SPENDING_TAXONOMY)
                .map(move |category| (category.category_id.as_str(), index))
        })
        .collect();
    if !categories
        .iter()
        .any(|category| group_of.contains_key(category.category_id.as_str()))
    {
        return Vec::new();
    }
    let empty_group = |kind, id: &str, name: &str, color: Option<String>| CategoryGroup {
        kind,
        id: id.into(),
        name: name.into(),
        color,
        amount: 0.0,
        share: 0.0,
        categories: Vec::new(),
    };
    let mut groups: Vec<CategoryGroup> = group_rows
        .iter()
        .map(|row| {
            let group = &row.group;
            empty_group(
                SpendingGroupKind::Budget,
                &group.id,
                &group.name,
                group.color.clone(),
            )
        })
        .collect();
    let mut other = group_rows
        .iter()
        .position(|row| row.group.key == "other")
        .or_else(|| {
            group_rows
                .iter()
                .position(|row| row.group.name.eq_ignore_ascii_case("other"))
        });
    for category in categories {
        let index = if category.kind == SpendingCategoryKind::Savings {
            groups.push(empty_group(
                SpendingGroupKind::Savings,
                SAVINGS,
                "",
                Some(SAVINGS_COLOR.into()),
            ));
            groups.len() - 1
        } else if let Some(index) = group_of.get(category.category_id.as_str()) {
            *index
        } else {
            *other.get_or_insert_with(|| {
                groups.push(empty_group(SpendingGroupKind::Other, OTHER, "", None));
                groups.len() - 1
            })
        };
        groups[index].amount += category.amount;
        groups[index].categories.push(category.clone());
    }
    groups.retain(|group| group.amount > 0.0);
    for group in &mut groups {
        group.share = share(group.amount, total);
        // Uncategorized is a row to act on, not one to rank.
        group
            .categories
            .sort_by_key(|category| category.kind == SpendingCategoryKind::Uncategorized);
    }
    groups
}

#[cfg(test)]
pub(super) mod tests {
    use chrono::NaiveDateTime;

    use super::*;
    use crate::budget::{BudgetCategoryRow, BudgetGroup};

    pub(in crate::dashboard) fn category(
        id: &str,
        name: &str,
        parent: Option<&str>,
    ) -> (String, Category) {
        let category = Category {
            id: id.into(),
            taxonomy_id: SPENDING_TAXONOMY.into(),
            parent_id: parent.map(str::to_string),
            name: name.into(),
            key: id.into(),
            color: format!("#{id}"),
            icon: None,
            description: None,
            sort_order: 0,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
        };
        (id.into(), category)
    }

    pub(in crate::dashboard) fn spent(id: &str, amount: f64, count: usize) -> CategoryBreakdownRow {
        CategoryBreakdownRow {
            taxonomy_id: SPENDING_TAXONOMY.into(),
            category_id: id.into(),
            amount,
            count,
        }
    }

    pub(in crate::dashboard) fn group(
        id: &str,
        key: &str,
        categories: &[(&str, f64)],
    ) -> BudgetGroupRow {
        BudgetGroupRow {
            group: BudgetGroup {
                id: id.into(),
                name: id.into(),
                key: key.into(),
                color: None,
                icon: None,
                sort_order: 0,
                is_system: true,
                created_at: NaiveDateTime::default(),
                updated_at: NaiveDateTime::default(),
            },
            category_target_total: 0.0,
            buffer: 0.0,
            planned_total: 0.0,
            actual: 0.0,
            rollover_in: 0.0,
            rollover_out: 0.0,
            remaining: 0.0,
            overspent: false,
            rollover_enabled: false,
            savings_target_total: 0.0,
            savings_actual: 0.0,
            categories: categories
                .iter()
                .map(|(category_id, target)| BudgetCategoryRow {
                    taxonomy_id: SPENDING_TAXONOMY.into(),
                    category_id: category_id.to_string(),
                    group_id: Some(id.into()),
                    parent_id: None,
                    name: category_id.to_string(),
                    color: None,
                    icon: None,
                    target: *target,
                    actual: 0.0,
                    rollover_in: 0.0,
                    rollover_out: 0.0,
                    remaining: 0.0,
                    overspent: false,
                    has_default_target: true,
                    has_month_override: false,
                    rollover_enabled: false,
                })
                .collect(),
        }
    }

    fn meta() -> HashMap<String, Category> {
        HashMap::from([
            category("food", "Food", None),
            category("groceries", "Groceries", Some("food")),
            category("dining", "Dining", Some("food")),
            category("home", "Home", None),
        ])
    }

    fn describe(categories: &[CategoryAmount]) -> Vec<(&str, f64)> {
        categories
            .iter()
            .map(|category| (category.category_id.as_str(), category.amount))
            .collect()
    }

    #[test]
    fn subcategories_roll_up_and_savings_are_listed() {
        let rows = [
            spent("groceries", 60.0, 3),
            spent("dining", 40.0, 2),
            spent("home", 50.0, 1),
            spent("gone", 10.0, 1),
            spent("refunded", -5.0, 1),
        ];
        let result = distribution(&rows, 155.0, 45.0, &meta(), &[]);
        assert_eq!(result.total, 200.0);
        assert_eq!(
            describe(&result.categories),
            [
                ("food", 100.0),
                ("home", 50.0),
                (SAVINGS, 45.0),
                ("gone", 10.0)
            ]
        );
        assert_eq!(result.categories[0].share, 0.5);
        assert_eq!(result.categories[0].transaction_count, 5);
        // A deleted category is still named by something.
        assert_eq!(result.categories[3].name, "gone");
        assert!(result.groups.is_empty());
        assert_eq!(
            distribution(&[], 0.0, 0.0, &meta(), &[]),
            SpendingDistribution::default()
        );
    }

    #[test]
    fn budget_groups_hold_their_categories_and_other_takes_the_rest() {
        let rows = [
            spent("groceries", 100.0, 3),
            spent(UNCATEGORIZED, 70.0, 4),
            spent("home", 30.0, 1),
        ];
        let budget = [
            group("needs", "needs", &[("food", 0.0)]),
            group("wants", "wants", &[("travel", 0.0)]),
            group("rest", "other", &[]),
        ];
        let result = distribution(&rows, 200.0, 20.0, &meta(), &budget);
        let groups: Vec<_> = result
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group.kind, describe(&group.categories)))
            .collect();
        assert_eq!(
            groups,
            [
                ("needs", SpendingGroupKind::Budget, vec![("food", 100.0)]),
                (
                    "rest",
                    SpendingGroupKind::Budget,
                    vec![("home", 30.0), (UNCATEGORIZED, 70.0)]
                ),
                (SAVINGS, SpendingGroupKind::Savings, vec![(SAVINGS, 20.0)]),
            ]
        );
        // Without an "Other" group, one is made.
        let result = distribution(&rows, 200.0, 0.0, &meta(), &budget[..1]);
        assert_eq!(result.groups[1].kind, SpendingGroupKind::Other);
        assert_eq!(result.groups[1].amount, 100.0);
    }

    #[test]
    fn spending_missing_from_the_breakdown_is_uncategorized() {
        let result = distribution(&[spent("home", 30.0, 1)], 50.0, 0.0, &meta(), &[]);
        assert_eq!(
            describe(&result.categories),
            [("home", 30.0), (UNCATEGORIZED, 20.0)]
        );
        let exact = distribution(&[spent("home", 49.995, 1)], 50.0, 0.0, &meta(), &[]);
        assert_eq!(exact.categories.len(), 1);
    }
}
