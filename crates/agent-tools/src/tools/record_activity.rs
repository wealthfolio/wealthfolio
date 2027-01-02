//! Record Activity tool - create activity drafts from natural language input.
//!
//! This tool enables users to record transactions conversationally (e.g., "Buy 20 AAPL at 240 yesterday").
//! Returns an editable draft preview; user confirms via UI button.

use log::debug;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wealthfolio_core::activities::{
    ACTIVITY_SUBTYPE_BONUS, ACTIVITY_SUBTYPE_DIVIDEND_IN_KIND, ACTIVITY_SUBTYPE_DRIP,
    ACTIVITY_SUBTYPE_REBATE, ACTIVITY_SUBTYPE_REFUND, ACTIVITY_SUBTYPE_REIMBURSEMENT,
    ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL, ACTIVITY_SUBTYPE_STAKING_REWARD, ACTIVITY_TYPE_ADJUSTMENT,
    ACTIVITY_TYPE_BUY, ACTIVITY_TYPE_CREDIT, ACTIVITY_TYPE_DEPOSIT, ACTIVITY_TYPE_DIVIDEND,
    ACTIVITY_TYPE_FEE, ACTIVITY_TYPE_INTEREST, ACTIVITY_TYPE_SELL, ACTIVITY_TYPE_SPLIT,
    ACTIVITY_TYPE_TAX, ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT,
    ACTIVITY_TYPE_UNKNOWN, ACTIVITY_TYPE_WITHDRAWAL,
};
use wealthfolio_core::quotes::search_result_matches_query;

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use crate::tools::activity_updates::parse_currency;

// ============================================================================
// Tool Arguments (LLM Input)
// ============================================================================

/// Arguments for the record_activity tool.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordActivityArgs {
    /// Activity type: BUY, SELL, DIVIDEND, DEPOSIT, WITHDRAWAL, TRANSFER_IN,
    /// TRANSFER_OUT, INTEREST, FEE, SPLIT, TAX, CREDIT, ADJUSTMENT, UNKNOWN.
    pub activity_type: String,

    /// Symbol (e.g., "AAPL", "BTC"). Required for trading activities.
    pub symbol: Option<String>,

    /// Exchange MIC that pins which listing of `symbol` is meant, e.g. the
    /// `exchangeMic` of a symbol candidate.
    pub exchange_mic: Option<String>,

    /// ISO 8601 date (e.g., "2026-01-17"). LLM converts "yesterday" to ISO.
    pub activity_date: String,

    /// Number of shares/units. Required for BUY/SELL.
    pub quantity: Option<f64>,

    /// Price per unit. If omitted, tool may attempt to fetch historical price.
    pub unit_price: Option<f64>,

    /// Total amount. For DEPOSIT/WITHDRAWAL/DIVIDEND/etc.
    pub amount: Option<f64>,

    /// Transaction fee.
    pub fee: Option<f64>,
    /// Trade-level tax.
    pub tax: Option<f64>,

    /// Account name or ID. If ambiguous/missing, tool returns available accounts.
    pub account: Option<String>,

    /// Activity subtype: DRIP, DIVIDEND_IN_KIND, STAKING_REWARD, BONUS.
    pub subtype: Option<String>,

    /// Activity currency (ISO 4217). Overrides the asset or account currency.
    pub currency: Option<String>,

    /// Rate converting the activity currency into the account currency.
    pub fx_rate: Option<f64>,

    /// Optional notes.
    pub notes: Option<String>,

    /// Who was paid or paid the user, for a cash activity.
    pub payee: Option<String>,
}

// ============================================================================
// Output Types
// ============================================================================

/// Output envelope for record_activity tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordActivityOutput {
    /// Draft preview data.
    pub draft: ActivityDraft,

    /// Validation status.
    pub validation: ValidationResult,

    /// Available accounts (for dropdown).
    pub available_accounts: Vec<AccountOption>,

    /// Resolved asset info (if symbol provided and resolved).
    pub resolved_asset: Option<ResolvedAsset>,

    /// Search results for a symbol that matched none of them exactly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub symbol_candidates: Vec<ResolvedAsset>,

    /// Available subtypes for this activity type (for dropdown).
    pub available_subtypes: Vec<SubtypeOption>,
}

/// Activity draft data for preview/editing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityDraft {
    pub activity_type: String,
    /// ISO 8601 date.
    pub activity_date: String,
    pub symbol: Option<String>,
    /// Resolved canonical ID (e.g., "SEC:AAPL:XNAS").
    pub asset_id: Option<String>,
    /// Display name for the asset.
    pub asset_name: Option<String>,
    /// Canonical exchange MIC selected by symbol resolution.
    pub exchange_mic: Option<String>,
    /// Quote currency selected by symbol resolution.
    pub quote_ccy: Option<String>,
    /// Canonical instrument type selected by symbol resolution.
    pub instrument_type: Option<String>,
    /// Provider that returned the selected symbol result.
    pub provider_id: Option<String>,
    /// Exact provider-native symbol selected by the user.
    pub provider_symbol: Option<String>,
    pub quantity: Option<f64>,
    pub unit_price: Option<f64>,
    /// Computed or provided amount.
    pub amount: Option<f64>,
    pub fee: Option<f64>,
    pub tax: Option<f64>,
    /// Caller override, else from asset or account.
    pub currency: String,
    /// Rate converting `currency` into the account currency. None uses the
    /// market rate.
    #[serde(default)]
    pub fx_rate: Option<f64>,
    /// Resolved account ID.
    pub account_id: Option<String>,
    /// Display name for the account.
    pub account_name: Option<String>,
    /// Activity subtype.
    pub subtype: Option<String>,
    pub notes: Option<String>,
    /// Who was paid or paid the user. Saved as the transaction's imported
    /// payee name, which Spending resolves to a payee.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee: Option<String>,

    /// Price source: "user", "historical", "none".
    pub price_source: String,

    /// Pricing mode: "MARKET" or "MANUAL".
    pub pricing_mode: String,

    /// True if asset not found and needs custom creation.
    pub is_custom_asset: bool,

    /// Asset kind for custom assets: "SECURITY", "CRYPTO", "OTHER".
    pub asset_kind: Option<String>,
}

