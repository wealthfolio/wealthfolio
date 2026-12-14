//! The latest income and spending of a period.

use std::collections::HashMap;

use rust_decimal::Decimal;
use wealthfolio_core::accounts::is_liability_account_type;
use wealthfolio_core::taxonomies::Category;
use wealthfolio_core::utils::time_utils::activity_date_in_user_timezone;

use super::model::{RecentActivity, RecentCategory};
use crate::activity_classification::{
    activity_abs_amount, classify_activity, decimal_to_f64, SpendingClassification,
};
use crate::budget::service::top_category_id;
use crate::cash_activities::model::CashFlowBucket;
use crate::cash_activities::CashActivity;

const SHOWN: usize = 10;

/// `activities` come newest first. Moves between accounts are left out, except
/// money arriving in a cash account.
pub(super) fn recent_activities(
    activities: &[CashActivity],
    account_types: &HashMap<String, String>,
    meta: &HashMap<String, Category>,
    timezone: &str,
) -> Vec<RecentActivity> {
    activities
        .iter()
        .filter_map(|row| {
            let activity = &row.activity;
            let account_type = account_types.get(&activity.account_id)?;
            let classification = classify_activity(activity, account_type);
            let amount = activity_abs_amount(activity);
            let spending = classification.spending_amount(amount);
            let is_income = classification == SpendingClassification::Income
                || (activity.effective_type() == "TRANSFER_IN"
                    && !is_liability_account_type(account_type));
            if spending.is_zero() && !is_income {
                return None;
            }
            let is_outflow = spending > Decimal::ZERO;
            let category = category_of(row, meta);
            Some(RecentActivity {
                activity_id: activity.id.clone(),
                day: activity_date_in_user_timezone(activity.activity_date, timezone),
                payee: activity
                    .notes
                    .as_deref()
                    .map(str::trim)
                    .filter(|notes| !notes.is_empty())
                    .map(str::to_string),
                amount: decimal_to_f64(amount),
                currency: activity.currency.clone(),
                is_outflow,
                needs_review: activity.needs_review || (is_outflow && category.is_none()),
                category,
            })
        })
        .take(SHOWN)
        .collect()
}

/// The spending category of a row, the largest one when it is split.
fn category_of(row: &CashActivity, meta: &HashMap<String, Category>) -> Option<RecentCategory> {
    if row.cash_flow_bucket != CashFlowBucket::Spending {
        return None;
    }
    let allocation = row
        .effective_allocations()
        .into_iter()
        .max_by_key(|allocation| allocation.amount.abs())?;
    let assigned = meta.get(&allocation.category_id)?;
    let top = meta
        .get(&top_category_id(&assigned.id, meta))
        .unwrap_or(assigned);
    Some(RecentCategory {
        id: top.id.clone(),
        name: top.name.clone(),
        color: Some(top.color.clone()),
        icon: assigned.icon.clone().or_else(|| top.icon.clone()),
    })
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, NaiveDateTime, Utc};
    use serde_json::json;
    use wealthfolio_core::activities::Activity;

    use super::super::categories::tests::category;
    use super::*;
    use crate::activity_assignments::ActivityTaxonomyAssignment;

    fn row(id: &str, account: &str, kind: &str, category: Option<&str>) -> CashActivity {
        let instant: DateTime<Utc> = "2026-05-02T02:00:00Z".parse().unwrap();
        let activity: Activity = serde_json::from_value(json!({
            "id": id,
            "accountId": account,
            "activityType": kind,
            "status": "POSTED",
            "activityDate": instant,
            "amount": "12.5",
            "currency": "USD",
            "notes": "  Corner shop ",
            "isUserModified": false,
            "needsReview": false,
            "createdAt": instant,
            "updatedAt": instant,
        }))
        .unwrap();
        CashActivity {
            activity,
            cash_flow_bucket: match kind {
                "DEPOSIT" => CashFlowBucket::Income,
                "TRANSFER_IN" | "TRANSFER_OUT" => CashFlowBucket::Neutral,
                _ => CashFlowBucket::Spending,
            },
            assignments: category
                .map(|category| ActivityTaxonomyAssignment {
                    id: format!("{id}-{category}"),
                    activity_id: id.into(),
                    taxonomy_id: "spending_categories".into(),
                    category_id: category.into(),
                    weight: 10_000,
                    source: "manual".into(),
                    created_at: NaiveDateTime::default(),
                    updated_at: NaiveDateTime::default(),
                })
                .into_iter()
                .collect(),
            splits: vec![],
            event_id: None,
            transfer_link_status: None,
            net_amount: -12.5,
            net_amount_base: None,
            visible_spending_amount: 12.5,
            cash_balance: None,
            cash_balance_currency: None,
        }
    }

    fn recent(rows: &[CashActivity]) -> Vec<RecentActivity> {
        let account_types = HashMap::from([
            ("cash".to_string(), "CASH".to_string()),
            ("card".to_string(), "CREDIT_CARD".to_string()),
        ]);
        let meta = HashMap::from([
            category("food", "Food", None),
            category("dining", "Dining", Some("food")),
        ]);
        recent_activities(rows, &account_types, &meta, "America/Toronto")
    }

    #[test]
    fn rows_carry_direction_day_payee_and_top_category() {
        let rows = recent(&[
            row("charge", "card", "WITHDRAWAL", Some("dining")),
            row("refund", "card", "CREDIT", Some("food")),
            row("pay", "cash", "DEPOSIT", None),
            row("unknown", "cash", "WITHDRAWAL", None),
        ]);
        let described: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.activity_id.as_str(),
                    row.is_outflow,
                    row.category.as_ref().map(|category| category.name.as_str()),
                    row.needs_review,
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                ("charge", true, Some("Food"), false),
                ("refund", false, Some("Food"), false),
                ("pay", false, None, false),
                ("unknown", true, None, true),
            ]
        );
        assert_eq!(rows[0].payee.as_deref(), Some("Corner shop"));
        assert_eq!(rows[0].amount, 12.5);
        // 2 a.m. in UTC is still the evening before in Toronto.
        assert_eq!(rows[0].day.to_string(), "2026-05-01");
    }

    #[test]
    fn card_payments_are_left_out_and_ten_rows_shown() {
        let payment = row("payment", "card", "TRANSFER_IN", None);
        assert!(recent(&[payment]).is_empty());
        let many: Vec<_> = (0..14)
            .map(|index| row(&index.to_string(), "cash", "WITHDRAWAL", None))
            .collect();
        assert_eq!(recent(&many).len(), SHOWN);
    }
}
