//! The category a payee's transactions get when no rule gives one. It is read
//! from the user's own choices on each run; nothing is stored.

use std::collections::HashMap;

use crate::activity_assignments::ActivityTaxonomyAssignment;
use crate::cash_activities::CashActivity;
use crate::payees::ActivityPayees;

/// At least this many choices must agree, and be at least three in four of
/// them, so a payee used for several things is left for the user to choose.
const MIN_AGREEING: usize = 2;

/// Whether these choices are at least three in four of all of them.
fn most_agree(agreeing: usize, total: usize) -> bool {
    agreeing * 4 >= total * 3
}

/// The categories chosen by hand for each payee. The choices for spending,
/// income and saving are counted apart.
#[derive(Default)]
pub(super) struct CategoryVotes<'a> {
    by_payee: HashMap<(&'a str, &'a str), HashMap<&'a str, usize>>,
}

impl<'a> CategoryVotes<'a> {
    /// Rows of merged payees vote for the payee shown.
    pub fn new(
        activities: impl IntoIterator<Item = &'a CashActivity>,
        payees: &'a ActivityPayees,
    ) -> Self {
        let mut by_payee: HashMap<_, HashMap<_, usize>> = HashMap::new();
        for row in activities {
            let Some(payee) = payees.payee(&row.activity.id) else {
                continue;
            };
            for chosen in chosen_by_hand(row) {
                *by_payee
                    .entry((payee.id.as_str(), chosen.taxonomy_id.as_str()))
                    .or_default()
                    .entry(chosen.category_id.as_str())
                    .or_default() += 1;
            }
        }
        Self { by_payee }
    }

    pub fn category_for(&self, payee_id: &str, taxonomy_id: &str) -> Option<&'a str> {
        let votes = self.by_payee.get(&(payee_id, taxonomy_id))?;
        let total: usize = votes.values().sum();
        // Three in four is never a tie.
        votes
            .iter()
            .find(|(_, count)| **count >= MIN_AGREEING && most_agree(**count, total))
            .map(|(category_id, _)| *category_id)
    }
}

/// The categories chosen by hand that a row shows. Single, bulk and confirmed
/// assistant choices count. What a rule, an import, the assistant or an earlier
/// run set does not, so a result never supports itself, and neither does a
/// split row, which has no one category. A category left from before the row
/// changed direction is not shown.
fn chosen_by_hand(row: &CashActivity) -> impl Iterator<Item = &ActivityTaxonomyAssignment> {
    let shown = row.cash_flow_bucket.taxonomy_id();
    row.assignments.iter().filter(move |assignment| {
        row.splits.is_empty()
            && Some(assignment.taxonomy_id.as_str()) == shown
            && assignment.source.eq_ignore_ascii_case("manual")
    })
}