/// Validation result for the draft.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationResult {
    pub is_valid: bool,
    /// Fields that are required but missing (e.g., ["account_id", "quantity"]).
    pub missing_fields: Vec<String>,
    /// Semantic validation errors.
    pub errors: Vec<ValidationError>,
}

/// A validation error for a specific field.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationError {
    pub field: String,
    pub message: String,
}

/// An account option for the dropdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountOption {
    pub id: String,
    pub name: String,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_type: Option<String>,
}

/// Resolved asset information.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedAsset {
    /// Canonical asset ID (e.g., "SEC:AAPL:XNAS").
    pub asset_id: String,
    pub symbol: String,
    pub name: String,
    pub currency: String,
    /// Exchange name (e.g., "NASDAQ").
    pub exchange: Option<String>,
    /// Exchange MIC code (e.g., "XNAS").
    pub exchange_mic: Option<String>,
    /// Instrument type from the search provider (e.g., "EQUITY", "ETF", "BOND").
    pub instrument_type: Option<String>,
    /// Provider that returned the selected result.
    pub provider_id: Option<String>,
    /// Exact provider-native symbol returned by the provider.
    pub provider_symbol: Option<String>,
    /// How the asset is priced. Reported as the draft's `pricing_mode`.
    #[serde(skip)]
    pub quote_mode: Option<String>,
}

/// A subtype option for the dropdown.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtypeOption {
    /// Value (e.g., "DRIP").
    pub value: String,
    /// Display label (e.g., "Dividend Reinvested").
    pub label: String,
}

// ============================================================================
// Constants
// ============================================================================

/// Canonical activity types.
const ACTIVITY_TYPES: &[&str] = &[
    ACTIVITY_TYPE_BUY,
    ACTIVITY_TYPE_SELL,
    ACTIVITY_TYPE_SPLIT,
    ACTIVITY_TYPE_DIVIDEND,
    ACTIVITY_TYPE_INTEREST,
    ACTIVITY_TYPE_DEPOSIT,
    ACTIVITY_TYPE_WITHDRAWAL,
    ACTIVITY_TYPE_TRANSFER_IN,
    ACTIVITY_TYPE_TRANSFER_OUT,
    ACTIVITY_TYPE_FEE,
    ACTIVITY_TYPE_TAX,
    ACTIVITY_TYPE_CREDIT,
    ACTIVITY_TYPE_ADJUSTMENT,
    ACTIVITY_TYPE_UNKNOWN,
];

/// Most search results listed for a symbol with no exact match.
const MAX_SYMBOL_CANDIDATES: usize = 5;

/// Take the first search result that is exactly the instrument `symbol` names,
/// on `exchange_mic` when given. With none, return up to
/// [`MAX_SYMBOL_CANDIDATES`] results to choose from: the search also returns
/// substring hits on symbols and names, so its top result is not an answer on
/// its own.
fn resolve_symbol_from_search(
    results: &[wealthfolio_core::quotes::SymbolSearchResult],
    symbol: &str,
    exchange_mic: Option<&str>,
    fallback_currency: &str,
) -> (Option<ResolvedAsset>, Vec<ResolvedAsset>) {
    let on_exchange = |result: &wealthfolio_core::quotes::SymbolSearchResult| {
        exchange_mic.is_none_or(|expected| {
            result
                .canonical_exchange_mic
                .as_deref()
                .or(result.exchange_mic.as_deref())
                .is_some_and(|mic| mic.eq_ignore_ascii_case(expected))
        })
    };
    if let Some(exact) = results
        .iter()
        .find(|result| on_exchange(result) && search_result_matches_query(result, symbol))
    {
        return (
            Some(resolved_asset_from_search_result(exact, fallback_currency)),
            Vec::new(),
        );
    }
    let candidates = results
        .iter()
        .take(MAX_SYMBOL_CANDIDATES)
        .map(|result| resolved_asset_from_search_result(result, fallback_currency))
        .collect();
    (None, candidates)
}

fn resolved_asset_from_search_result(
    result: &wealthfolio_core::quotes::SymbolSearchResult,
    fallback_currency: &str,
) -> ResolvedAsset {
    let canonical_symbol = result
        .canonical_symbol
        .clone()
        .unwrap_or_else(|| result.symbol.clone());
    let canonical_exchange_mic = result
        .canonical_exchange_mic
        .clone()
        .or_else(|| result.exchange_mic.clone());

    ResolvedAsset {
        asset_id: result.existing_asset_id.clone().unwrap_or_else(|| {
            format!(
                "{}:{}",
                canonical_symbol,
                canonical_exchange_mic.as_deref().unwrap_or("UNKNOWN")
            )
        }),
        symbol: canonical_symbol,
        name: result.long_name.clone(),
        currency: result
            .currency
            .clone()
            .unwrap_or_else(|| fallback_currency.to_string()),
        exchange: result.exchange_name.clone(),
        exchange_mic: canonical_exchange_mic,
        instrument_type: (!result.quote_type.trim().is_empty()).then(|| result.quote_type.clone()),
        provider_id: result
            .provider_id
            .clone()
            .or_else(|| result.data_source.clone()),
        provider_symbol: result
            .provider_symbol
            .clone()
            .or_else(|| Some(result.symbol.clone())),
        quote_mode: result.quote_mode.clone(),
    }
}

