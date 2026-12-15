//! Recurring payments: subscriptions and bills the user saved, series found
//! that they haven't decided about, and reviewed decisions about them.

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use crate::tools::spending_payees::spending_available;
use crate::tools::spending_reads::{context, execution_error, timezone};
use crate::tools::{check_review_id, review_id};
use chrono::{Datelike, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use wealthfolio_core::utils::time_utils::{activity_date_in_tz, parse_user_timezone_or_default};
use wealthfolio_spending::recurring::{
    NewSubscription, PaymentDirection, SubscriptionService, SubscriptionStatus, SubscriptionView,
    SubscriptionsOverview, UpdateSubscription,
};

fn invalid(message: &str) -> AgentToolError {
    AgentToolError::InvalidInput(message.to_string())
}

fn subscription_service(
    env: &dyn AgentEnvironment,
) -> Result<Arc<SubscriptionService>, AgentToolError> {
    env.subscription_service().ok_or_else(|| {
        AgentToolError::ExecutionFailed(
            "Recurring payments are not available in this environment".into(),
        )
    })
}

/// Today in the user's time zone, and the overview as of then.
async fn overview(
    env: &dyn AgentEnvironment,
) -> Result<(NaiveDate, SubscriptionsOverview), AgentToolError> {
    let service = subscription_service(env)?;
    let timezone = timezone(env)?;
    let as_of = activity_date_in_tz(Utc::now(), parse_user_timezone_or_default(&timezone));
    let overview = service
        .overview_at(&env.base_currency(), &timezone, as_of)
        .await
        .map_err(execution_error)?;
    Ok((as_of, overview))
}

/// The dates still due this month: from the next one on, as
/// `thisMonth.left` counts them. Due dates start at the first of the month,
/// so the raw list also holds those already paid.
fn still_due_this_month(view: &SubscriptionView, as_of: NaiveDate) -> Vec<NaiveDate> {
    let Some(next) = view.next_date else {
        return Vec::new();
    };
    view.due_dates
        .iter()
        .copied()
        .filter(|date| {
            *date >= next && date.year() == as_of.year() && date.month() == as_of.month()
        })
        .collect()
}

/// What a model needs of a subscription: no payment history, no year of
/// due dates.
fn subscription_row(view: &SubscriptionView, as_of: NaiveDate) -> Value {
    let s = &view.subscription;
    let price_changes = &view.price_changes[view.price_changes.len().saturating_sub(3)..];
    json!({
        "id": s.id, "payee": {"id": view.payee.id, "name": view.payee.name},
        "direction": s.direction, "status": s.status, "currency": s.currency,
        "cadence": s.cadence, "expectedAmount": s.expected_amount, "varies": s.varies,
        "nextDate": view.next_date,
        "lastPayment": view.last_payment.as_ref().map(|p| json!({"date": p.date, "amount": p.amount})),
        "late": view.late, "newAmount": view.new_amount, "priceChanges": price_changes,
        "yearlyAmount": view.yearly_amount, "categoryId": view.category_id,
        "stillDueThisMonth": still_due_this_month(view, as_of),
    })
}

fn overview_content(context: Value, as_of: NaiveDate, overview: &SubscriptionsOverview) -> Value {
    let proposals: Vec<Value> = overview
        .proposals
        .iter()
        .map(|p| {
            json!({"payee": {"id": p.payee.id, "name": p.payee.name}, "direction": p.direction,
                "currency": p.currency, "cadence": p.cadence, "anchorDate": p.anchor_date,
                "expectedAmount": p.expected_amount, "nextDate": p.next_date,
                "paymentCount": p.payments.len()})
        })
        .collect();
    json!({
        "context": context, "currency": overview.currency, "asOf": as_of,
        "totals": overview.totals,
        "subscriptions": overview.subscriptions.iter().map(|v| subscription_row(v, as_of)).collect::<Vec<_>>(),
        "proposals": proposals,
    })
}

pub struct GetRecurringPayments;

#[async_trait::async_trait]
impl AgentTool for GetRecurringPayments {
    fn name(&self) -> &'static str {
        "get_recurring_payments"
    }
    fn description(&self) -> &'static str {
        "Read recurring payments: the subscriptions and bills the user saved (active, paused, cancelled), and proposals, series found in Spending transactions that the user hasn't confirmed. Never call a proposal a subscription. Amounts are in each subscription's own currency. totals count active ones only, per direction; their base-currency monthly, yearly and thisMonth {paid,left} are null when an exchange rate is missing, while byCurrency stays native. stillDueThisMonth lists the dates still expected this month. late.imported:false means the payment may just not be imported yet. newAmount is a price the last payments agree on; priceChanges are the last three changes."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{}})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        if args.as_object().is_some_and(|args| !args.is_empty()) {
            return Err(invalid("get_recurring_payments takes no arguments"));
        }
        let context = context(env.as_ref()).await?;
        if !spending_available(&context) {
            return Ok(AgentToolResult {
                content: json!({"context":context,"currency":env.base_currency(),"totals":[],"subscriptions":[],"proposals":[]}),
            });
        }
        let (as_of, overview) = overview(env.as_ref()).await?;
        Ok(AgentToolResult {
            content: overview_content(context, as_of, &overview),
        })
    }
}

