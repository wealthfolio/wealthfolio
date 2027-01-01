//! Quote import tools (MCP-only).
//!
//! Save reviewed closing prices for existing assets, such as the unit prices a
//! statement reports for its closing date, so the portfolio's value on that
//! date can match the statement without changing activities. The preview
//! checks each row against its asset and the stored quote of its day; the
//! commit checks the rows again and saves them through the quote import
//! pipeline as manual quotes, which provider syncs do not overwrite. The
//! import queues one valuation recalculation per batch.

use std::sync::Arc;

use chrono::NaiveDate;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use wealthfolio_core::assets::QuoteMode;
use wealthfolio_core::quotes::{
    ImportValidationStatus, QuoteImportOutcome, QuoteImportPreview, QuoteImportRow,
};

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

/// Max quotes per call, so one call cannot force unbounded writes.
const MAX_QUOTES: usize = 100;

/// One reviewed quote, as prepare and commit take it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteImportInput {
    pub asset_id: String,
    pub date: String,
    /// A JSON number or a decimal string. Required unless `remove` is set,
    /// like `currency`.
    #[serde(default)]
    pub price: Option<Decimal>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteImportArgs {
    pub quotes: Vec<QuoteImportInput>,
}

/// The asset a row names.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteAssetDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub quote_ccy: String,
    pub quote_mode: QuoteMode,
}

/// The quote valuations use for the row's day.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredQuoteDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    pub currency: String,
    /// MANUAL for an entered quote, otherwise its provider (or BROKER).
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRowResult {
    pub index: usize,
    pub asset_id: String,
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    pub currency: String,
    pub outcome: QuoteImportOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<QuoteAssetDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existing: Option<StoredQuoteDto>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteImportSummary {
    pub total: usize,
    pub create: usize,
    pub update: usize,
    pub skip: usize,
    pub conflict: usize,
    pub invalid: usize,
    pub remove: usize,
}

/// Output for `prepare_quote_import`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareQuoteImportOutput {
    pub summary: QuoteImportSummary,
    pub rows: Vec<QuoteRowResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Recalculation {
    /// Quotes were saved or removed; valuations recalculate in the background.
    Queued,
    /// Nothing was saved or removed.
    None,
}

/// Output for `commit_quote_import`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitQuoteImportOutput {
    /// False when nothing was written: an invalid or conflicting row stopped
    /// the batch, or every write failed.
    pub committed: bool,
    /// Quotes written.
    pub saved: usize,
    /// Manual quotes deleted.
    pub removed: usize,
    pub summary: QuoteImportSummary,
    pub rows: Vec<QuoteRowResult>,
    pub recalculation: Recalculation,
    pub message: String,
}

fn parse_rows(args: serde_json::Value) -> Result<Vec<QuoteImportRow>, AgentToolError> {
    // Reject oversized batches from the raw array before deserializing it.
    let count = args
        .get("quotes")
        .and_then(|quotes| quotes.as_array())
        .map(Vec::len);
    if let Some(count) = count.filter(|count| *count > MAX_QUOTES) {
        return Err(AgentToolError::InvalidInput(format!(
            "Batch limited to {MAX_QUOTES} quotes, got {count}"
        )));
    }
    let args: QuoteImportArgs = serde_json::from_value(args)?;
    if args.quotes.is_empty() {
        return Err(AgentToolError::InvalidInput(
            "quotes must contain at least one quote".to_string(),
        ));
    }
    args.quotes
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            let (close, currency) = match (row.remove, row.price, row.currency) {
                (true, None, _) => (Decimal::ZERO, String::new()),
                (true, Some(_), _) => {
                    return Err(AgentToolError::InvalidInput(format!(
                        "Row {index}: a row with remove takes no price"
                    )))
                }
                (false, Some(price), Some(currency)) => (price, currency.trim().to_string()),
                (false, _, _) => {
                    return Err(AgentToolError::InvalidInput(format!(
                        "Row {index}: price and currency are required, unless remove is set"
                    )))
                }
            };
            Ok(QuoteImportRow {
                asset_id: row.asset_id.trim().to_string(),
                date: canonical_date(row.date.trim()),
                close,
                currency,
                overwrite: row.overwrite,
                remove: row.remove,
            })
        })
        .collect()
}