// ============================================================================
// Subtype Mappings
// ============================================================================

/// Get available subtypes for an activity type.
/// Only includes subtypes that affect calculations (compiler expansion or flow classification).
pub(crate) fn get_subtypes_for_activity_type(activity_type: &str) -> Vec<SubtypeOption> {
    match activity_type.to_uppercase().as_str() {
        // DIVIDEND subtypes
        s if s == ACTIVITY_TYPE_DIVIDEND => vec![
            SubtypeOption {
                value: ACTIVITY_SUBTYPE_DRIP.to_string(),
                label: "Dividend Reinvested (DRIP)".to_string(),
            },
            SubtypeOption {
                value: ACTIVITY_SUBTYPE_DIVIDEND_IN_KIND.to_string(),
                label: "Dividend in Kind".to_string(),
            },
            // Capital paid back: reduces cost basis instead of counting as income
            SubtypeOption {
                value: ACTIVITY_SUBTYPE_RETURN_OF_CAPITAL.to_string(),
                label: "Return of Capital".to_string(),
            },
        ],
        // STAKING_REWARD expands to INTEREST + BUY
        s if s == ACTIVITY_TYPE_INTEREST => vec![SubtypeOption {
            value: ACTIVITY_SUBTYPE_STAKING_REWARD.to_string(),
            label: "Staking Reward".to_string(),
        }],
        ACTIVITY_TYPE_CREDIT => [
            (
                ACTIVITY_SUBTYPE_BONUS,
                "Bonus, cashback or redeemed rewards",
            ),
            (ACTIVITY_SUBTYPE_REFUND, "Refund"),
            (ACTIVITY_SUBTYPE_REBATE, "Rebate"),
            (ACTIVITY_SUBTYPE_REIMBURSEMENT, "Reimbursement"),
        ]
        .into_iter()
        .map(|(value, label)| SubtypeOption {
            value: value.into(),
            label: label.into(),
        })
        .collect(),
        _ => vec![],
    }
}

/// The JSON schema for record_activity / per-row of record_activities.
pub(crate) fn record_activity_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "activityType": {
                "type": "string",
                "description": "Activity type: BUY, SELL, DIVIDEND, DEPOSIT, WITHDRAWAL, TRANSFER_IN, TRANSFER_OUT, INTEREST, FEE, SPLIT, TAX, CREDIT, ADJUSTMENT",
                "enum": ["BUY", "SELL", "DIVIDEND", "DEPOSIT", "WITHDRAWAL", "TRANSFER_IN", "TRANSFER_OUT", "INTEREST", "FEE", "SPLIT", "TAX", "CREDIT", "ADJUSTMENT", "UNKNOWN"]
            },
            "symbol": {
                "type": "string",
                "description": "Symbol or ticker (e.g., 'AAPL', 'BTC', 'VTI'). Required for BUY/SELL/DIVIDEND/SPLIT and asset-backed income subtypes like DRIP, DIVIDEND_IN_KIND, and STAKING_REWARD"
            },
            "exchangeMic": {
                "type": "string",
                "description": "Exchange MIC that picks one listing of the symbol (e.g. 'XTSE'). Pass the exchangeMic of the symbolCandidates entry the user chose, with its symbol"
            },
            "activityDate": {
                "type": "string",
                "description": "Concrete ISO 8601 date only, e.g. '2026-01-17'. Do not pass relative phrases like 'yesterday', 'today', 'last Friday', or 'next Monday'. Resolve them relative to the current local date before calling this tool."
            },
            "quantity": {
                "type": "number",
                "description": "Number of shares or units. Required for BUY/SELL and asset-backed income subtypes like DRIP, DIVIDEND_IN_KIND, and STAKING_REWARD. Not used for SPLIT, whose ratio goes in amount"
            },
            "unitPrice": {
                "type": "number",
                "description": "Price or fair market value per unit. Required for BUY/SELL unless amount is provided; for DRIP, DIVIDEND_IN_KIND, and STAKING_REWARD, provide either unitPrice or amount"
            },
            "amount": {
                "type": "number",
                "description": "Final cash that moved: a buy's total including charges, a sell's proceeds after them. For DIVIDEND and INTEREST, the cash received after withholding tax, with the withheld tax in `tax` (a 100 dividend with 15 withheld is amount 85, tax 15). For INTEREST on a credit card, the interest charged. For DRIP, DIVIDEND_IN_KIND, and STAKING_REWARD, the value of the shares or tokens received; provide either amount or unitPrice. For SPLIT, the split ratio (2 for a 2-for-1 split)"
            },
            "fee": {
                "type": "number",
                "description": "Transaction fee (optional)"
            },
            "tax": {
                "type": "number",
                "description": "Tax charged or withheld, such as dividend withholding tax (optional). Already reflected in amount; it is not deducted again"
            },
            "account": {
                "type": "string",
                "description": "Account name or ID. Required before calling this tool when the user has multiple accounts. If the user did not specify an account, ask which account first instead of calling this tool with an empty account."
            },
            "currency": {
                "type": "string",
                "description": "ISO 4217 currency of the amounts (e.g. 'EUR'). Omit to use the resolved asset's currency, or the account currency for cash activities"
            },
            "fxRate": {
                "type": "number",
                "description": "Rate from the statement converting the activity currency into the account currency (optional). Omit to use the market rate"
            },
            "subtype": {
                "type": "string",
                "description": "Activity subtype for semantic variations: DRIP (dividend reinvested), DIVIDEND_IN_KIND (dividend paid as additional units of the same asset), STAKING_REWARD (staking income received as more units of the same asset), CREDIT subtypes BONUS (promotion, cashback or redeemed rewards), REFUND, REBATE, REIMBURSEMENT, RETURN_OF_CAPITAL (a dividend that pays back capital: it reduces cost basis and is not income)"
            },
            "notes": {
                "type": "string",
                "description": "Optional notes for the transaction"
            },
            "payee": {
                "type": "string",
                "description": "Who was paid, or who paid the user, for a cash activity such as a withdrawal or deposit (optional). Spending shows it as the transaction's payee"
            }
        },
        "required": ["activityType", "activityDate"]
    })
}