// ============================================================================
// prepare_recurring_payment_change / commit_recurring_payment_change
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChangeArgs {
    /// A proposal, by its payee, direction and currency, and by its anchor
    /// date and amount when the payee has several of those.
    payee_id: Option<String>,
    direction: Option<PaymentDirection>,
    currency: Option<String>,
    anchor_date: Option<NaiveDate>,
    expected_amount: Option<Decimal>,
    decision: Option<String>,
    /// A saved subscription.
    subscription_id: Option<String>,
    status: Option<SubscriptionStatus>,
    #[serde(default)]
    accept_new_amount: bool,
}

/// A reviewed decision about a proposal, or a change of a saved one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum RecurringChange {
    Decide(NewSubscription),
    Update {
        subscription_id: String,
        patch: UpdateSubscription,
        /// The status and price the change was reviewed against.
        current_status: SubscriptionStatus,
        current_amount: Decimal,
    },
}

impl RecurringChange {
    /// Its `reviewId`. Payment IDs are hashed in their order: the commit's
    /// recheck refuses them in another.
    fn review_id(&self) -> String {
        review_id(self)
    }
}

/// The change a commit was given, refused unless it is the one reviewed.
fn reviewed_change(args: Value) -> Result<RecurringChange, AgentToolError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Args {
        change: RecurringChange,
        review_id: Option<String>,
    }
    let invalid_change = |_| invalid("Invalid recurring payment change");
    let Args { change, review_id } = serde_json::from_value(args).map_err(invalid_change)?;
    check_review_id(change.review_id(), review_id.as_deref())?;
    // Amounts are hashed as JSON numbers; read the change back from the same
    // JSON, so a decimal finer than that number isn't what gets saved.
    serde_json::to_value(&change)
        .and_then(serde_json::from_value)
        .map_err(invalid_change)
}

/// The request a reviewed change came from, to review it again.
fn change_args(change: &RecurringChange) -> Result<ChangeArgs, AgentToolError> {
    Ok(match change {
        RecurringChange::Decide(decision) => ChangeArgs {
            payee_id: Some(decision.payee_id.clone()),
            direction: Some(decision.direction),
            currency: Some(decision.currency.clone()),
            anchor_date: Some(decision.anchor_date),
            expected_amount: Some(decision.expected_amount),
            decision: Some(
                match decision.status {
                    SubscriptionStatus::Active => "confirm",
                    SubscriptionStatus::Dismissed => "dismiss",
                    _ => return Err(invalid("Invalid recurring payment change")),
                }
                .to_string(),
            ),
            subscription_id: None,
            status: None,
            accept_new_amount: false,
        },
        RecurringChange::Update {
            subscription_id,
            patch,
            ..
        } => ChangeArgs {
            payee_id: None,
            direction: None,
            currency: None,
            anchor_date: None,
            expected_amount: None,
            decision: None,
            subscription_id: Some(subscription_id.clone()),
            status: patch.status,
            accept_new_amount: patch.expected_amount.is_some(),
        },
    })
}

/// Refuses a change that isn't what reviewing it now gives: the payment
/// changed since the review, or the change was edited after it.
fn recheck(
    overview: &SubscriptionsOverview,
    change: &RecurringChange,
) -> Result<(), AgentToolError> {
    let stale =
        || invalid("This recurring payment changed since the review; prepare the change again");
    let (current, _) = review_change(overview, change_args(change)?).map_err(|_| stale())?;
    let as_json = |change: &RecurringChange| serde_json::to_value(change).ok();
    if as_json(&current) != as_json(change) || as_json(change).is_none() {
        return Err(stale());
    }
    Ok(())
}

