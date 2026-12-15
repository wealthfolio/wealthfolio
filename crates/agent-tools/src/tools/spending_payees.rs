//! Payees: who the user pays and receives money from, how much, and reviewed
//! changes to payees and to the payee of transactions. Reads follow
//! `spending_reads`; every write goes through the Spending services the app
//! uses.

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use crate::tools::spending_reads::{context, execution_error, timezone};
use crate::tools::{check_review_id, review_id};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use wealthfolio_spending::cash_activities::{
    model::TransferLinkStatus, AcceptedPayeeSuggestion, CashActivitySearchRequest, PayeeUsage,
};
use wealthfolio_spending::payees::{
    normalize_payee_name, validate_payee_name, NewPayee, PayeeDirectory, UpdatePayee,
    NO_PAYEE_FILTER,
};

/// The most transactions one reviewed payee change covers.
const MAX_TRANSACTIONS: usize = 100;

fn invalid(message: &str) -> AgentToolError {
    AgentToolError::InvalidInput(message.to_string())
}

/// Whether Spending is on and has accounts. The payee reads do not check it
/// themselves, so the tools return only the context otherwise.
pub(crate) fn spending_available(context: &Value) -> bool {
    context["availability"] == "available"
}

fn payee_service(
    env: &dyn AgentEnvironment,
) -> Result<Arc<wealthfolio_spending::payees::PayeeService>, AgentToolError> {
    env.payee_service().ok_or_else(|| {
        AgentToolError::ExecutionFailed("Payees are not available in this environment".into())
    })
}

/// Payee IDs as the Spending services filter by them: each one shown, merged
/// payees read as the payee they joined, and `__none__` for no payee. An
/// empty list or an unknown ID is refused: the services would read the first
/// as no filter and the second as a payee with nothing.
pub(crate) fn resolve_payee_ids(
    directory: &PayeeDirectory,
    ids: &[String],
) -> Result<Vec<String>, AgentToolError> {
    if ids.is_empty() || ids.len() > 100 {
        return Err(invalid("Provide 1 to 100 payee IDs"));
    }
    let mut resolved: Vec<String> = Vec::new();
    for id in ids {
        let id = if id == NO_PAYEE_FILTER {
            id.as_str()
        } else {
            directory
                .canonical_id(id)
                .ok_or_else(|| invalid("Unknown payee ID; use an id from list_payees"))?
        };
        if !resolved.iter().any(|known| known == id) {
            resolved.push(id.to_string());
        }
    }
    Ok(resolved)
}

/// The resolved filter with names, to echo back.
pub(crate) fn payee_filter(directory: &PayeeDirectory, ids: &[String]) -> Value {
    Value::Array(
        ids.iter()
            .map(|id| {
                let name = directory.get(id).map(|payee| payee.name.clone());
                json!({"id": id, "name": name})
            })
            .collect(),
    )
}

// ============================================================================
// list_payees
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListArgs {
    query: Option<String>,
    sort: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct PayeeRow {
    id: String,
    name: String,
    transaction_count: usize,
    spent: f64,
    income: f64,
    last_date: Option<String>,
    imported_names: Vec<String>,
    missing_rates: bool,
}

/// Every shown payee with its usage, those without transactions included
/// with zeros, filtered by `query` and in `sort` order, ties by ID.
fn payee_rows(
    directory: &PayeeDirectory,
    usage: Vec<PayeeUsage>,
    query: Option<&str>,
    sort: &str,
) -> Vec<PayeeRow> {
    let mut usage: std::collections::HashMap<String, PayeeUsage> = usage
        .into_iter()
        .map(|usage| (usage.payee_id.clone(), usage))
        .collect();
    let query = query.map(normalize_payee_name).filter(|q| !q.is_empty());
    let mut rows: Vec<PayeeRow> = directory
        .shown()
        .map(|payee| {
            let usage = usage.remove(&payee.id).unwrap_or_default();
            PayeeRow {
                id: payee.id.clone(),
                name: payee.name.clone(),
                transaction_count: usage.transaction_count,
                spent: usage.spent,
                income: usage.income,
                last_date: (usage.transaction_count > 0).then_some(usage.last_date),
                imported_names: usage.imported_names,
                missing_rates: usage.missing_rates,
            }
        })
        .filter(|row| {
            query.as_deref().is_none_or(|query| {
                normalize_payee_name(&row.name).contains(query)
                    || row
                        .imported_names
                        .iter()
                        .any(|name| normalize_payee_name(name).contains(query))
            })
        })
        .collect();
    // The query searches every imported name; the reply shows the top three.
    for row in &mut rows {
        row.imported_names.truncate(3);
    }
    rows.sort_by(|a, b| {
        let order = match sort {
            "name" => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            "recent" => b.last_date.cmp(&a.last_date),
            _ => b.spent.total_cmp(&a.spent),
        };
        // Payees without transactions last, whatever the order.
        (a.transaction_count == 0)
            .cmp(&(b.transaction_count == 0))
            .then(order)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

pub struct ListPayees;

#[async_trait::async_trait]
impl AgentTool for ListPayees {
    fn name(&self) -> &'static str {
        "list_payees"
    }
    fn description(&self) -> &'static str {
        "List payees (merchants and other parties) with their all-time Spending usage: transactionCount, spent, income and lastDate, in the base currency, each amount converted at its own transaction's rate (missingRates means a total is partial). Use it to find a payee's id by name (query matches names and imported bank names) and for all-time questions. Transfers between the user's accounts are left out; spent leaves out excluded categories. lastDate is the newest transaction in either direction. For a date window, call get_spending_insight with payeeIds. Payees with no transactions are listed last with zeros."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "query":{"type":"string","description":"Case-insensitive text matched against payee names and imported bank names."},
            "sort":{"type":"string","enum":["spent","recent","name"],"default":"spent"},
            "limit":{"type":"integer","minimum":1,"maximum":100,"default":25},
            "offset":{"type":"integer","minimum":0,"default":0}
        }})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"payees":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: ListArgs =
            serde_json::from_value(args).map_err(|_| invalid("Invalid payee list arguments"))?;
        let limit = args.limit.unwrap_or(25);
        if !(1..=100).contains(&limit) {
            return Err(invalid("limit must be between 1 and 100"));
        }
        let sort = args.sort.as_deref().unwrap_or("spent");
        if !["spent", "recent", "name"].contains(&sort) {
            return Err(invalid("sort must be spent, recent or name"));
        }
        let offset = args.offset.unwrap_or(0);
        let context = context(env.as_ref()).await?;
        let currency = env.base_currency();
        if !spending_available(&context) {
            return Ok(AgentToolResult {
                content: json!({"context":context,"currency":currency,"payees":[],"totalCount":0,"offset":offset,"limit":limit,"hasMore":false}),
            });
        }
        let cash = env.cash_activity_service();
        let directory = cash.payee_directory().await.map_err(execution_error)?;
        let usage = cash
            .payee_usage(&currency, &timezone(env.as_ref())?)
            .await
            .map_err(execution_error)?;
        let rows = payee_rows(&directory, usage, args.query.as_deref(), sort);
        let total = rows.len();
        let page: Vec<PayeeRow> = rows.into_iter().skip(offset).take(limit).collect();
        Ok(AgentToolResult {
            content: json!({"context":context,"currency":currency,"payees":page,"totalCount":total,"offset":offset,"limit":limit,
                "hasMore":offset.saturating_add(page.len()) < total}),
        })
    }
}

