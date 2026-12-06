//! Activities tool - search transactions.

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wealthfolio_core::activities::{ActivityStatus, CashBalanceScope, Sort};

use crate::constants::{DEFAULT_PAGE_SIZE, MAX_ACTIVITIES_ROWS};
use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// Arguments for the search_activities tool.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchActivitiesArgs {
    /// Account ID filter (optional, all accounts if not provided).
    pub account_id: Option<String>,
    /// Activity type filter (e.g., "BUY", "SELL", "DIVIDEND").
    pub activity_type: Option<String>,
    /// Text search across transaction notes, descriptions and asset identity; legacy symbol alias.
    #[serde(alias = "query")]
    pub symbol: Option<String>,
    /// Start date filter in YYYY-MM-DD format (optional).
    pub date_from: Option<String>,
    /// End date filter in YYYY-MM-DD format (optional).
    pub date_to: Option<String>,
    /// Only activities that do (true) or do not (false) need review.
    pub needs_review: Option<bool>,
    /// Page number (1-based, default: 1).
    pub page: Option<i64>,
    /// Number of results per page (default: 50, max: 200).
    pub page_size: Option<i64>,
}

/// DTO for activity data in tool output.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityDto {
    pub id: String,
    pub date: String,
    pub activity_type: String,
    /// The subtype, such as DRIP or CONVERSION_OUT, when the activity has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtype: Option<String>,
    #[serde(default)]
    pub status: ActivityStatus,
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_type: Option<String>,
    pub quantity: Option<f64>,
    pub unit_price: Option<f64>,
    pub amount: Option<f64>,
    pub fee: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tax: Option<f64>,
    pub fx_rate: Option<f64>,
    pub currency: String,
    pub account_id: String,
    pub account_name: Option<String>,
    pub notes: Option<String>,
    /// The statement's text, such as a bank's transaction description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The payee Spending shows for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,
    #[serde(default)]
    pub needs_review: bool,
    /// Where the activity came from: MANUAL, CSV, or a sync provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_system: Option<String>,
    /// True when the user edited a synced activity.
    #[serde(default)]
    pub is_user_modified: bool,
    /// The cash of the activity's account in `cash_balance_currency`, as
    /// `cash_balance_scope` says: after this activity (`ROW`) or at the end of
    /// its day (`DAY`). Absent for holdings-tracked accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash_balance: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash_balance_currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash_balance_scope: Option<CashBalanceScope>,
}

/// Output envelope for activities tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchActivitiesOutput {
    pub activities: Vec<ActivityDto>,
    pub count: usize,
    pub total_row_count: usize,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: i64,
    pub account_scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_amount: Option<f64>,
}

/// Tool to search activities/transactions.
pub struct SearchActivities;