const RECORD_ACTIVITY_DESCRIPTION: &str = "Record investment transactions from natural language. \
    Creates an editable draft preview for user confirmation — every field can be adjusted before \
    save. Use when the user supplies the transaction details they want drafted, whether planned \
    or completed; never invent a BUY/SELL from assistant analysis. Supports all \
    activity types: BUY, SELL, DIVIDEND, DEPOSIT, WITHDRAWAL, TRANSFER_IN, \
    TRANSFER_OUT, INTEREST, FEE, SPLIT, TAX, CREDIT, ADJUSTMENT. \
    \n\nResolve all relative date phrases (\"yesterday\", \"last Monday\", \"2 days ago\") to ISO \
    8601 yourself before calling. \
    \n\nACCOUNT HANDLING: \
    \n- If only ONE account exists, pass that account name. \
    \n- If accounts are listed in Known App Context, use those names. \
    \n- If accounts aren't listed and `get_accounts` is available, call it with \
    `displayMode=\"compact\"` first; otherwise ASK which account before calling. \
    \n- If MULTIPLE accounts exist and the user didn't specify, ASK first — do NOT \
    call this tool with an empty account just to show the picker. \
    \n\nSYMBOL HANDLING: pass whatever the user wrote (ticker, company name, or \
    freeform like \"my rental property\") VERBATIM. The backend takes a listing only \
    when it matches exactly: the ticker, a ticker with its exchange suffix (e.g. \
    VOD.L), or an ISIN. Otherwise it marks the symbol as a custom asset and, when \
    the search found anything, lists `symbolCandidates` with a validation error: \
    call again with the symbol and exchangeMic of the candidate the user meant, \
    or ask the user. \
    Do NOT hand-convert names to tickers — models routinely hallucinate or use \
    stale tickers (e.g. \"Facebook\" is now META, not FB); take them from \
    `symbolCandidates`. \
    \n\nSUBTYPES: \"reinvested dividend\" → DRIP, \"dividend in kind\"/\"spinoff\" → \
    DIVIDEND_IN_KIND, \"staking reward\" → STAKING_REWARD, \"bonus\"/\"promo credit\" \
    → CREDIT + BONUS. Use CREDIT + BONUS for general cashback and redeemed card rewards, \
    including statement credits. Use CREDIT + REFUND for merchant refunds or purchase discounts, \
    and TRANSFER_IN for a card payment. Do not guess from a generic credit. \
    \n\nCURRENCY: pass `currency` only when the amounts are in a currency other than \
    the asset's (or the account's, for cash). Pass `fxRate` only when the user or \
    statement gives the conversion rate to the account currency. \
    \n\nUse `record_activities` (the batch tool) instead of this one when recording 2+ \
    transactions in a single user request.";

// ============================================================================
// Tool Implementation
// ============================================================================

/// Tool to record investment activities from natural language.
pub struct RecordActivity;

impl RecordActivity {
    /// Build normalized tool output without side effects.
    ///
    /// Used by `record_activity` and the batch `record_activities` tool.
    pub(crate) async fn build_output(
        env: &dyn AgentEnvironment,
        args: RecordActivityArgs,
    ) -> Result<RecordActivityOutput, AgentToolError> {
        // Fetch accounts, then delegate to the shared implementation.
        let accounts = env
            .account_service()
            .get_active_non_archived_accounts()
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;

        Self::build_output_with_accounts(env, args, &accounts).await
    }