// ============================================================================
// get_payee_suggestions / commit_payee_suggestions
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SuggestionArgs {
    limit: Option<usize>,
}

pub struct GetPayeeSuggestions;

#[async_trait::async_trait]
impl AgentTool for GetPayeeSuggestions {
    fn name(&self) -> &'static str {
        "get_payee_suggestions"
    }
    fn description(&self) -> &'static str {
        "Read the payees Wealthfolio proposes for Spending transactions that have none, grouped by the name their bank text gives, largest total first (base currency). payeeId is set when a payee already has that name. transfer:true means the texts look like money moved between accounts; don't accept those without the user's word. Nothing is stored; accept with commit_payee_suggestions using key and name."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "limit":{"type":"integer","minimum":1,"maximum":100,"default":25}
        }})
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
        let args: SuggestionArgs =
            serde_json::from_value(args).map_err(|_| invalid("Invalid suggestion arguments"))?;
        let limit = args.limit.unwrap_or(25);
        if !(1..=100).contains(&limit) {
            return Err(invalid("limit must be between 1 and 100"));
        }
        let context = context(env.as_ref()).await?;
        let currency = env.base_currency();
        if !spending_available(&context) {
            return Ok(AgentToolResult {
                content: json!({"context":context,"currency":currency,"suggestions":[],"totalCount":0}),
            });
        }
        let suggestions = env
            .cash_activity_service()
            .payee_suggestions(&currency, &timezone(env.as_ref())?)
            .await
            .map_err(execution_error)?;
        let total = suggestions.len();
        let rows: Vec<Value> = suggestions
            .into_iter()
            .take(limit)
            .map(|s| {
                json!({"key":s.key,"name":s.name,"payeeId":s.payee_id,"transactionCount":s.transaction_count,
                    "total":s.total,"missingRates":s.missing_rates,"texts":s.texts,"transfer":s.transfer})
            })
            .collect();
        Ok(AgentToolResult {
            content: json!({"context":context,"currency":currency,"suggestions":rows,"totalCount":total}),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AcceptArgs {
    accepted: Vec<AcceptedPayeeSuggestion>,
}

pub struct CommitPayeeSuggestions;

#[async_trait::async_trait]
impl AgentTool for CommitPayeeSuggestions {
    fn name(&self) -> &'static str {
        "commit_payee_suggestions"
    }
    fn description(&self) -> &'static str {
        "MUTATES data. Accept payee suggestions from get_payee_suggestions, as the app's Suggested payees does: each payee is found or created by name (a name can be edited), then set on the suggestion's transactions that still have no payee. Transactions that got a payee since keep it. Only call after the user confirmed which suggestions and names."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "accepted":{"type":"array","minItems":1,"maxItems":50,"items":{"type":"object","additionalProperties":false,
                "properties":{"key":{"type":"string","minLength":1},"name":{"type":"string","minLength":1}},"required":["key","name"]}}
        },"required":["accepted"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead, AgentScope::SpendingWrite]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"accepted":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: AcceptArgs =
            serde_json::from_value(args).map_err(|_| invalid("Invalid accepted suggestions"))?;
        if args.accepted.is_empty() || args.accepted.len() > 50 {
            return Err(invalid("Accept 1 to 50 suggestions"));
        }
        if !spending_available(&context(env.as_ref()).await?) {
            return Err(invalid("Spending is off or has no accounts"));
        }
        let applied = env
            .cash_activity_service()
            .accept_payee_suggestions(args.accepted)
            .await
            .map_err(execution_error)?;
        let applied: Vec<Value> = applied
            .into_iter()
            .map(|a| json!({"payeeId":a.payee_id,"created":a.created,"transactionCount":a.activity_ids.len()}))
            .collect();
        Ok(AgentToolResult {
            content: json!({"applied":applied}),
        })
    }
}