/// The reviewed change, and what a reviewer needs to see of it: a summary,
/// the payee and next date, a saved one's currency, and a proposal's payment
/// count.
fn review_change(
    overview: &SubscriptionsOverview,
    args: ChangeArgs,
) -> Result<(RecurringChange, Value), AgentToolError> {
    if let Some(id) = args.subscription_id {
        if args.payee_id.is_some() || args.decision.is_some() {
            return Err(invalid(
                "Give subscriptionId for a saved one, or payeeId with decision for a proposal",
            ));
        }
        let view = overview
            .subscriptions
            .iter()
            .chain(&overview.dismissed)
            .find(|view| view.subscription.id == id)
            .ok_or_else(|| {
                invalid("Unknown subscription ID; use one from get_recurring_payments")
            })?;
        let expected_amount = if args.accept_new_amount {
            Some(
                view.new_amount
                    .ok_or_else(|| invalid("This subscription has no new price to accept"))?,
            )
        } else {
            None
        };
        if args.status.is_none() && expected_amount.is_none() {
            return Err(invalid("Give a status or acceptNewAmount:true"));
        }
        let summary = format!(
            "{}: {}{}",
            view.payee.name,
            args.status
                .map(|s| format!("status {}", s.as_str()))
                .unwrap_or_default(),
            expected_amount
                .map(|amount| format!(" new price {amount} {}", view.subscription.currency))
                .unwrap_or_default()
        );
        return Ok((
            RecurringChange::Update {
                subscription_id: id,
                patch: UpdateSubscription {
                    status: args.status,
                    expected_amount,
                    ..UpdateSubscription::default()
                },
                current_status: view.subscription.status,
                current_amount: view.subscription.expected_amount,
            },
            json!({"summary": summary, "payee": {"id": view.payee.id, "name": view.payee.name},
                "direction": view.subscription.direction, "cadence": view.subscription.cadence,
                "currency": view.subscription.currency, "nextDate": view.next_date}),
        ));
    }
    let (Some(payee_id), Some(decision)) = (args.payee_id, args.decision) else {
        return Err(invalid(
            "Give subscriptionId for a saved one, or payeeId with decision for a proposal",
        ));
    };
    let status = match decision.as_str() {
        "confirm" => SubscriptionStatus::Active,
        "dismiss" => SubscriptionStatus::Dismissed,
        _ => return Err(invalid("decision must be confirm or dismiss")),
    };
    let matches: Vec<_> = overview
        .proposals
        .iter()
        .filter(|p| {
            p.payee.id == payee_id
                && args.direction.is_none_or(|d| d == p.direction)
                && args.currency.as_deref().is_none_or(|c| c == p.currency)
                && args.anchor_date.is_none_or(|d| d == p.anchor_date)
                && args.expected_amount.is_none_or(|a| a == p.expected_amount)
        })
        .collect();
    let [proposal] = matches.as_slice() else {
        return Err(invalid(if matches.is_empty() {
            "No proposal for that payee; use one from get_recurring_payments"
        } else {
            "Several proposals for that payee; give direction, currency, anchorDate and expectedAmount"
        }));
    };
    let summary = format!(
        "{} {} {} {}: {}",
        proposal.payee.name,
        proposal.cadence.as_str(),
        proposal.expected_amount,
        proposal.currency,
        decision
    );
    Ok((
        RecurringChange::Decide(NewSubscription {
            payee_id: proposal.payee.id.clone(),
            direction: proposal.direction,
            currency: proposal.currency.clone(),
            cadence: proposal.cadence,
            anchor_date: proposal.anchor_date,
            expected_amount: proposal.expected_amount,
            status,
            // What is confirmed keeps the payments it was found from, as on
            // the Recurring page; a dismissed series keeps none.
            activity_ids: if status == SubscriptionStatus::Active {
                proposal
                    .payments
                    .iter()
                    .map(|p| p.activity_id.clone())
                    .collect()
            } else {
                Vec::new()
            },
            varies: false,
        }),
        json!({"summary": summary, "payee": {"id": proposal.payee.id, "name": proposal.payee.name},
            "nextDate": proposal.next_date, "paymentCount": proposal.payments.len()}),
    ))
}

pub struct PrepareRecurringPaymentChange;