    /// Build normalized tool output using pre-fetched accounts.
    ///
    /// Avoids redundant DB calls when processing a batch.
    pub(crate) async fn build_output_with_accounts(
        env: &dyn AgentEnvironment,
        args: RecordActivityArgs,
        accounts: &[wealthfolio_core::accounts::Account],
    ) -> Result<RecordActivityOutput, AgentToolError> {
        debug!(
            "record_activity called: type={}, symbol={:?}, account={:?}, date={}",
            args.activity_type, args.symbol, args.account, args.activity_date
        );

        // 1. Validate activity type
        let activity_type =
            validate_activity_type(&args.activity_type).unwrap_or_else(|| "UNKNOWN".to_string());

        // 2. Build account options from pre-fetched accounts
        debug!("Found {} active accounts", accounts.len());

        let available_accounts: Vec<AccountOption> = accounts
            .iter()
            .map(|a| AccountOption {
                id: a.id.clone(),
                name: a.name.clone(),
                currency: a.currency.clone(),
                account_type: Some(a.account_type.clone()),
            })
            .collect();

        // 3. Resolve account
        // Treat empty string as None for auto-selection
        let account_hint = args.account.as_deref().filter(|s| !s.is_empty());
        debug!(
            "Account resolution: hint={:?}, num_accounts={}",
            account_hint,
            accounts.len()
        );
        let (account_id, account_name) = resolve_account(account_hint, accounts);
        debug!(
            "Account resolved: id={:?}, name={:?}",
            account_id, account_name
        );

        // Get currency from resolved account, or use base currency as fallback
        let currency = account_id
            .as_ref()
            .and_then(|id| accounts.iter().find(|a| &a.id == id))
            .map(|a| a.currency.clone())
            .unwrap_or_else(|| env.base_currency());

        // 4. Handle symbol/asset resolution using quote_service
        let mut symbol_candidates = Vec::new();
        let (resolved_asset, asset_id, asset_name, is_custom_asset) =
            if let Some(symbol) = &args.symbol {
                // Search for the symbol using quote_service
                let search_results = env
                    .quote_service()
                    .search_symbol_with_currency(symbol, Some(&currency))
                    .await
                    .unwrap_or_default();

                let (exact, candidates) = resolve_symbol_from_search(
                    &search_results,
                    symbol,
                    args.exchange_mic
                        .as_deref()
                        .map(str::trim)
                        .filter(|mic| !mic.is_empty()),
                    &currency,
                );
                symbol_candidates = candidates;
                if let Some(asset) = exact {
                    (
                        Some(asset.clone()),
                        Some(asset.asset_id.clone()),
                        Some(asset.name.clone()),
                        false,
                    )
                } else {
                    // No exact match - treat as custom asset
                    (
                        None,
                        None,
                        Some(symbol.clone()),
                        true, // Mark as custom asset so user can create it
                    )
                }
            } else {
                (None, None, None, false)
            };

        // 5. Determine price source
        let price_source = if args.unit_price.is_some() {
            "user"
        } else {
            "none"
        };

        // 6. The draft carries only an amount the caller explicitly stated.
        // Trade/composite totals are deliberately NOT synthesized here: the
        // activity service derives final cash at commit time from the
        // resolved asset (SELL subtracts charges, options apply their
        // contract multiplier), and a local qty x price + charges formula
        // would drift from those semantics - then persist silently, because
        // AI commits attest `needs_review: false`. UIs that want a preview
        // compute one with the shared frontend mirror.
        let amount = args.amount;

        // 7. Build draft
        // An explicit caller currency wins; otherwise use the asset's currency
        // for trading activities and the account currency for cash. A blank
        // override is ignored; an invalid one is reported on the draft.
        let blank_currency = args.currency.as_deref().map(str::trim) == Some("");
        let (currency_override, currency_error) = if blank_currency {
            (None, None)
        } else {
            match parse_currency(&args.currency) {
                Ok(code) => (code, None),
                Err(message) => (None, Some(message)),
            }
        };
        let account_currency = account_id.as_ref().map(|_| currency.clone());
        let draft_currency = currency_override
            .or_else(|| resolved_asset.as_ref().map(|a| a.currency.clone()))
            .unwrap_or(currency);

        // A stored asset's own mode; the save sets it only on a new asset.
        let pricing_mode = resolved_asset
            .as_ref()
            .and_then(|asset| asset.quote_mode.clone())
            .unwrap_or_else(|| "MARKET".to_string());

        let draft = ActivityDraft {
            activity_type: activity_type.clone(),
            activity_date: args.activity_date,
            symbol: resolved_asset
                .as_ref()
                .map(|asset| asset.symbol.clone())
                .or_else(|| args.symbol.clone()),
            asset_id,
            asset_name,
            exchange_mic: resolved_asset
                .as_ref()
                .and_then(|asset| asset.exchange_mic.clone()),
            quote_ccy: resolved_asset.as_ref().map(|asset| asset.currency.clone()),
            instrument_type: resolved_asset
                .as_ref()
                .and_then(|asset| asset.instrument_type.clone()),
            provider_id: resolved_asset
                .as_ref()
                .and_then(|asset| asset.provider_id.clone()),
            provider_symbol: resolved_asset
                .as_ref()
                .and_then(|asset| asset.provider_symbol.clone()),
            quantity: args.quantity,
            unit_price: args.unit_price,
            amount,
            fee: args.fee,
            tax: args.tax,
            currency: draft_currency,
            fx_rate: args.fx_rate,
            account_id,
            account_name,
            subtype: args.subtype,
            notes: args.notes,
            payee: args
                .payee
                .map(|payee| payee.trim().to_string())
                .filter(|payee| !payee.is_empty()),
            price_source: price_source.to_string(),
            pricing_mode,
            is_custom_asset,
            asset_kind: None,
        };

        // 8. Validate the draft
        let mut validation = validate_draft(&draft);
        if let Some(message) = currency_error {
            validation.errors.push(ValidationError {
                field: "currency".to_string(),
                message,
            });
        }
        if !symbol_candidates.is_empty() {
            validation.errors.push(ValidationError {
                field: "symbol".to_string(),
                message: format!(
                    "No listing matches '{}' exactly. Use the symbol and exchangeMic of one \
                     of symbolCandidates, a ticker with its exchange suffix (e.g. VOD.L), or \
                     an ISIN",
                    args.symbol.as_deref().unwrap_or_default().trim()
                ),
            });
        }
        // A rate only converts between two currencies.
        if draft.fx_rate.is_some() && account_currency.as_deref() == Some(draft.currency.as_str()) {
            validation.errors.push(ValidationError {
                field: "fx_rate".to_string(),
                message: format!(
                    "fxRate applies only when the activity currency differs from the account \
                     currency ({})",
                    draft.currency
                ),
            });
        }
        validation.is_valid = validation.missing_fields.is_empty() && validation.errors.is_empty();

        // 9. Get available subtypes
        let available_subtypes = get_subtypes_for_activity_type(&activity_type);

        Ok(RecordActivityOutput {
            draft,
            validation,
            available_accounts,
            resolved_asset,
            symbol_candidates,
            available_subtypes,
        })
    }
}