// ============================================================================
// prepare_transaction_payees / commit_transaction_payees
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransactionPayeesArgs {
    activity_ids: Vec<String>,
    payee_id: Option<String>,
    new_payee_name: Option<String>,
    #[serde(default)]
    clear: bool,
}

/// One row's shown payee when the change was reviewed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedPayee {
    activity_id: String,
    #[serde(deserialize_with = "super::required_nullable")]
    payee_id: Option<String>,
}

/// A reviewed change: set `payeeId`, create and set `newPayeeName`, or clear
/// the payee when both are null.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TransactionPayeesChange {
    #[serde(deserialize_with = "super::required_nullable")]
    payee_id: Option<String>,
    #[serde(deserialize_with = "super::required_nullable")]
    new_payee_name: Option<String>,
    expected: Vec<ExpectedPayee>,
}

impl TransactionPayeesChange {
    /// Its `reviewId`: the new name trimmed and the rows in ID order, as the
    /// commit reads them.
    fn review_id(&self) -> String {
        let mut change = self.clone();
        change.new_payee_name = change.new_payee_name.map(|name| name.trim().to_string());
        change
            .expected
            .sort_by(|a, b| a.activity_id.cmp(&b.activity_id));
        review_id(&change)
    }
}

/// The change a commit was given, refused unless it is the one reviewed.
fn reviewed_transaction_payees(args: Value) -> Result<TransactionPayeesChange, AgentToolError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Args {
        change: TransactionPayeesChange,
        review_id: Option<String>,
    }
    let Args { change, review_id } =
        serde_json::from_value(args).map_err(|_| invalid("Invalid payee change"))?;
    check_review_id(change.review_id(), review_id.as_deref())?;
    Ok(change)
}

fn change_schema() -> Value {
    json!({"type":"object","additionalProperties":false,"properties":{
        "payeeId":{"type":["string","null"]},
        "newPayeeName":{"type":["string","null"]},
        "expected":{"type":"array","minItems":1,"maxItems":MAX_TRANSACTIONS,"items":{"type":"object","additionalProperties":false,
            "properties":{"activityId":{"type":"string"},"payeeId":{"type":["string","null"]}},"required":["activityId","payeeId"]}}
    },"required":["payeeId","newPayeeName","expected"]})
}

fn validate_activity_ids(ids: &[String]) -> Result<(), AgentToolError> {
    let mut seen = std::collections::HashSet::new();
    if ids.is_empty()
        || ids.len() > MAX_TRANSACTIONS
        || ids
            .iter()
            .any(|id| id.trim().is_empty() || !seen.insert(id))
    {
        return Err(invalid("Provide 1 to 100 distinct activity IDs"));
    }
    Ok(())
}

/// The shown payee of each of these transactions, in their order. Fails
/// unless every one is a Spending transaction.
/// Whether a row is a transfer linked between the user's accounts, which the
/// Transactions page shows and sets no payee for.
fn has_linked_transfer(statuses: impl IntoIterator<Item = Option<TransferLinkStatus>>) -> bool {
    statuses
        .into_iter()
        .any(|status| status == Some(TransferLinkStatus::Linked))
}

async fn shown_payees(
    env: &dyn AgentEnvironment,
    ids: &[String],
) -> Result<
    Vec<(
        wealthfolio_spending::cash_activities::CashActivity,
        Option<String>,
    )>,
    AgentToolError,
> {
    let rows = env
        .cash_activity_service()
        .get_by_activity_ids(ids)
        .await
        .map_err(execution_error)?;
    ids.iter()
        .map(|id| {
            let row = rows
                .iter()
                .find(|row| &row.activity.id == id)
                .cloned()
                .ok_or_else(|| invalid("Unknown or non-Spending transaction ID"))?;
            let payee = row.payee.as_ref().map(|payee| payee.id.clone());
            Ok((row, payee))
        })
        .collect()
}

pub struct PrepareTransactionPayees;