#[async_trait::async_trait]
impl AgentTool for PrepareRecurringPaymentChange {
    fn name(&self) -> &'static str {
        "prepare_recurring_payment_change"
    }
    fn description(&self) -> &'static str {
        "Review a decision about recurring payments, from get_recurring_payments. For a proposal: payeeId and decision confirm (save it as an active subscription) or dismiss (it isn't one); add direction, currency, anchorDate and expectedAmount, copied from the proposal, when the payee has several. For a saved subscription: subscriptionId with status (active, paused, cancelled, dismissed) and/or acceptNewAmount:true to take its newAmount as the price. Returns the change and its reviewId for commit_recurring_payment_change. No writes."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "payeeId":{"type":"string"},
            "direction":{"type":"string","enum":["outflow","inflow"]},
            "currency":{"type":"string"},
            "anchorDate":{"type":"string","description":"YYYY-MM-DD, the proposal's anchorDate."},
            "expectedAmount":{"type":"number","description":"The proposal's expectedAmount."},
            "decision":{"type":"string","enum":["confirm","dismiss"]},
            "subscriptionId":{"type":"string"},
            "status":{"type":"string","enum":["active","paused","cancelled","dismissed"]},
            "acceptNewAmount":{"type":"boolean"}
        }})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"recurringChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: ChangeArgs = serde_json::from_value(args)
            .map_err(|_| invalid("Invalid recurring payment change"))?;
        if !spending_available(&context(env.as_ref()).await?) {
            return Err(invalid("Spending is off or has no accounts"));
        }
        let (_, overview) = overview(env.as_ref()).await?;
        let (change, mut details) = review_change(&overview, args)?;
        details["reviewId"] = json!(change.review_id());
        details["change"] = json!(change);
        Ok(AgentToolResult { content: details })
    }
}

pub struct CommitRecurringPaymentChange;