/// Zero-pad a date such as 2026-6-3, so results and quote ids use one
/// spelling; anything unparsable is left for the preview to report.
fn canonical_date(date: &str) -> String {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map(|date| date.to_string())
        .unwrap_or_else(|_| date.to_string())
}

fn row_result(index: usize, row: &QuoteImportRow, preview: &QuoteImportPreview) -> QuoteRowResult {
    QuoteRowResult {
        index,
        asset_id: row.asset_id.clone(),
        date: row.date.clone(),
        price: (!row.remove).then(|| row.close.to_f64()).flatten(),
        currency: match &preview.existing {
            Some(quote) if row.remove => quote.currency.clone(),
            _ => row.currency.clone(),
        },
        outcome: preview.outcome,
        asset: preview.asset.as_ref().map(|asset| QuoteAssetDto {
            symbol: asset
                .display_code
                .clone()
                .or_else(|| asset.instrument_symbol.clone()),
            name: asset.name.clone(),
            quote_ccy: asset.quote_ccy.clone(),
            quote_mode: asset.quote_mode,
        }),
        existing: preview.existing.as_ref().map(|quote| StoredQuoteDto {
            price: quote.close.to_f64(),
            currency: quote.currency.clone(),
            source: quote.data_source.clone(),
        }),
        errors: preview.errors.clone(),
    }
}

fn summarize(rows: &[QuoteRowResult]) -> QuoteImportSummary {
    let mut summary = QuoteImportSummary {
        total: rows.len(),
        ..QuoteImportSummary::default()
    };
    for row in rows {
        match row.outcome {
            QuoteImportOutcome::Create => summary.create += 1,
            QuoteImportOutcome::Update => summary.update += 1,
            QuoteImportOutcome::Skip => summary.skip += 1,
            QuoteImportOutcome::Conflict => summary.conflict += 1,
            QuoteImportOutcome::Invalid => summary.invalid += 1,
            QuoteImportOutcome::Remove => summary.remove += 1,
        }
    }
    summary
}

/// Check the rows against their assets and stored quotes.
fn preview(
    env: &dyn AgentEnvironment,
    rows: &[QuoteImportRow],
) -> Result<(Vec<QuoteImportPreview>, Vec<QuoteRowResult>), AgentToolError> {
    let previews = env
        .quote_service()
        .preview_quote_import(rows)
        .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
    let results = rows
        .iter()
        .zip(&previews)
        .enumerate()
        .map(|(index, (row, preview))| row_result(index, row, preview))
        .collect();
    Ok((previews, results))
}

fn quotes_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "quotes": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_QUOTES,
                "items": {
                    "type": "object",
                    "properties": {
                        "assetId": { "type": "string", "description": "Id of an existing investment asset, or of a manually priced alternative asset or liability (its value or balance). Tickers are not resolved here: get_asset returns the id for a ticker or name, and list_alternative_assets lists alternative assets and liabilities." },
                        "date": { "type": "string", "description": "Quote day as a date, such as 2026-06-30 (YYYY-MM-DD, in UTC). Not a word such as 'today', and not in the future." },
                        "price": { "type": "number", "minimum": 0, "description": "Closing (unit) price in the asset's quote currency. Above zero, except for a manually priced alternative asset or liability, whose value or balance can be 0 (a paid-off loan). Required unless remove is set." },
                        "currency": { "type": "string", "description": "The asset's quote currency, as prepare_quote_import shows it (minor units such as GBp are case-sensitive). Required unless remove is set." },
                        "overwrite": { "type": "boolean", "description": "Replace a stored quote of that day that has a different price. Set it only on rows whose replacement the user approved." },
                        "remove": { "type": "boolean", "description": "Remove the manual price stored for that day, such as one saved on the wrong date, instead of saving one. Give no price. Set it only on rows whose removal the user approved." }
                    },
                    "required": ["assetId", "date"]
                }
            }
        },
        "required": ["quotes"]
    })
}