#[async_trait::async_trait]
impl AgentTool for PrepareTransactionPayees {
    fn name(&self) -> &'static str {
        "prepare_transaction_payees"
    }
    fn description(&self) -> &'static str {
        "Review setting or clearing the payee of up to 100 Spending transactions. Give exactly one of payeeId (an existing payee, from list_payees), newPayeeName (an existing payee with that name is reused, else it is created on commit) or clear:true. Returns the change with each row's current payee, and its reviewId, for commit_transaction_payees. No writes."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "activityIds":{"type":"array","minItems":1,"maxItems":MAX_TRANSACTIONS,"items":{"type":"string","minLength":1}},
            "payeeId":{"type":"string"},
            "newPayeeName":{"type":"string"},
            "clear":{"type":"boolean"}
        },"required":["activityIds"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"payeeChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: TransactionPayeesArgs =
            serde_json::from_value(args).map_err(|_| invalid("Invalid payee change"))?;
        validate_activity_ids(&args.activity_ids)?;
        let targets = [
            args.payee_id.is_some(),
            args.new_payee_name.is_some(),
            args.clear,
        ];
        if targets.iter().filter(|set| **set).count() != 1 {
            return Err(invalid(
                "Give exactly one of payeeId, newPayeeName or clear:true",
            ));
        }
        let directory = env
            .cash_activity_service()
            .payee_directory()
            .await
            .map_err(execution_error)?;
        let (payee_id, new_payee_name) = if let Some(id) = &args.payee_id {
            let id = directory
                .canonical_id(id)
                .ok_or_else(|| invalid("Unknown payee ID; use an id from list_payees"))?;
            (Some(id.to_string()), None)
        } else if let Some(name) = &args.new_payee_name {
            let name = validate_payee_name(name).map_err(|e| invalid(&e.to_string()))?;
            match directory.find_by_name(&name) {
                Some(payee) => (Some(payee.id.clone()), None),
                None => (None, Some(name)),
            }
        } else {
            (None, None)
        };
        let rows = shown_payees(env.as_ref(), &args.activity_ids).await?;
        if has_linked_transfer(rows.iter().map(|(row, _)| row.transfer_link_status)) {
            return Err(invalid(
                "A transfer linked between the user's accounts has no payee; leave it out",
            ));
        }
        let transactions: Vec<Value> = rows
            .iter()
            .map(|(row, payee)| {
                json!({"activityId":row.activity.id,"date":row.activity.activity_date,"amount":row.activity.amount,
                    "netAmount":row.net_amount,"currency":row.activity.currency,"description":row.activity.description,"notes":row.activity.notes,"payeeId":payee,
                    "payeeName":row.payee.as_ref().map(|p| p.name.clone())})
            })
            .collect();
        let change = TransactionPayeesChange {
            payee_id: payee_id.clone(),
            new_payee_name: new_payee_name.clone(),
            expected: rows
                .into_iter()
                .map(|(row, payee_id)| ExpectedPayee {
                    activity_id: row.activity.id,
                    payee_id,
                })
                .collect(),
        };
        let payee_name = payee_id
            .as_deref()
            .and_then(|id| directory.get(id))
            .map(|payee| payee.name.clone())
            .or(new_payee_name);
        let effect = if change.payee_id.is_none() && change.new_payee_name.is_none() {
            "Clears the payee by hand. Categories are left as they are."
        } else {
            "Sets the payee by hand. The payee's rules then fill these transactions' categories, as the app's payee picker does; a category the user chose stays."
        };
        Ok(AgentToolResult {
            content: json!({"change":change,"reviewId":change.review_id(),"payeeName":payee_name,"createsPayee":change.new_payee_name.is_some(),"transactions":transactions,"effect":effect}),
        })
    }
}

pub struct CommitTransactionPayees;

#[async_trait::async_trait]
impl AgentTool for CommitTransactionPayees {
    fn name(&self) -> &'static str {
        "commit_transaction_payees"
    }
    fn description(&self) -> &'static str {
        "MUTATES data. Apply the change from prepare_transaction_payees with its reviewId, both copied unchanged. Refuses a change that differs from the one reviewed, and when any transaction's payee changed since review. Creates newPayeeName first when given (or reuses a payee that has that name by now), then sets the payee by hand and lets the payee's rules fill categories; clearing leaves categories."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{"change":change_schema(),
            "reviewId":{"type":"string","description":"The reviewId prepare_transaction_payees returned with this change."}},"required":["change","reviewId"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead, AgentScope::SpendingWrite]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"payeeChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let change = reviewed_transaction_payees(args)?;
        let ids: Vec<String> = change
            .expected
            .iter()
            .map(|row| row.activity_id.clone())
            .collect();
        validate_activity_ids(&ids)?;
        if change.payee_id.is_some() && change.new_payee_name.is_some() {
            return Err(invalid("Give payeeId or newPayeeName, not both"));
        }
        let current = shown_payees(env.as_ref(), &ids).await?;
        if current
            .iter()
            .zip(&change.expected)
            .any(|((_, payee), expected)| *payee != expected.payee_id)
        {
            return Err(AgentToolError::ExecutionFailed(
                "A transaction's payee changed since review; prepare the change again".into(),
            ));
        }
        let payee_id = match (&change.payee_id, &change.new_payee_name) {
            (Some(id), None) => Some(id.clone()),
            (None, Some(name)) => Some(
                payee_service(env.as_ref())?
                    .find_or_create(NewPayee {
                        name: name.clone(),
                        ..NewPayee::default()
                    })
                    .await
                    .map_err(execution_error)?
                    .id,
            ),
            _ => None,
        };
        wealthfolio_spending::cash_activities::set_activity_payees(
            env.cash_activity_service().as_ref(),
            env.categorization_rules_service().as_ref(),
            &ids,
            payee_id.clone(),
            true,
        )
        .await
        .map_err(execution_error)?;
        Ok(AgentToolResult {
            content: json!({"updated":ids.len(),"payeeId":payee_id,"draftStatus":"applied"}),
        })
    }
}

// ============================================================================
// prepare_payee_change / commit_payee_change
// ============================================================================

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PayeeChangeArgs {
    payee_id: String,
    action: String,
    name: Option<String>,
    target_payee_id: Option<String>,
}

/// A reviewed rename, merge or delete, with the names it was reviewed with.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PayeeChange {
    action: String,
    payee_id: String,
    expected_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    target_payee_id: Option<String>,
    #[serde(default)]
    expected_target_name: Option<String>,
}

impl PayeeChange {
    /// Its `reviewId`. The name is hashed as given: the commit's own review
    /// refuses one that isn't trimmed.
    fn review_id(&self) -> String {
        review_id(self)
    }
}