#[async_trait::async_trait]
impl AgentTool for SearchActivities {
    fn name(&self) -> &'static str {
        "search_activities"
    }

    fn description(&self) -> &'static str {
        "Search and get investment activities (transactions) such as buys, sells, dividends, deposits, and withdrawals. Supports filtering, date ranges, and pagination. Returns paginated results with totalPages so you can request more pages if needed. Activities carry cashBalance, the account's cash in cashBalanceCurrency: with cashBalanceScope ROW (cash and credit-card accounts), the cash right after that activity, useful for reconciling against a bank statement; with DAY (other accounts), the cash at the end of the activity's day in the account currency, the same on every activity of that day. Absent for holdings-tracked accounts and for days whose value could not be computed (such as cash in a currency with no exchange rate): treat it as unknown, not zero. Two ADJUSTMENT activities with subtypes CONVERSION_OUT and CONVERSION_IN on one day are one in-kind conversion: the units of one asset become units of another at their cost, with no sale, gain or cash."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "accountId": {
                    "type": "string",
                    "description": "Filter by account ID (optional, all accounts if not provided)"
                },
                "activityType": {
                    "type": "string",
                    "description": "Filter by activity type",
                    "enum": ["BUY", "SELL", "DIVIDEND", "DEPOSIT", "WITHDRAWAL", "TRANSFER_IN", "TRANSFER_OUT", "INTEREST", "FEE", "SPLIT", "TAX", "CREDIT", "ADJUSTMENT"]
                },
                "query": {
                    "type": "string",
                    "description": "Search transaction notes and descriptions, ticker and asset name. Use query or the legacy symbol alias, not both."
                },
                "symbol": {
                    "type": "string",
                    "description": "Compatibility alias for query; searches notes, descriptions and asset identity, not just tickers."
                },
                "dateFrom": {
                    "type": "string",
                    "description": "Start date filter in YYYY-MM-DD format (optional)"
                },
                "dateTo": {
                    "type": "string",
                    "description": "End date filter in YYYY-MM-DD format (optional)"
                },
                "needsReview": {
                    "type": "boolean",
                    "description": "Only activities flagged for review (true) or not flagged (false)"
                },
                "page": {
                    "type": "integer",
                    "description": "Page number, 1-based (default: 1)",
                    "default": 1
                },
                "pageSize": {
                    "type": "integer",
                    "description": "Number of results per page (default: 50, max: 200)",
                    "default": 50
                }
            },
            "required": []
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::ActivitiesRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Read
    }

    fn sanitize_args_for_audit(&self, _: &serde_json::Value) -> serde_json::Value {
        serde_json::json!({"activitySearch":"[redacted]"})
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        use chrono::NaiveDate;

        let args: SearchActivitiesArgs = serde_json::from_value(args).map_err(|_| {
            AgentToolError::InvalidInput(
                "Invalid activity search arguments; see the input schema".into(),
            )
        })?;

        // Pagination: external tool API is 1-based, backend search uses 0-based page index
        let page = args.page.unwrap_or(1).max(1);
        let backend_page = page - 1;
        let page_size = args
            .page_size
            .unwrap_or(DEFAULT_PAGE_SIZE)
            .clamp(1, MAX_ACTIVITIES_ROWS as i64);

        let account_id = args.account_id.filter(|s| !s.is_empty());
        let activity_types = args
            .activity_type
            .filter(|s| !s.is_empty())
            .map(|t| vec![t]);
        let symbol_keyword = args.symbol.filter(|s| !s.is_empty());

        // Resolve account filter: if the value isn't a known account ID, try matching by name
        let account_ids = if let Some(ref raw) = account_id {
            let accounts = env
                .account_service()
                .get_active_non_archived_accounts()
                .unwrap_or_default();
            let is_known_id = accounts.iter().any(|a| a.id == *raw);
            if is_known_id {
                Some(vec![raw.clone()])
            } else {
                // Try case-insensitive name match
                let raw_lower = raw.to_lowercase();
                let matched: Vec<String> = accounts
                    .iter()
                    .filter(|a| a.name.to_lowercase() == raw_lower)
                    .map(|a| a.id.clone())
                    .collect();
                if matched.is_empty() {
                    // No match — pass raw value (will return 0 results)
                    Some(vec![raw.clone()])
                } else {
                    Some(matched)
                }
            }
        } else {
            None
        };

        // Parse date filters (skip empty strings)
        let date_from = args
            .date_from
            .filter(|s| !s.is_empty())
            .map(|s| {
                NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|_| {
                    AgentToolError::InvalidInput(format!("Invalid dateFrom format: {s}"))
                })
            })
            .transpose()?;
        let date_to = args
            .date_to
            .filter(|s| !s.is_empty())
            .map(|s| {
                NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|_| {
                    AgentToolError::InvalidInput(format!("Invalid dateTo format: {s}"))
                })
            })
            .transpose()?;

        // Sort by date descending
        let sort = Sort {
            id: "date".to_string(),
            desc: true,
        };

        // Search activities
        let activity_service = env.activity_service();
        let mut response = activity_service
            .search_activities(
                backend_page,
                page_size,
                account_ids.clone(),
                activity_types,
                symbol_keyword,
                Some(sort),
                args.needs_review,
                date_from,
                date_to,
                None, // instrument_type_filter
                None, // activity_id_filter
            )
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
        activity_service
            .attach_cash_balances(&mut response)
            .await
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;

        let total_row_count = response.meta.total_row_count as usize;
        let total_pages = ((total_row_count as i64) + page_size - 1) / page_size;

        // A payee is extra detail: a search still answers without it.
        let ids: Vec<String> = response.data.iter().map(|a| a.id.clone()).collect();
        let mut payees = env
            .cash_activity_service()
            .payee_names(&ids)
            .await
            .unwrap_or_default();

        // Convert to DTOs
        let activities: Vec<ActivityDto> = response
            .data
            .into_iter()
            .map(|a| {
                let quantity = a.quantity.as_ref().and_then(|v| v.parse::<f64>().ok());
                let unit_price = a.unit_price.as_ref().and_then(|v| v.parse::<f64>().ok());
                let fee = a.fee.as_ref().and_then(|v| v.parse::<f64>().ok());
                let tax = a.tax.as_ref().and_then(|v| v.parse::<f64>().ok());
                let fx_rate = a.fx_rate.as_ref().and_then(|v| v.parse::<f64>().ok());
                let amount = a.amount.as_ref().and_then(|s| s.parse::<f64>().ok());
                let cash_balance = a.cash_balance.as_ref().and_then(|s| s.parse::<f64>().ok());
                let payee = payees.remove(&a.id);

                ActivityDto {
                    id: a.id,
                    date: a.date.clone(),
                    activity_type: a.activity_type,
                    subtype: a.subtype.filter(|subtype| !subtype.trim().is_empty()),
                    status: a.status,
                    symbol: if a.asset_symbol.is_empty() {
                        None
                    } else {
                        Some(a.asset_symbol)
                    },
                    asset_id: Some(a.asset_id).filter(|id| !id.is_empty()),
                    asset_name: a.asset_name,
                    instrument_type: a.instrument_type,
                    quantity,
                    unit_price,
                    amount,
                    fee,
                    tax,
                    fx_rate,
                    currency: a.currency,
                    account_id: a.account_id.clone(),
                    account_name: Some(a.account_name),
                    notes: a.comment,
                    description: a.description,
                    payee,
                    needs_review: a.needs_review,
                    source_system: a.source_system,
                    is_user_modified: a.is_user_modified,
                    cash_balance,
                    cash_balance_currency: a.cash_balance_currency,
                    cash_balance_scope: a.cash_balance_scope,
                }
            })
            .collect();

        let returned_count = activities.len();

        // Calculate totals for metadata
        let total_amount: f64 = activities.iter().filter_map(|a| a.amount).sum();

        let account_scope = account_id.unwrap_or_else(|| "all".to_string());

        let output = SearchActivitiesOutput {
            activities,
            count: returned_count,
            total_row_count,
            page,
            page_size,
            total_pages,
            account_scope,
            total_amount: if total_amount > 0.0 {
                Some(total_amount)
            } else {
                None
            },
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod query_alias_tests {
    use super::*;
    #[test]
    fn query_and_legacy_symbol_reach_the_same_native_text_filter() {
        for field in ["query", "symbol"] {
            let args: SearchActivitiesArgs =
                serde_json::from_value(serde_json::json!({field:"Coffee"})).unwrap();
            assert_eq!(args.symbol.as_deref(), Some("Coffee"));
            assert!(SearchActivities.input_schema()["properties"]
                .get(field)
                .is_some());
        }
        assert!(serde_json::from_value::<SearchActivitiesArgs>(
            serde_json::json!({"query":"a","symbol":"b"})
        )
        .is_err());
    }
}