/// Whether the user mostly chooses this category for the merchant when not
/// keeping the one its rule gives. One choice is enough.
pub(super) fn mostly_chosen(
    rows: &[CashActivity],
    of_merchant: impl Fn(&CashActivity) -> bool,
    taxonomy_id: &str,
    category_id: &str,
    rule_category_id: Option<&str>,
) -> bool {
    let (mut agreeing, mut total) = (0, 0);
    for row in rows {
        let choice = chosen_by_hand(row).find(|chosen| {
            chosen.taxonomy_id == taxonomy_id
                && Some(chosen.category_id.as_str()) != rule_category_id
        });
        let Some(choice) = choice.filter(|_| of_merchant(row)) else {
            continue;
        };
        total += 1;
        agreeing += usize::from(choice.category_id == category_id);
    }
    agreeing > 0 && most_agree(agreeing, total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::payees::{testing::MemoryPayees, PayeeMerge};
    use serde_json::json;

    /// A row of a payee, with the category, taxonomy and source of each of its
    /// assignments.
    fn row(id: usize, bucket: &str, assignments: &[(&str, &str, &str)]) -> CashActivity {
        let assignments: Vec<_> = assignments
            .iter()
            .map(|(category, taxonomy, source)| {
                json!({
                    "id": format!("{id}-{category}"), "activityId": id.to_string(),
                    "taxonomyId": taxonomy, "categoryId": category, "weight": 10_000,
                    "source": source, "createdAt": "2026-06-10T12:00:00",
                    "updatedAt": "2026-06-10T12:00:00",
                })
            })
            .collect();
        serde_json::from_value(json!({
            "id": id.to_string(), "accountId": "a", "activityType": "WITHDRAWAL",
            "status": "POSTED", "activityDate": "2026-06-10T12:00:00Z", "currency": "EUR",
            "isUserModified": false, "needsReview": false,
            "createdAt": "2026-06-10T12:00:00Z", "updatedAt": "2026-06-10T12:00:00Z",
            "cashFlowBucket": bucket, "assignments": assignments, "splits": [],
            "netAmount": -1.0, "visibleSpendingAmount": 1.0,
        }))
        .unwrap()
    }

    const SPENDING: &str = "spending_categories";

    async fn payees_of(
        rows: &[CashActivity],
        payee: impl Fn(usize) -> &'static str,
    ) -> ActivityPayees {
        let store = MemoryPayees::default();
        for id in ["cafe", "old-cafe"] {
            store.add_payee(id);
        }
        store.merges.lock().unwrap().push(PayeeMerge {
            source_id: "old-cafe".into(),
            target_id: "cafe".into(),
        });
        for (index, row) in rows.iter().enumerate() {
            store.set_link(&row.activity.id, Some(payee(index)), None, "manual");
        }
        let ids: Vec<String> = rows.iter().map(|row| row.activity.id.clone()).collect();
        ActivityPayees::load(&store, &ids).await.unwrap()
    }

    /// What is learned for spending from rows with these choices, by hand.
    async fn learned(choices: &[&str]) -> Option<String> {
        let rows: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(id, category)| row(id, "spending", &[(*category, SPENDING, "manual")]))
            .collect();
        let payees = payees_of(&rows, |_| "cafe").await;
        CategoryVotes::new(&rows, &payees)
            .category_for("cafe", SPENDING)
            .map(str::to_string)
    }

    #[tokio::test]
    async fn two_choices_that_are_three_in_four_of_them_decide() {
        assert_eq!(learned(&["food"]).await, None);
        assert_eq!(learned(&["food", "food"]).await.as_deref(), Some("food"));
        assert_eq!(learned(&["food", "fun"]).await, None);
        // Most, but not three in four: a payee used for two things.
        assert_eq!(learned(&["food", "fun", "food"]).await, None);
        assert_eq!(learned(&["food", "fun", "food", "food", "fun"]).await, None);
        assert_eq!(
            learned(&["food", "fun", "food", "food"]).await.as_deref(),
            Some("food")
        );
        assert_eq!(learned(&["food", "fun", "food", "fun"]).await, None);
        assert_eq!(learned(&["food", "fun", "food", "pets"]).await, None);
    }

    #[tokio::test]
    async fn only_shown_choices_by_hand_on_unsplit_rows_of_a_payee_vote() {
        let mut rows = vec![
            // The one vote: the others must neither make it two nor outnumber it.
            row(0, "spending", &[("food", SPENDING, "manual")]),
            row(1, "spending", &[("food", SPENDING, "rule")]),
            row(2, "spending", &[("food", SPENDING, "ai")]),
            row(3, "spending", &[("food", SPENDING, "history")]),
            row(4, "spending", &[("food", SPENDING, "import")]),
            row(5, "income", &[("food", SPENDING, "manual")]),
            row(6, "spending", &[("food", SPENDING, "manual")]),
            row(7, "spending", &[("food", SPENDING, "manual")]),
        ];
        rows[6].splits = serde_json::from_value(json!([{
            "id": "s", "activityId": "6", "taxonomyId": SPENDING, "categoryId": "food",
            "amount": "1", "note": null, "sortOrder": 0,
            "createdAt": "2026-06-10T12:00:00", "updatedAt": "2026-06-10T12:00:00",
        }]))
        .unwrap();
        let payees = payees_of(&rows, |id| if id == 7 { "gone" } else { "cafe" }).await;
        let votes = CategoryVotes::new(&rows, &payees);
        assert_eq!(votes.by_payee[&("cafe", SPENDING)]["food"], 1);
        assert_eq!(votes.by_payee.len(), 1);
    }

    /// The rows of a merged payee count with those of the payee shown, and
    /// each direction learns its own category.
    #[tokio::test]
    async fn merged_payees_vote_together_and_directions_apart() {
        let income = "income_sources";
        let rows = vec![
            row(0, "spending", &[("food", SPENDING, "manual")]),
            row(1, "spending", &[("food", SPENDING, "MANUAL")]),
            row(2, "income", &[("refunds", income, "manual")]),
            row(3, "income", &[("refunds", income, "manual")]),
            row(4, "income", &[("refunds", income, "manual")]),
        ];
        let payees = payees_of(&rows, |id| if id % 2 == 0 { "cafe" } else { "old-cafe" }).await;
        let votes = CategoryVotes::new(&rows, &payees);
        assert_eq!(votes.category_for("cafe", SPENDING), Some("food"));
        assert_eq!(votes.category_for("cafe", income), Some("refunds"));
        assert_eq!(votes.category_for("cafe", "savings_categories"), None);
        assert_eq!(votes.category_for("old-cafe", SPENDING), None);
    }
}