/// The change a commit was given, refused unless it is the one reviewed.
fn reviewed_payee_change(args: Value) -> Result<PayeeChange, AgentToolError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Args {
        change: PayeeChange,
        review_id: Option<String>,
    }
    let Args { change, review_id } =
        serde_json::from_value(args).map_err(|_| invalid("Invalid payee change"))?;
    check_review_id(change.review_id(), review_id.as_deref())?;
    Ok(change)
}

fn shown_payee<'a>(
    directory: &'a PayeeDirectory,
    id: &str,
) -> Result<&'a wealthfolio_spending::payees::Payee, AgentToolError> {
    directory
        .get(id)
        .filter(|payee| payee.id == id)
        .ok_or_else(|| invalid("Unknown payee ID; use an id from list_payees"))
}

pub struct PreparePayeeChange;

#[async_trait::async_trait]
impl AgentTool for PreparePayeeChange {
    fn name(&self) -> &'static str {
        "prepare_payee_change"
    }
    fn description(&self) -> &'static str {
        "Review renaming, merging or deleting a payee (ids from list_payees). rename needs name. merge needs targetPayeeId: the payee and everything naming it then show as the target, which keeps its name. delete removes the payee and those merged into it; transactions, rules and recurring payments that named it show no payee. Merge and delete can't be undone here. Returns the change and its reviewId for commit_payee_change. No writes."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{
            "payeeId":{"type":"string","minLength":1},
            "action":{"type":"string","enum":["rename","merge","delete"]},
            "name":{"type":"string","description":"New name, for rename."},
            "targetPayeeId":{"type":"string","description":"The payee to merge into, for merge."}
        },"required":["payeeId","action"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"payeeChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: PayeeChangeArgs =
            serde_json::from_value(args).map_err(|_| invalid("Invalid payee change"))?;
        let directory = env
            .cash_activity_service()
            .payee_directory()
            .await
            .map_err(execution_error)?;
        let change = review_payee_change(&directory, args)?;
        let rules = env
            .categorization_rules_service()
            .list()
            .await
            .map_err(execution_error)?;
        let rule_payees = || {
            rules
                .iter()
                .map(|rule| [rule.payee_id.as_deref(), rule.match_payee_id.as_deref()])
        };
        // Only a delete stops tracking recurring payments; a merge moves them.
        let overview = match (change.action.as_str(), env.subscription_service()) {
            ("delete", Some(service)) => Some(
                service
                    .overview(&env.base_currency(), &timezone(env.as_ref())?)
                    .await
                    .map_err(execution_error)?,
            ),
            _ => None,
        };
        let recurring = overview.as_ref().map(|overview| {
            overview
                .subscriptions
                .iter()
                .map(|subscription| subscription.payee.id.as_str())
                .collect::<Vec<_>>()
        });
        let counts = payee_counts(
            &directory,
            &change.payee_id,
            linked_count(env.as_ref(), &change.payee_id).await?,
            rule_payees(),
            recurring,
        );
        let target_counts = match change.target_payee_id.as_deref() {
            Some(target) => Some(payee_counts(
                &directory,
                target,
                linked_count(env.as_ref(), target).await?,
                rule_payees(),
                None,
            )),
            None => None,
        };
        let effect = match change.action.as_str() {
            "rename" => "Renames the payee everywhere it is shown.",
            "merge" => "Every transaction, rule and recurring payment of the payee shows the target from now on. Can't be undone here.",
            _ => "Deletes the payee and those merged into it. What named it shows no payee. Can't be undone here.",
        };
        Ok(AgentToolResult {
            content: json!({"change":change,"reviewId":change.review_id(),"effect":effect,"counts":counts,"targetCounts":target_counts}),
        })
    }
}

/// What a change to a payee reaches: its transactions, the rules that set or
/// match it, the recurring payments tracked for it, and the payees merged
/// into it. Every count covers the payee's merged ones too.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct PayeeCounts {
    transaction_count: usize,
    rule_count: usize,
    /// Left out when not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    recurring_count: Option<usize>,
    merged_count: usize,
}

/// The Spending transactions that name the payee or one merged into it,
/// transfers and ignored ones included: a delete clears them all, and a merge
/// moves them all.
async fn linked_count(env: &dyn AgentEnvironment, payee_id: &str) -> Result<usize, AgentToolError> {
    let found = env
        .cash_activity_service()
        .search(CashActivitySearchRequest {
            payee_ids: Some(vec![payee_id.to_string()]),
            limit: 1,
            ..CashActivitySearchRequest::default()
        })
        .await
        .map_err(execution_error)?;
    Ok(found.total_count)
}

fn payee_counts<'a>(
    directory: &PayeeDirectory,
    payee_id: &str,
    transaction_count: usize,
    rule_payees: impl IntoIterator<Item = [Option<&'a str>; 2]>,
    recurring_payees: Option<Vec<&str>>,
) -> PayeeCounts {
    let names_payee = |id: Option<&str>| {
        id.and_then(|id| directory.canonical_id(id))
            .is_some_and(|id| id == payee_id)
    };
    PayeeCounts {
        transaction_count,
        rule_count: rule_payees
            .into_iter()
            .filter(|ids| ids.iter().any(|id| names_payee(*id)))
            .count(),
        recurring_count: recurring_payees
            .map(|ids| ids.into_iter().filter(|id| names_payee(Some(id))).count()),
        merged_count: directory.group(payee_id).len().saturating_sub(1),
    }
}