/// Keep only asset ids, dates and counts of the arguments in the audit log, at
/// most `MAX_QUOTES` rows: never prices, and no extra field an agent attaches.
fn quotes_for_audit(args: &serde_json::Value) -> serde_json::Value {
    let rows = args
        .get("quotes")
        .and_then(|quotes| quotes.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let quotes: Vec<serde_json::Value> = rows
        .iter()
        .take(MAX_QUOTES)
        .map(|row| {
            json!({
                "assetId": row.get("assetId").and_then(|value| value.as_str()),
                "date": row.get("date").and_then(|value| value.as_str()),
            })
        })
        .collect();
    let count = |flag: &str| {
        rows.iter()
            .filter(|row| row.get(flag).and_then(|value| value.as_bool()) == Some(true))
            .count()
    };
    json!({
        "quotes": quotes,
        "quoteCount": rows.len(),
        "overwriteCount": count("overwrite"),
        "removeCount": count("remove"),
    })
}

/// Preview reviewed quotes without saving them.
pub struct PrepareQuoteImport;

#[async_trait::async_trait]
impl AgentTool for PrepareQuoteImport {
    fn name(&self) -> &'static str {
        "prepare_quote_import"
    }

    fn description(&self) -> &'static str {
        "Preview saving closing prices (quotes) for existing assets, such as the unit prices a statement reports for its closing date, or the value of a manually priced alternative asset or liability (a gold coin, a house, a mortgage balance) on a date, WITHOUT saving them. Each row names an asset by assetId (tickers are not resolved; get_asset returns the id for a ticker or name), a date (such as 2026-06-30, not in the future), the price and the asset's quote currency. Returns per row the asset, the quote valuations use for that day (price and source: MANUAL for an entered quote, otherwise its provider) and the outcome: create (no quote that day, or a provider price equal to the row's, which is saved as a manual quote so a later refetch cannot change it), skip (a manual quote with that price is already stored), update (a different price is stored and the row sets overwrite), conflict (a different price is stored and overwrite is not set), remove (the row sets remove: the manual price in existing is deleted, and that day falls back to a provider price or the last earlier price, and the asset has no value when none is left) or invalid (see errors: unknown asset, an asset that is neither an investment nor a manually priced alternative asset, bad or future date, a price that is not above zero (0 is allowed as the value of a manually priced alternative asset or liability), nothing manual to remove, currency other than the asset's quote currency, or a second row for the same asset and date). Show the outcomes to the user, set overwrite or remove only on rows whose replacement or removal they approved, then pass the same rows to commit_quote_import. Up to 100 rows."
    }

    fn input_schema(&self) -> serde_json::Value {
        quotes_schema()
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        // The preview returns stored quotes, so it needs read access alongside
        // the write scope, like the activity import preview.
        &[AgentScope::HoldingsRead, AgentScope::MarketDataWrite]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Draft
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        quotes_for_audit(args)
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let rows = parse_rows(args)?;
        let (_, rows) = preview(env.as_ref(), &rows)?;
        let output = PrepareQuoteImportOutput {
            summary: summarize(&rows),
            rows,
        };
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

/// Save reviewed quotes through the quote import pipeline.
pub struct CommitQuoteImport;

#[async_trait::async_trait]
impl AgentTool for CommitQuoteImport {
    fn name(&self) -> &'static str {
        "commit_quote_import"
    }

    fn description(&self) -> &'static str {
        "Save reviewed closing prices for existing assets as manual quotes, or remove manual quotes with remove rows. This MUTATES data: only call it after prepare_quote_import and the user's confirmation, with the same rows. The rows are checked again; if any is invalid or a conflict, nothing is saved or removed and committed is false. Rows whose price is already stored as a manual quote are skipped, so repeating a call is safe. A manual quote takes precedence over the provider price of its day and provider syncs do not overwrite it; creating or editing a BUY or SELL of a manually priced asset on that day replaces it with the trade price. Activities, quantities and cost basis are not changed. When quotes are saved or removed, recalculation is queued: valuations update in the background within a few seconds; check them with get_valuation_history or get_net_worth. Up to 100 rows."
    }

    fn input_schema(&self) -> serde_json::Value {
        quotes_schema()
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        // Runs the same preview before saving, so it needs read as well.
        &[AgentScope::HoldingsRead, AgentScope::MarketDataWrite]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        quotes_for_audit(args)
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let rows = parse_rows(args)?;
        let (previews, mut results) = preview(env.as_ref(), &rows)?;

        let output = |committed, saved, removed, results: Vec<QuoteRowResult>, message: &str| {
            let recalculation = if saved + removed > 0 {
                Recalculation::Queued
            } else {
                Recalculation::None
            };
            serde_json::to_value(CommitQuoteImportOutput {
                committed,
                saved,
                removed,
                summary: summarize(&results),
                rows: results,
                recalculation,
                message: message.to_string(),
            })
        };

        // Save nothing unless every row is reviewed and valid, as the
        // activity import does.
        if previews.iter().any(|preview| {
            matches!(
                preview.outcome,
                QuoteImportOutcome::Invalid | QuoteImportOutcome::Conflict
            )
        }) {
            return Ok(AgentToolResult {
                content: output(
                    false,
                    0,
                    0,
                    results,
                    "Nothing was saved: fix or remove invalid rows, and set overwrite only on conflicts the user approved.",
                )?,
            });
        }

        let writes: Vec<usize> = previews
            .iter()
            .enumerate()
            .filter(|(_, preview)| preview.outcome.writes())
            .map(|(index, _)| index)
            .collect();
        let removals: Vec<usize> = previews
            .iter()
            .enumerate()
            .filter(|(_, preview)| preview.outcome == QuoteImportOutcome::Remove)
            .map(|(index, _)| index)
            .collect();
        if writes.is_empty() && removals.is_empty() {
            return Ok(AgentToolResult {
                content: output(
                    true,
                    0,
                    0,
                    results,
                    "Every price is already stored; nothing to save.",
                )?,
            });
        }

        let mut saved = 0;
        if !writes.is_empty() {
            // import_quotes skips any day with a stored quote unless it may
            // overwrite: allow it only when a row lands on such a day (an approved
            // update, or an equal provider price saved as manual). A batch of rows
            // on empty days thus never replaces a quote stored after the check.
            let overwrite = writes
                .iter()
                .any(|&index| previews[index].existing.is_some());
            let imported = env
                .quote_service()
                .import_quotes(
                    writes
                        .iter()
                        .map(|&index| rows[index].to_import())
                        .collect(),
                    overwrite,
                )
                .await
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;

            for (&index, quote) in writes.iter().zip(&imported) {
                match &quote.validation_status {
                    ImportValidationStatus::Valid => saved += 1,
                    ImportValidationStatus::Warning(message) => {
                        results[index].outcome = QuoteImportOutcome::Conflict;
                        results[index].errors.push(message.clone());
                    }
                    ImportValidationStatus::Error(message) => {
                        results[index].outcome = QuoteImportOutcome::Invalid;
                        results[index].errors.push(message.clone());
                    }
                }
            }
        }
        // Removals come after the save, so a save that fails removes nothing.
        let mut removed = 0;
        for &index in &removals {
            let Some(quote) = &previews[index].existing else {
                continue;
            };
            match env.quote_service().delete_quote(&quote.id).await {
                Ok(()) => removed += 1,
                Err(error) => {
                    results[index].outcome = QuoteImportOutcome::Invalid;
                    results[index].errors.push(error.to_string());
                }
            }
        }
        if removed > 0 {
            super::recalculate_after_removal(env.as_ref()).await;
        }

        let done = saved + removed;
        let message = if done == 0 {
            "Nothing was saved or removed; see the rows' errors."
        } else if done < writes.len() + removals.len() {
            "Some rows were not saved or removed; see their errors. Recalculation is queued for the others: check valuations with get_valuation_history or get_net_worth in a few seconds."
        } else {
            "Quotes saved or removed. Recalculation is queued: check valuations with get_valuation_history or get_net_worth in a few seconds."
        };
        Ok(AgentToolResult {
            content: output(done > 0, saved, removed, results, message)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(asset_id: &str) -> serde_json::Value {
        json!({ "assetId": asset_id, "date": "2026-06-30", "price": 101.25, "currency": "EUR" })
    }

    #[test]
    fn quotes_must_be_present_and_bounded() {
        assert!(matches!(
            parse_rows(json!({ "quotes": [] })),
            Err(AgentToolError::InvalidInput(_))
        ));
        let oversized: Vec<_> = (0..=MAX_QUOTES).map(|_| row("a")).collect();
        assert!(matches!(
            parse_rows(json!({ "quotes": oversized })),
            Err(AgentToolError::InvalidInput(_))
        ));
        let parsed = parse_rows(json!({ "quotes": [{
            "assetId": " a ", "date": " 2026-06-30 ", "price": 101.25,
            "currency": " EUR ", "overwrite": true
        }] }))
        .unwrap();
        assert_eq!(
            parsed,
            vec![QuoteImportRow {
                asset_id: "a".to_string(),
                date: "2026-06-30".to_string(),
                close: Decimal::new(10125, 2),
                currency: "EUR".to_string(),
                overwrite: true,
                remove: false,
            }]
        );
    }

    #[test]
    fn dates_are_zero_padded() {
        let mut input = row("a");
        input["date"] = json!(" 2026-6-3 ");
        let parsed = parse_rows(json!({ "quotes": [input.clone()] })).unwrap();
        assert_eq!(parsed[0].date, "2026-06-03");
        input["date"] = json!("03/06/2026");
        let parsed = parse_rows(json!({ "quotes": [input] })).unwrap();
        assert_eq!(parsed[0].date, "03/06/2026");
    }

    #[test]
    fn a_row_saves_a_price_or_removes_one() {
        let parsed = parse_rows(json!({ "quotes": [
            { "assetId": "a", "date": "2026-06-30", "remove": true }
        ] }))
        .unwrap();
        assert!(parsed[0].remove);
        for row in [
            json!({ "assetId": "a", "date": "2026-06-30" }),
            json!({ "assetId": "a", "date": "2026-06-30", "price": 1 }),
            json!({ "assetId": "a", "date": "2026-06-30", "price": 1, "currency": "EUR", "remove": true }),
        ] {
            assert!(matches!(
                parse_rows(json!({ "quotes": [row] })),
                Err(AgentToolError::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn prices_keep_the_digits_sent() {
        for (price, expected) in [
            (json!(0.1), "0.1"),
            (json!(101.25), "101.25"),
            (json!(1234.5678), "1234.5678"),
            (json!("98.7650"), "98.7650"),
        ] {
            let mut input = row("a");
            input["price"] = price;
            let parsed = parse_rows(json!({ "quotes": [input] })).unwrap();
            assert_eq!(parsed[0].close.to_string(), expected);
        }
    }

    #[test]
    fn audit_keeps_only_asset_ids_dates_and_counts() {
        let mut first = row("asset-1");
        first["overwrite"] = json!(true);
        first["note"] = json!("statement total 12345.67");
        let args = json!({ "quotes": [first, row("asset-2")], "comment": "secret" });
        assert_eq!(
            CommitQuoteImport.sanitize_args_for_audit(&args),
            json!({
                "quotes": [
                    { "assetId": "asset-1", "date": "2026-06-30" },
                    { "assetId": "asset-2", "date": "2026-06-30" }
                ],
                "quoteCount": 2,
                "overwriteCount": 1,
                "removeCount": 0
            })
        );
        assert_eq!(
            PrepareQuoteImport.sanitize_args_for_audit(&args),
            CommitQuoteImport.sanitize_args_for_audit(&args)
        );

        let oversized: Vec<_> = (0..MAX_QUOTES + 5).map(|_| row("a")).collect();
        let audit = CommitQuoteImport.sanitize_args_for_audit(&json!({ "quotes": oversized }));
        assert_eq!(audit["quotes"].as_array().unwrap().len(), MAX_QUOTES);
        assert_eq!(audit["quoteCount"], MAX_QUOTES + 5);
    }

    #[test]
    fn prepare_and_commit_take_the_same_rows() {
        let schema = PrepareQuoteImport.input_schema();
        assert_eq!(schema, CommitQuoteImport.input_schema());
        assert_eq!(
            schema["properties"]["quotes"]["items"]["required"],
            json!(["assetId", "date"])
        );
        assert_eq!(schema["properties"]["quotes"]["maxItems"], MAX_QUOTES);
    }
}