#[async_trait::async_trait]
impl AgentTool for CommitRecurringPaymentChange {
    fn name(&self) -> &'static str {
        "commit_recurring_payment_change"
    }
    fn description(&self) -> &'static str {
        "MUTATES data. Apply the change from prepare_recurring_payment_change with its reviewId, both copied unchanged, as the app's Recurring page does. Refused when the change differs from the one reviewed, or the payment changed since the review; prepare again then."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{"change":{"type":"object",
            "description":"Copy change from prepare_recurring_payment_change unchanged."},
            "reviewId":{"type":"string","description":"The reviewId prepare_recurring_payment_change returned with this change."}},"required":["change","reviewId"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead, AgentScope::SpendingWrite]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"recurringChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let change = reviewed_change(args)?;
        if !spending_available(&context(env.as_ref()).await?) {
            return Err(invalid("Spending is off or has no accounts"));
        }
        let (_, current) = overview(env.as_ref()).await?;
        recheck(&current, &change)?;
        let service = subscription_service(env.as_ref())?;
        let saved = match change {
            RecurringChange::Decide(decision) => {
                service.decide(decision).await.map_err(execution_error)?
            }
            RecurringChange::Update {
                subscription_id,
                patch,
                ..
            } => service
                .update(&subscription_id, patch, &timezone(env.as_ref())?)
                .await
                .map_err(execution_error)?,
        };
        Ok(AgentToolResult {
            content: json!({"subscriptionId":saved.id,"status":saved.status,"expectedAmount":saved.expected_amount,"draftStatus":"applied"}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wealthfolio_spending::payees::PayeeSummary;
    use wealthfolio_spending::recurring::{
        Cadence, PriceChange, SeriesPayment, Subscription, SubscriptionProposal,
    };

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn payee(id: &str, name: &str) -> PayeeSummary {
        PayeeSummary {
            id: id.into(),
            name: name.into(),
            brand_key: None,
            brand_logo: None,
            icon: None,
            color: None,
        }
    }

    fn view(next: Option<&str>, due: &[&str]) -> SubscriptionView {
        SubscriptionView {
            subscription: Subscription {
                id: "s-1".into(),
                payee_id: "p-netflix".into(),
                direction: PaymentDirection::Outflow,
                currency: "USD".into(),
                cadence: Cadence::Weekly,
                anchor_date: date("2026-12-01"),
                expected_amount: Decimal::new(1599, 2),
                status: SubscriptionStatus::Active,
                created_at: Utc::now(),
                updated_at: Utc::now(),
                varies: false,
            },
            payee: payee("p-netflix", "Netflix"),
            next_date: next.map(date),
            last_payment: Some(SeriesPayment {
                activity_id: "a-1".into(),
                date: date("2026-12-01"),
                amount: Decimal::new(1599, 2),
            }),
            late: None,
            new_amount: Some(Decimal::new(1799, 2)),
            duplicate_ids: Vec::new(),
            payments: vec![SeriesPayment {
                activity_id: "a-1".into(),
                date: date("2026-12-01"),
                amount: Decimal::new(1599, 2),
            }],
            price_changes: (0..5)
                .map(|i| PriceChange {
                    date: date("2026-01-01"),
                    from: Decimal::from(i),
                    to: Decimal::from(i + 1),
                })
                .collect(),
            yearly_amount: Decimal::from(200),
            category_id: None,
            due_dates: due.iter().map(|d| date(d)).collect(),
        }
    }

    #[test]
    fn still_due_leaves_out_paid_dates_and_later_months() {
        let view = view(
            Some("2026-12-15"),
            &[
                "2026-12-01",
                "2026-12-08",
                "2026-12-15",
                "2026-12-22",
                "2027-01-05",
            ],
        );
        assert_eq!(
            still_due_this_month(&view, date("2026-12-10")),
            [date("2026-12-15"), date("2026-12-22")]
        );
    }

    #[test]
    fn rows_drop_payment_history_and_keep_the_last_three_price_changes() {
        let row = subscription_row(&view(Some("2026-12-15"), &[]), date("2026-12-10"));
        assert!(row.get("payments").is_none());
        assert!(row.get("dueDates").is_none());
        assert_eq!(row["priceChanges"].as_array().unwrap().len(), 3);
        assert_eq!(row["priceChanges"][2]["to"].as_f64(), Some(5.0));
        assert_eq!(row["payee"]["name"], "Netflix");
    }

    fn overview_with_proposal() -> SubscriptionsOverview {
        SubscriptionsOverview {
            currency: "USD".into(),
            subscriptions: vec![view(Some("2026-12-15"), &[])],
            proposals: vec![SubscriptionProposal {
                payee: payee("p-gym", "Gym"),
                direction: PaymentDirection::Outflow,
                currency: "USD".into(),
                cadence: Cadence::Monthly,
                anchor_date: date("2026-11-03"),
                expected_amount: Decimal::from(40),
                next_date: date("2027-01-03"),
                payments: vec![SeriesPayment {
                    activity_id: "a-gym".into(),
                    date: date("2026-12-03"),
                    amount: Decimal::from(40),
                }],
            }],
            ..SubscriptionsOverview::default()
        }
    }

    fn args(json: Value) -> ChangeArgs {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_confirmed_proposal_keeps_its_payments() {
        let (change, _) = review_change(
            &overview_with_proposal(),
            args(json!({"payeeId":"p-gym","decision":"confirm"})),
        )
        .unwrap();
        let RecurringChange::Decide(decision) = change else {
            panic!("expected a decision");
        };
        assert_eq!(decision.status, SubscriptionStatus::Active);
        assert_eq!(decision.activity_ids, ["a-gym"]);
        assert!(review_change(
            &overview_with_proposal(),
            args(json!({"payeeId":"p-none","decision":"confirm"}))
        )
        .is_err());
    }

    #[test]
    fn a_dismissed_proposal_keeps_no_payments() {
        let (change, _) = review_change(
            &overview_with_proposal(),
            args(json!({"payeeId":"p-gym","decision":"dismiss"})),
        )
        .unwrap();
        let RecurringChange::Decide(decision) = change else {
            panic!("expected a decision");
        };
        assert_eq!(decision.status, SubscriptionStatus::Dismissed);
        assert!(decision.activity_ids.is_empty());
    }

    /// The gym proposal and a yearly one of the same payee, direction and
    /// currency at another price.
    fn overview_with_two_proposals() -> SubscriptionsOverview {
        let mut overview = overview_with_proposal();
        let mut yearly = overview.proposals[0].clone();
        yearly.cadence = Cadence::Yearly;
        yearly.anchor_date = date("2026-02-11");
        yearly.expected_amount = Decimal::new(12999, 2);
        yearly.payments[0].activity_id = "a-gym-yearly".into();
        overview.proposals.push(yearly);
        overview
    }

    #[test]
    fn proposals_of_one_payee_are_told_apart_by_anchor_date_and_amount() {
        let overview = overview_with_two_proposals();
        assert!(review_change(
            &overview,
            args(json!({"payeeId":"p-gym","direction":"outflow","currency":"USD","decision":"confirm"}))
        )
        .is_err());
        let (change, details) = review_change(
            &overview,
            args(json!({"payeeId":"p-gym","anchorDate":"2026-02-11","expectedAmount":129.99,"decision":"confirm"})),
        )
        .unwrap();
        let RecurringChange::Decide(decision) = &change else {
            panic!("expected a decision");
        };
        assert_eq!(decision.activity_ids, ["a-gym-yearly"]);
        assert_eq!(details["payee"]["name"], "Gym");
        assert_eq!(details["paymentCount"], 1);
        // The commit's recheck finds the same one again, after the JSON trip.
        let json = serde_json::to_value(&change).unwrap();
        assert!(rechecked(&overview, json));
        // The read gives what the selector needs.
        let content = overview_content(json!({}), date("2026-12-10"), &overview);
        assert_eq!(content["proposals"][1]["anchorDate"], "2026-02-11");
    }

    #[test]
    fn accepting_a_new_price_takes_the_one_found() {
        let (change, _) = review_change(
            &overview_with_proposal(),
            args(json!({"subscriptionId":"s-1","acceptNewAmount":true})),
        )
        .unwrap();
        let RecurringChange::Update { patch, .. } = &change else {
            panic!("expected an update");
        };
        assert_eq!(patch.expected_amount, Some(Decimal::new(1799, 2)));
        assert_eq!(patch.status, None);
        assert!(review_change(
            &overview_with_proposal(),
            args(json!({"subscriptionId":"s-1"}))
        )
        .is_err());
        // The change round-trips through the commit's input.
        let json = serde_json::to_value(&change).unwrap();
        let back = serde_json::from_value::<RecurringChange>(json).unwrap();
        recheck(&overview_with_proposal(), &back).unwrap();
    }

    fn reviewed(json: Value) -> Value {
        let (change, _) = review_change(&overview_with_proposal(), args(json)).unwrap();
        serde_json::to_value(change).unwrap()
    }

    fn rechecked(overview: &SubscriptionsOverview, change: Value) -> bool {
        serde_json::from_value::<RecurringChange>(change)
            .map_err(|_| ())
            .and_then(|change| recheck(overview, &change).map_err(|_| ()))
            .is_ok()
    }

    #[test]
    fn a_commit_refuses_a_payment_changed_since_the_review() {
        let pause = reviewed(json!({"subscriptionId":"s-1","status":"paused"}));
        assert!(rechecked(&overview_with_proposal(), pause.clone()));

        let mut cancelled = overview_with_proposal();
        cancelled.subscriptions[0].subscription.status = SubscriptionStatus::Cancelled;
        assert!(!rechecked(&cancelled, pause));

        let price = reviewed(json!({"subscriptionId":"s-1","acceptNewAmount":true}));
        let mut repriced = overview_with_proposal();
        repriced.subscriptions[0].subscription.expected_amount = Decimal::new(1999, 2);
        assert!(!rechecked(&repriced, price));

        let confirm = reviewed(json!({"payeeId":"p-gym","decision":"confirm"}));
        let mut decided = overview_with_proposal();
        decided.proposals.clear();
        assert!(!rechecked(&decided, confirm));
    }

    #[test]
    fn a_commit_refuses_a_change_edited_after_the_review() {
        let mut pause = reviewed(json!({"subscriptionId":"s-1","status":"paused"}));
        pause["update"]["patch"]["cadence"] = json!("yearly");
        assert!(!rechecked(&overview_with_proposal(), pause));

        let mut confirm = reviewed(json!({"payeeId":"p-gym","decision":"confirm"}));
        confirm["decide"]["activityIds"] = json!(["a-gym", "a-other"]);
        assert!(!rechecked(&overview_with_proposal(), confirm));
    }

    /// What prepare_recurring_payment_change returns for the commit, for
    /// this request, and the change it holds.
    fn prepared(request: Value) -> (Value, Value) {
        let (change, _) = review_change(&overview_with_proposal(), args(request)).unwrap();
        let json = serde_json::to_value(&change).unwrap();
        (
            json!({"change": json, "reviewId": change.review_id()}),
            json,
        )
    }

    fn refusal(result: Result<RecurringChange, AgentToolError>) -> String {
        match result {
            Err(AgentToolError::InvalidInput(message)) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_reviewed_recurring_change_commits_as_returned() {
        for request in [
            json!({"subscriptionId":"s-1","status":"paused"}),
            json!({"subscriptionId":"s-1","acceptNewAmount":true}),
            json!({"payeeId":"p-gym","decision":"confirm"}),
            json!({"payeeId":"p-gym","decision":"dismiss"}),
        ] {
            let (commit, json) = prepared(request.clone());
            let change = reviewed_change(commit).unwrap();
            assert_eq!(serde_json::to_value(&change).unwrap(), json, "{request}");
            recheck(&overview_with_proposal(), &change).unwrap();
        }
    }

    #[test]
    fn a_recurring_change_edited_after_review_is_refused() {
        // Each edit is one reviewing it again finds nothing wrong with.
        let edits = [
            // paused made cancelled
            (
                json!({"subscriptionId":"s-1","status":"paused"}),
                json!({"update":{"patch":{"status":"cancelled"}}}),
            ),
            // a new price taken with the pause
            (
                json!({"subscriptionId":"s-1","status":"paused"}),
                json!({"update":{"patch":{"expectedAmount":17.99}}}),
            ),
            // the confirmation made a dismissal
            (
                json!({"payeeId":"p-gym","decision":"confirm"}),
                json!({"decide":{"status":"dismissed","activityIds":[]}}),
            ),
        ];
        for (request, edit) in edits {
            let (mut commit, _) = prepared(request);
            merge(&mut commit["change"], &edit);
            let change: RecurringChange = serde_json::from_value(commit["change"].clone()).unwrap();
            assert!(
                recheck(&overview_with_proposal(), &change).is_ok(),
                "{edit}"
            );
            assert!(
                refusal(reviewed_change(commit)).contains("differs from the one reviewed"),
                "{edit}"
            );
        }
        let (mut commit, _) = prepared(json!({"subscriptionId":"s-1","status":"paused"}));
        commit.as_object_mut().unwrap().remove("reviewId");
        assert!(refusal(reviewed_change(commit)).contains("reviewId is required"));
    }

    /// Sets each field of `edit` in `target`, recursively.
    fn merge(target: &mut Value, edit: &Value) {
        match edit {
            Value::Object(fields) => {
                for (key, value) in fields {
                    merge(&mut target[key], value);
                }
            }
            _ => *target = edit.clone(),
        }
    }

    #[test]
    fn a_recurring_commit_saves_the_amount_it_hashed() {
        let mut overview = overview_with_proposal();
        overview.subscriptions[0].new_amount = Some(Decimal::from(18));
        let (change, _) = review_change(
            &overview,
            args(json!({"subscriptionId":"s-1","acceptNewAmount":true})),
        )
        .unwrap();
        let honest = json!({"change": change, "reviewId": change.review_id()});
        // A decimal string that reads as the same number once hashed.
        let mut finer = honest.clone();
        finer["change"]["update"]["patch"]["expectedAmount"] = json!("18.000000000000001");
        let amount = |change: RecurringChange| match change {
            RecurringChange::Update { patch, .. } => patch.expected_amount,
            RecurringChange::Decide(_) => None,
        };
        let finer = reviewed_change(finer).unwrap();
        recheck(&overview, &finer).unwrap();
        assert_eq!(amount(finer), Some(Decimal::from(18)));
        assert_eq!(
            amount(reviewed_change(honest).unwrap()),
            Some(Decimal::from(18))
        );
    }

    #[test]
    fn reordered_payments_are_a_different_change() {
        let mut overview = overview_with_proposal();
        let mut second = overview.proposals[0].payments[0].clone();
        second.activity_id = "a-gym-2".into();
        overview.proposals[0].payments.push(second);
        let (change, _) = review_change(
            &overview,
            args(json!({"payeeId":"p-gym","decision":"confirm"})),
        )
        .unwrap();
        let mut commit = json!({"change": change, "reviewId": change.review_id()});
        assert!(reviewed_change(commit.clone()).is_ok());
        commit["change"]["decide"]["activityIds"] = json!(["a-gym-2", "a-gym"]);
        assert!(refusal(reviewed_change(commit)).contains("differs from the one reviewed"));
    }
}