fn review_payee_change(
    directory: &PayeeDirectory,
    args: PayeeChangeArgs,
) -> Result<PayeeChange, AgentToolError> {
    let payee = shown_payee(directory, &args.payee_id)?;
    let mut change = PayeeChange {
        action: args.action.clone(),
        payee_id: payee.id.clone(),
        expected_name: payee.name.clone(),
        name: None,
        target_payee_id: None,
        expected_target_name: None,
    };
    match (args.action.as_str(), args.name, args.target_payee_id) {
        ("rename", Some(name), None) => {
            let name = validate_payee_name(&name).map_err(|e| invalid(&e.to_string()))?;
            if directory
                .find_by_name(&name)
                .is_some_and(|other| other.id != payee.id)
            {
                return Err(invalid(
                    "Another payee has that name; merge into it instead",
                ));
            }
            change.name = Some(name);
        }
        ("merge", None, Some(target)) => {
            // A merged payee's ID reads as the payee it joined.
            let target = directory
                .get(&target)
                .ok_or_else(|| invalid("Unknown payee ID; use an id from list_payees"))?;
            if target.id == payee.id {
                return Err(invalid("A payee can't be merged into itself"));
            }
            change.target_payee_id = Some(target.id.clone());
            change.expected_target_name = Some(target.name.clone());
        }
        ("delete", None, None) => {}
        _ => {
            return Err(invalid(
                "rename needs name, merge needs targetPayeeId, delete needs neither",
            ))
        }
    }
    Ok(change)
}

pub struct CommitPayeeChange;

#[async_trait::async_trait]
impl AgentTool for CommitPayeeChange {
    fn name(&self) -> &'static str {
        "commit_payee_change"
    }
    fn description(&self) -> &'static str {
        "MUTATES data. Apply the change from prepare_payee_change with its reviewId, both copied unchanged. Refuses a change that differs from the one reviewed, and when the payee or the merge target was renamed, merged or deleted since review."
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","additionalProperties":false,"properties":{"change":{"type":"object","additionalProperties":false,"properties":{
            "action":{"type":"string","enum":["rename","merge","delete"]},
            "payeeId":{"type":"string"},"expectedName":{"type":"string"},
            "name":{"type":["string","null"]},"targetPayeeId":{"type":["string","null"]},"expectedTargetName":{"type":["string","null"]}
        },"required":["action","payeeId","expectedName"]},
            "reviewId":{"type":"string","description":"The reviewId prepare_payee_change returned with this change."}},"required":["change","reviewId"]})
    }
    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead, AgentScope::SpendingWrite]
    }
    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }
    fn sanitize_args_for_audit(&self, _: &Value) -> Value {
        json!({"payeeChange":"[redacted]"})
    }
    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let change = reviewed_payee_change(args)?;
        let directory = env
            .cash_activity_service()
            .payee_directory()
            .await
            .map_err(execution_error)?;
        // Review again against the payees as they are now.
        let current = review_payee_change(
            &directory,
            PayeeChangeArgs {
                payee_id: change.payee_id.clone(),
                action: change.action.clone(),
                name: change.name.clone(),
                target_payee_id: change.target_payee_id.clone(),
            },
        )
        .map_err(|_| stale())?;
        if current != change {
            return Err(stale());
        }
        let service = payee_service(env.as_ref())?;
        match change.action.as_str() {
            "rename" => {
                service
                    .update(
                        &change.payee_id,
                        UpdatePayee {
                            name: change.name.clone(),
                            ..UpdatePayee::default()
                        },
                    )
                    .await
                    .map_err(execution_error)?;
            }
            "merge" => {
                let target = change.target_payee_id.as_deref().ok_or_else(stale)?;
                service
                    .merge(&change.payee_id, target)
                    .await
                    .map_err(execution_error)?;
            }
            _ => service
                .delete(&change.payee_id)
                .await
                .map_err(execution_error)?,
        }
        Ok(AgentToolResult {
            content: json!({"action":change.action,"payeeId":change.payee_id,"draftStatus":"applied"}),
        })
    }
}