/// Resolve account by name or ID with fuzzy matching.
/// Auto-selects if there's only one account and no hint provided.
fn resolve_account(
    account_hint: Option<&str>,
    accounts: &[wealthfolio_core::accounts::Account],
) -> (Option<String>, Option<String>) {
    // If no hint provided, auto-select if there's only one account
    let Some(hint) = account_hint else {
        if accounts.len() == 1 {
            return (Some(accounts[0].id.clone()), Some(accounts[0].name.clone()));
        }
        return (None, None);
    };

    let hint_lower = hint.to_lowercase();

    // First try exact ID match
    if let Some(account) = accounts.iter().find(|a| a.id == hint) {
        return (Some(account.id.clone()), Some(account.name.clone()));
    }

    // Try exact name match (case-insensitive)
    if let Some(account) = accounts
        .iter()
        .find(|a| a.name.to_lowercase() == hint_lower)
    {
        return (Some(account.id.clone()), Some(account.name.clone()));
    }

    // Try partial name match (contains)
    let matches: Vec<_> = accounts
        .iter()
        .filter(|a| a.name.to_lowercase().contains(&hint_lower))
        .collect();

    if matches.len() == 1 {
        return (Some(matches[0].id.clone()), Some(matches[0].name.clone()));
    }

    // Ambiguous or not found
    (None, None)
}

/// Validate activity type against canonical types.
pub(crate) fn validate_activity_type(activity_type: &str) -> Option<String> {
    let upper = activity_type.to_uppercase();
    if ACTIVITY_TYPES.contains(&upper.as_str()) {
        Some(upper)
    } else {
        None
    }
}

/// Validate required fields based on activity type.
fn validate_draft(draft: &ActivityDraft) -> ValidationResult {
    let mut missing_fields = Vec::new();
    let mut errors = Vec::new();

    let activity_type = draft.activity_type.to_uppercase();
    let subtype = draft.subtype.as_deref().map(str::to_uppercase);
    let is_dividend_asset_income = activity_type == ACTIVITY_TYPE_DIVIDEND
        && subtype.as_deref().is_some_and(|subtype| {
            subtype == ACTIVITY_SUBTYPE_DRIP || subtype == ACTIVITY_SUBTYPE_DIVIDEND_IN_KIND
        });
    let is_staking_reward = activity_type == ACTIVITY_TYPE_INTEREST
        && subtype.as_deref() == Some(ACTIVITY_SUBTYPE_STAKING_REWARD);

    // Account is always required
    if draft.account_id.is_none() {
        missing_fields.push("account_id".to_string());
    }

    // Validate based on activity type
    match activity_type.as_str() {
        s if s == ACTIVITY_TYPE_BUY || s == ACTIVITY_TYPE_SELL => {
            if draft.symbol.is_none() && draft.asset_id.is_none() {
                missing_fields.push("symbol".to_string());
            }
            if draft.quantity.is_none() {
                missing_fields.push("quantity".to_string());
            }
            // Either unit_price or amount is required
            if draft.unit_price.is_none() && draft.amount.is_none() {
                missing_fields.push("unit_price".to_string());
            }
        }
        s if (s == ACTIVITY_TYPE_DEPOSIT
            || s == ACTIVITY_TYPE_WITHDRAWAL
            || s == ACTIVITY_TYPE_TAX
            || s == ACTIVITY_TYPE_FEE
            || s == ACTIVITY_TYPE_CREDIT)
            && draft.amount.is_none() =>
        {
            missing_fields.push("amount".to_string());
        }
        s if s == ACTIVITY_TYPE_DIVIDEND => {
            if draft.symbol.is_none() && draft.asset_id.is_none() {
                missing_fields.push("symbol".to_string());
            }
            if is_dividend_asset_income && draft.quantity.is_none() {
                missing_fields.push("quantity".to_string());
            }
            if is_dividend_asset_income && draft.amount.is_none() && draft.unit_price.is_none() {
                missing_fields.push("unit_price".to_string());
            }
            if !is_dividend_asset_income && draft.amount.is_none() {
                missing_fields.push("amount".to_string());
            }
        }
        s if s == ACTIVITY_TYPE_INTEREST => {
            if is_staking_reward {
                if draft.symbol.is_none() && draft.asset_id.is_none() {
                    missing_fields.push("symbol".to_string());
                }
                if draft.quantity.is_none() {
                    missing_fields.push("quantity".to_string());
                }
                if draft.amount.is_none() && draft.unit_price.is_none() {
                    missing_fields.push("unit_price".to_string());
                }
            } else if draft.amount.is_none() {
                missing_fields.push("amount".to_string());
            }
        }
        s if s == ACTIVITY_TYPE_SPLIT => {
            if draft.symbol.is_none() && draft.asset_id.is_none() {
                missing_fields.push("symbol".to_string());
            }
            // Core stores the split ratio in `amount`, takes its absolute
            // value and rejects zero; it does not read quantity.
            let has_ratio = draft
                .amount
                .is_some_and(|ratio| ratio.is_finite() && ratio != 0.0);
            if !has_ratio {
                missing_fields.push("amount".to_string());
            }
        }
        // Either amount (for cash) or (symbol + quantity) for assets
        s if (s == ACTIVITY_TYPE_TRANSFER_IN || s == ACTIVITY_TYPE_TRANSFER_OUT)
            && draft.amount.is_none()
            && draft.symbol.is_none() =>
        {
            missing_fields.push("amount".to_string());
        }
        _ => {}
    }

    // Validate date format
    if chrono::NaiveDate::parse_from_str(&draft.activity_date, "%Y-%m-%d").is_err()
        && chrono::DateTime::parse_from_rfc3339(&draft.activity_date).is_err()
    {
        errors.push(ValidationError {
            field: "activity_date".to_string(),
            message: "Invalid date format. Expected YYYY-MM-DD or ISO 8601".to_string(),
        });
    }

    if draft
        .fx_rate
        .is_some_and(|rate| !rate.is_finite() || rate <= 0.0)
    {
        errors.push(ValidationError {
            field: "fx_rate".to_string(),
            message: "FX rate must be a positive number".to_string(),
        });
    }

    // Check for custom asset creation
    if draft.is_custom_asset && draft.asset_kind.is_none() {
        missing_fields.push("asset_kind".to_string());
    }

    ValidationResult {
        is_valid: missing_fields.is_empty() && errors.is_empty(),
        missing_fields,
        errors,
    }
}