fn stale() -> AgentToolError {
    AgentToolError::ExecutionFailed(
        "The payee changed since review; prepare the change again".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use wealthfolio_spending::payees::{Payee, PayeeMerge};

    fn payee(id: &str, name: &str) -> Payee {
        Payee {
            id: id.into(),
            name: name.into(),
            normalized_name: normalize_payee_name(name),
            brand_key: None,
            icon: None,
            color: None,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
        }
    }

    fn directory() -> PayeeDirectory {
        PayeeDirectory::new(
            vec![
                payee("p-amazon", "Amazon"),
                payee("p-amzn", "AMZN Mktp"),
                payee("p-costco", "Costco"),
                payee("p-new", "Bakery"),
            ],
            &[PayeeMerge {
                source_id: "p-amzn".into(),
                target_id: "p-amazon".into(),
            }],
        )
    }

    fn usage(id: &str, count: usize, spent: f64, last: &str) -> PayeeUsage {
        PayeeUsage {
            payee_id: id.into(),
            transaction_count: count,
            spent,
            income: 0.0,
            last_date: last.into(),
            imported_names: vec!["AMZN MKTP US".into()],
            missing_rates: false,
        }
    }

    #[test]
    fn rows_list_each_shown_payee_once_with_unused_ones_last() {
        let rows = payee_rows(
            &directory(),
            vec![
                usage("p-amazon", 4, 120.0, "2026-11-02T00:00:00Z"),
                usage("p-costco", 2, 300.0, "2026-10-01T00:00:00Z"),
            ],
            None,
            "spent",
        );
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["p-costco", "p-amazon", "p-new"]);
        assert_eq!(rows[2].transaction_count, 0);
        assert_eq!(rows[2].last_date, None);

        let recent = payee_rows(
            &directory(),
            vec![
                usage("p-amazon", 4, 120.0, "2026-11-02T00:00:00Z"),
                usage("p-costco", 2, 300.0, "2026-10-01T00:00:00Z"),
            ],
            None,
            "recent",
        );
        assert_eq!(recent[0].id, "p-amazon");
    }

    #[test]
    fn query_matches_names_and_imported_names() {
        let rows = payee_rows(
            &directory(),
            vec![usage("p-amazon", 1, 10.0, "2026-11-02T00:00:00Z")],
            Some("mktp"),
            "spent",
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "p-amazon");
        assert!(payee_rows(&directory(), Vec::new(), Some("cost"), "name")
            .iter()
            .any(|row| row.id == "p-costco"));
    }

    #[test]
    fn query_matches_an_imported_name_past_the_three_shown() {
        let mut amazon = usage("p-amazon", 5, 50.0, "2026-11-02T00:00:00Z");
        amazon.imported_names = ["AMZN MKTP US", "AMAZON.COM", "AMZN DIGITAL", "AMAZON PRIME"]
            .map(String::from)
            .to_vec();
        let rows = payee_rows(&directory(), vec![amazon], Some("prime"), "spent");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "p-amazon");
        assert_eq!(rows[0].imported_names.len(), 3);
    }

    #[test]
    fn payee_ids_resolve_merges_and_refuse_empty_or_unknown() {
        let directory = directory();
        assert_eq!(
            resolve_payee_ids(
                &directory,
                &["p-amzn".into(), "p-amazon".into(), NO_PAYEE_FILTER.into()]
            )
            .unwrap(),
            ["p-amazon", NO_PAYEE_FILTER]
        );
        assert!(resolve_payee_ids(&directory, &[]).is_err());
        assert!(resolve_payee_ids(&directory, &["p-amazon".into(), "p-gone".into()]).is_err());
    }

    #[test]
    fn payee_changes_are_reviewed_against_the_shown_payees() {
        let directory = directory();
        let args = |action: &str, name: Option<&str>, target: Option<&str>| PayeeChangeArgs {
            payee_id: "p-costco".into(),
            action: action.into(),
            name: name.map(Into::into),
            target_payee_id: target.map(Into::into),
        };
        let merge = review_payee_change(&directory, args("merge", None, Some("p-amzn"))).unwrap();
        assert_eq!(merge.target_payee_id.as_deref(), Some("p-amazon"));
        assert_eq!(merge.expected_target_name.as_deref(), Some("Amazon"));
        assert!(review_payee_change(&directory, args("rename", Some("Amazon"), None)).is_err());
        assert!(
            review_payee_change(&directory, args("rename", Some(" Costco Wholesale "), None))
                .is_ok_and(|change| change.name.as_deref() == Some("Costco Wholesale"))
        );
        assert!(review_payee_change(&directory, args("merge", None, Some("p-costco"))).is_err());
        assert!(review_payee_change(&directory, args("delete", Some("x"), None)).is_err());
        // A merged payee is not shown, so it can't be changed on its own.
        let merged = PayeeChangeArgs {
            payee_id: "p-amzn".into(),
            ..args("delete", None, None)
        };
        assert!(review_payee_change(&directory, merged).is_err());
    }

    #[test]
    fn linked_transfers_take_no_payee() {
        assert!(has_linked_transfer([
            None,
            Some(TransferLinkStatus::Linked)
        ]));
        // An unlinked transfer is the user's to name, as on the Transactions page.
        assert!(!has_linked_transfer([
            None,
            Some(TransferLinkStatus::Unlinked),
            Some(TransferLinkStatus::Invalid),
        ]));
    }

    #[test]
    fn payee_counts_cover_the_merged_payees() {
        let directory = directory();
        // Rules name a payee by a stored ID, a merged one's included.
        let rules = [
            [Some("p-amazon"), None],
            [None, Some("p-amzn")],
            [Some("p-costco"), None],
            [None, None],
        ];
        let counts = payee_counts(
            &directory,
            "p-amazon",
            3,
            rules,
            Some(vec!["p-amzn", "p-costco", "p-amazon"]),
        );
        assert_eq!(
            counts,
            PayeeCounts {
                transaction_count: 3,
                rule_count: 2,
                recurring_count: Some(2),
                merged_count: 1,
            }
        );
        let unused = payee_counts(&directory, "p-new", 0, rules, None);
        assert_eq!(
            serde_json::to_value(unused).unwrap(),
            json!({"transactionCount":0,"ruleCount":0,"mergedCount":0})
        );
    }

    /// The error message a commit refuses with.
    fn refusal(result: Result<impl std::fmt::Debug, AgentToolError>) -> String {
        match result {
            Err(AgentToolError::InvalidInput(message)) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn edited(message: &str) -> bool {
        message.contains("differs from the one reviewed")
    }

    /// What prepare_payee_change returns for the commit.
    fn payee_commit_args(change: &PayeeChange) -> Value {
        json!({"change": change, "reviewId": change.review_id()})
    }

    fn change_args(change: &PayeeChange) -> PayeeChangeArgs {
        PayeeChangeArgs {
            payee_id: change.payee_id.clone(),
            action: change.action.clone(),
            name: change.name.clone(),
            target_payee_id: change.target_payee_id.clone(),
        }
    }

    #[test]
    fn a_reviewed_payee_change_commits_as_returned() {
        let directory = directory();
        for (action, name, target) in [
            ("rename", Some("Costco Wholesale"), None),
            ("merge", None, Some("p-amzn")),
            ("delete", None, None),
        ] {
            let change = review_payee_change(
                &directory,
                PayeeChangeArgs {
                    payee_id: "p-costco".into(),
                    action: action.into(),
                    name: name.map(Into::into),
                    target_payee_id: target.map(Into::into),
                },
            )
            .unwrap();
            assert_eq!(change.review_id().len(), 16);
            assert_eq!(
                reviewed_payee_change(payee_commit_args(&change)).unwrap(),
                change,
                "{action}"
            );
        }
    }

    #[test]
    fn a_payee_change_edited_after_review_is_refused() {
        let directory = directory();
        let review = |action: &str, name: Option<&str>, target: Option<&str>| {
            review_payee_change(
                &directory,
                PayeeChangeArgs {
                    payee_id: "p-costco".into(),
                    action: action.into(),
                    name: name.map(Into::into),
                    target_payee_id: target.map(Into::into),
                },
            )
            .unwrap()
        };
        let merge = review("merge", None, Some("p-amazon"));
        let commit = |change: &PayeeChange, reviewed: &PayeeChange| {
            reviewed_payee_change(json!({"change": change, "reviewId": reviewed.review_id()}))
        };

        // Another target with its own current name: reviewing it again
        // finds nothing stale, so only the reviewId tells it apart.
        let mut swapped = merge.clone();
        swapped.target_payee_id = Some("p-new".into());
        swapped.expected_target_name = Some("Bakery".into());
        assert_eq!(
            review_payee_change(&directory, change_args(&swapped)).unwrap(),
            swapped
        );
        assert!(edited(&refusal(commit(&swapped, &merge))));

        // Another action: the merge made a delete.
        let mut deleted = merge.clone();
        deleted.action = "delete".into();
        deleted.target_payee_id = None;
        deleted.expected_target_name = None;
        assert!(edited(&refusal(commit(&deleted, &merge))));

        // Another new name.
        let rename = review("rename", Some("Costco Wholesale"), None);
        let mut renamed = rename.clone();
        renamed.name = Some("Costco Inc".into());
        assert!(edited(&refusal(commit(&renamed, &rename))));
        let mut spaced = rename.clone();
        spaced.name = Some(" Costco Wholesale ".into());
        assert!(edited(&refusal(commit(&spaced, &rename))));

        // No reviewId.
        assert!(refusal(reviewed_payee_change(json!({"change": merge})))
            .contains("reviewId is required"));
    }

    /// The change prepare_transaction_payees gives for setting a payee on two
    /// rows, with what they show now.
    fn transaction_change() -> TransactionPayeesChange {
        TransactionPayeesChange {
            payee_id: Some("p-amazon".into()),
            new_payee_name: None,
            expected: vec![
                ExpectedPayee {
                    activity_id: "a-2".into(),
                    payee_id: None,
                },
                ExpectedPayee {
                    activity_id: "a-1".into(),
                    payee_id: Some("p-costco".into()),
                },
            ],
        }
    }

    #[test]
    fn reviewed_transaction_payees_commit_as_returned() {
        let change = transaction_change();
        let args = json!({"change": change, "reviewId": change.review_id()});
        assert_eq!(reviewed_transaction_payees(args).unwrap(), change);
        // The commit reads the rows in any order.
        let mut reordered = change.clone();
        reordered.expected.reverse();
        assert!(reviewed_transaction_payees(
            json!({"change": reordered, "reviewId": change.review_id()})
        )
        .is_ok());
        let create = TransactionPayeesChange {
            payee_id: None,
            new_payee_name: Some("Bakery & Co".into()),
            ..change
        };
        assert!(reviewed_transaction_payees(
            json!({"change": create, "reviewId": create.review_id()})
        )
        .is_ok());
    }

    #[test]
    fn transaction_payees_edited_after_review_are_refused() {
        let reviewed = transaction_change();
        let commit = |change: &TransactionPayeesChange| {
            reviewed_transaction_payees(json!({"change": change, "reviewId": reviewed.review_id()}))
        };
        let mut other_payee = reviewed.clone();
        other_payee.payee_id = Some("p-new".into());
        let mut created = reviewed.clone();
        created.payee_id = None;
        created.new_payee_name = Some("Amazon Prime".into());
        let mut cleared = reviewed.clone();
        cleared.payee_id = None;
        let mut more = reviewed.clone();
        more.expected.push(ExpectedPayee {
            activity_id: "a-3".into(),
            payee_id: None,
        });
        let mut fewer = reviewed.clone();
        fewer.expected.pop();
        let mut swapped = reviewed.clone();
        swapped.expected[0].activity_id = "a-9".into();
        for change in [other_payee, created, cleared, more, fewer, swapped] {
            assert!(edited(&refusal(commit(&change))), "{change:?}");
        }
        // Only one row's payee as reviewed.
        let mut expected = reviewed.clone();
        expected.expected[0].payee_id = Some("p-new".into());
        assert!(edited(&refusal(commit(&expected))));
        // Only the name of a payee the commit creates.
        let create = TransactionPayeesChange {
            payee_id: None,
            new_payee_name: Some("Bakery & Co".into()),
            ..reviewed.clone()
        };
        let mut renamed = create.clone();
        renamed.new_payee_name = Some("Bakery Ltd".into());
        assert!(edited(&refusal(reviewed_transaction_payees(
            json!({"change": renamed, "reviewId": create.review_id()})
        ))));
        assert!(
            refusal(reviewed_transaction_payees(json!({"change": reviewed})))
                .contains("reviewId is required")
        );
    }
}