#[async_trait::async_trait]
impl AgentTool for RecordActivity {
    fn name(&self) -> &'static str {
        "record_activity"
    }

    fn description(&self) -> &'static str {
        RECORD_ACTIVITY_DESCRIPTION
    }

    fn input_schema(&self) -> serde_json::Value {
        record_activity_schema()
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        // Returns the account list (ids, names, currencies, types) for
        // resolution, so it needs accounts:read in addition to activities:draft.
        &[AgentScope::AccountsRead, AgentScope::ActivitiesDraft]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Draft
    }

    fn sanitize_args_for_audit(&self, _args: &serde_json::Value) -> serde_json::Value {
        // The args carry the draft's financial details (symbol, quantity,
        // amount, fee, account, notes); never persist them in the audit log.
        serde_json::json!("[redacted]")
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: RecordActivityArgs = serde_json::from_value(args)?;
        let output = RecordActivity::build_output(env.as_ref(), args).await?;
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_activity_type() {
        assert_eq!(validate_activity_type("buy"), Some("BUY".to_string()));
        assert_eq!(validate_activity_type("SELL"), Some("SELL".to_string()));
        assert_eq!(validate_activity_type("invalid"), None);
    }

    #[test]
    fn selected_provider_result_keeps_canonical_and_provider_identity() {
        let result = wealthfolio_core::quotes::SymbolSearchResult {
            symbol: "ABC.ZZ".to_string(),
            canonical_symbol: Some("ABC".to_string()),
            canonical_exchange_mic: Some("XNAS".to_string()),
            provider_id: Some("YAHOO".to_string()),
            provider_symbol: Some("ABC.ZZ".to_string()),
            long_name: "Example".to_string(),
            quote_type: "EQUITY".to_string(),
            currency: Some("USD".to_string()),
            ..Default::default()
        };

        let asset = resolved_asset_from_search_result(&result, "CAD");

        assert_eq!(asset.asset_id, "ABC:XNAS");
        assert_eq!(asset.symbol, "ABC");
        assert_eq!(asset.exchange_mic.as_deref(), Some("XNAS"));
        assert_eq!(asset.currency, "USD");
        assert_eq!(asset.instrument_type.as_deref(), Some("EQUITY"));
        assert_eq!(asset.provider_id.as_deref(), Some("YAHOO"));
        assert_eq!(asset.provider_symbol.as_deref(), Some("ABC.ZZ"));
    }

    fn search_result(
        symbol: &str,
        canonical: &str,
        mic: &str,
        existing_id: Option<&str>,
    ) -> wealthfolio_core::quotes::SymbolSearchResult {
        wealthfolio_core::quotes::SymbolSearchResult {
            symbol: symbol.to_string(),
            canonical_symbol: Some(canonical.to_string()),
            canonical_exchange_mic: Some(mic.to_string()),
            exchange_mic: Some(mic.to_string()),
            long_name: format!("{canonical} Inc."),
            is_existing: existing_id.is_some(),
            existing_asset_id: existing_id.map(str::to_string),
            ..Default::default()
        }
    }

    /// #2405: "A" found an existing holding by substring and drafted the trade
    /// against it. Only an exact match resolves; the rest become candidates.
    #[test]
    fn symbol_without_exact_match_lists_candidates() {
        let results = vec![
            search_result("RELIANCE.NS", "RELIANCE", "XNSE", Some("reliance")),
            search_result("TATA.NS", "TATA", "XNSE", Some("tata")),
        ];

        let (resolved, candidates) = resolve_symbol_from_search(&results, "A", None, "INR");

        assert!(resolved.is_none());
        let ids: Vec<_> = candidates.iter().map(|c| c.asset_id.as_str()).collect();
        assert_eq!(ids, ["reliance", "tata"]);
    }

    #[test]
    fn exact_match_resolves_even_when_not_first() {
        let results = vec![
            search_result("RELIANCE.NS", "RELIANCE", "XNSE", Some("reliance")),
            search_result("A", "A", "XNYS", None),
        ];

        let (resolved, candidates) = resolve_symbol_from_search(&results, "a", None, "USD");

        let resolved = resolved.expect("exact symbol resolves");
        assert_eq!(resolved.symbol, "A");
        assert_eq!(resolved.exchange_mic.as_deref(), Some("XNYS"));
        assert!(candidates.is_empty());
    }

    /// A candidate is picked again by its symbol and exchange: the same ticker
    /// already held on another exchange ranks first and must not take it.
    #[test]
    fn exchange_mic_picks_the_candidate_listing() {
        let results = vec![
            search_result("SHOP", "SHOP", "XNYS", Some("shop-nyse")),
            search_result("SHOP.TO", "SHOP", "XTSE", None),
        ];

        let (held, _) = resolve_symbol_from_search(&results, "SHOP", None, "CAD");
        let (picked, _) = resolve_symbol_from_search(&results, "SHOP", Some("xtse"), "CAD");
        let (missing, candidates) =
            resolve_symbol_from_search(&results, "SHOP", Some("XLON"), "CAD");

        assert_eq!(held.unwrap().asset_id, "shop-nyse");
        assert_eq!(picked.unwrap().exchange_mic.as_deref(), Some("XTSE"));
        assert!(missing.is_none());
        assert_eq!(candidates.len(), 2);
    }

    #[test]
    fn candidates_are_capped() {
        let results: Vec<_> = (0..8)
            .map(|i| search_result(&format!("X{i}"), &format!("X{i}"), "XNYS", None))
            .collect();

        let (resolved, candidates) = resolve_symbol_from_search(&results, "Y", None, "USD");

        assert!(resolved.is_none());
        assert_eq!(candidates.len(), MAX_SYMBOL_CANDIDATES);
    }

    #[test]
    fn test_get_subtypes_for_activity_type() {
        let subtypes = get_subtypes_for_activity_type("DIVIDEND");
        assert!(subtypes.iter().any(|s| s.value == "DRIP"));
        assert!(subtypes.iter().any(|s| s.value == "DIVIDEND_IN_KIND"));
        assert!(subtypes.iter().any(|s| s.value == "RETURN_OF_CAPITAL"));
        assert_eq!(subtypes.len(), 3); // DRIP, DIVIDEND_IN_KIND and RETURN_OF_CAPITAL

        let subtypes = get_subtypes_for_activity_type("INTEREST");
        assert!(subtypes.iter().any(|s| s.value == "STAKING_REWARD"));

        let credits = get_subtypes_for_activity_type("CREDIT");
        for value in ["BONUS", "REFUND", "REBATE", "REIMBURSEMENT"] {
            assert!(credits.iter().any(|s| s.value == value));
        }
        let subtypes = get_subtypes_for_activity_type("DEPOSIT");
        assert!(subtypes.is_empty());
    }

    fn buy_draft() -> ActivityDraft {
        ActivityDraft {
            activity_type: "BUY".to_string(),
            activity_date: "2024-01-15".to_string(),
            symbol: Some("AAPL".to_string()),
            asset_id: None,
            asset_name: None,
            exchange_mic: None,
            quote_ccy: None,
            instrument_type: None,
            provider_id: None,
            provider_symbol: None,
            quantity: Some(10.0),
            unit_price: Some(100.0),
            amount: None,
            fee: Some(5.0),
            tax: None,
            currency: "USD".to_string(),
            fx_rate: None,
            account_id: Some("acct-1".to_string()),
            account_name: None,
            subtype: None,
            notes: None,
            payee: None,
            price_source: "user".to_string(),
            pricing_mode: "MARKET".to_string(),
            is_custom_asset: false,
            asset_kind: None,
        }
    }

    #[test]
    fn trade_draft_without_stated_amount_stays_valid() {
        // A BUY draft with qty + price but no amount must validate: the
        // total is derived canonically at commit, never synthesized in the
        // draft (a local formula was wrong for SELL and blind to option
        // multipliers).
        let draft = buy_draft();
        let validation = validate_draft(&draft);
        assert!(validation.is_valid, "{:?}", validation);
    }

    fn split_draft() -> ActivityDraft {
        ActivityDraft {
            activity_type: "SPLIT".to_string(),
            quantity: None,
            unit_price: None,
            amount: Some(2.0),
            fee: None,
            price_source: "none".to_string(),
            ..buy_draft()
        }
    }

    #[test]
    fn split_draft_without_ratio_reports_missing_amount() {
        // Core stores a split's ratio in `amount` and rejects a split
        // without one, so this draft would fail at commit.
        let mut draft = split_draft();
        draft.quantity = Some(4.0);
        draft.amount = None;
        let validation = validate_draft(&draft);
        assert!(!validation.is_valid);
        assert_eq!(validation.missing_fields, vec!["amount".to_string()]);
    }

    #[test]
    fn split_draft_with_zero_or_non_finite_ratio_reports_missing_amount() {
        for ratio in [0.0, f64::NAN, f64::INFINITY] {
            let mut draft = split_draft();
            draft.amount = Some(ratio);
            let validation = validate_draft(&draft);
            assert_eq!(
                validation.missing_fields,
                vec!["amount".to_string()],
                "ratio {ratio}"
            );
        }
    }

    #[test]
    fn split_draft_needs_ratio_not_quantity() {
        // Core reads only `amount` for a split and takes its absolute value.
        assert!(validate_draft(&split_draft()).is_valid);

        let mut negative = split_draft();
        negative.amount = Some(-2.0);
        assert!(validate_draft(&negative).is_valid);
    }

    #[test]
    fn non_positive_fx_rate_is_invalid() {
        let mut draft = buy_draft();
        draft.fx_rate = Some(1.08);
        assert!(validate_draft(&draft).is_valid);

        draft.fx_rate = Some(0.0);
        let validation = validate_draft(&draft);
        assert!(!validation.is_valid);
        assert_eq!(validation.errors[0].field, "fx_rate");
    }

    #[test]
    fn audit_redaction_drops_draft_details() {
        let args = serde_json::json!({
            "activityType": "BUY", "symbol": "AAPL", "quantity": 10.0,
            "amount": 1502.5, "account": "Brokerage", "notes": "secret"
        });
        assert_eq!(
            RecordActivity.sanitize_args_for_audit(&args),
            serde_json::json!("[redacted]")
        );
    }
}
