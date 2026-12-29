//! Interprets an activity statement for import review: reads the file, runs
//! an importer from `wealthfolio-statement-import` (the OFX normalizer for an
//! OFX or QFX statement; for a table, a built-in importer or the generic
//! column mapper), and turns each row's facts into an [`ActivityImport`].
//!
//! Account resolution, validation, asset resolution and duplicate keys stay
//! with the existing review and import steps.

use std::str::FromStr;

use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
pub use wealthfolio_statement_import::generic::GenericMapperConfig;
use wealthfolio_statement_import::generic::{GenericMapper, ParseSettings};
use wealthfolio_statement_import::ofx::OfxImporter;
use wealthfolio_statement_import::{
    builtin, schwab, wealthsimple, ActivityKind, Diagnostic, Interpretation, StatementDate,
    StatementImporter, StatementInput, StatementRow, StatementTable,
};

use super::activities_constants::{
    ACTIVITY_TYPE_ADJUSTMENT, ACTIVITY_TYPE_BUY, ACTIVITY_TYPE_CREDIT, ACTIVITY_TYPE_DEPOSIT,
    ACTIVITY_TYPE_DIVIDEND, ACTIVITY_TYPE_FEE, ACTIVITY_TYPE_INTEREST, ACTIVITY_TYPE_SELL,
    ACTIVITY_TYPE_SPLIT, ACTIVITY_TYPE_TAX, ACTIVITY_TYPE_TRANSFER_IN, ACTIVITY_TYPE_TRANSFER_OUT,
    ACTIVITY_TYPE_WITHDRAWAL,
};
use super::activities_model::ActivityImport;
use super::csv_parser::{parse_statement, ParseConfig};
use super::ofx_reader::{looks_like_ofx, read_ofx};
use crate::errors::{Error, ValidationError};
use crate::utils::occ_symbol::normalize_option_symbol;
use crate::Result;

/// How to read a statement file. The file's bytes travel apart from it, so
/// the web runtime can upload them as a file instead of in JSON.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterpretStatementRequest {
    /// How to read the file as a table, and its date and number formats.
    #[serde(default)]
    pub parse_config: ParseConfig,
    /// The template's mappings and the rows skipped in the mapping step. Its
    /// parse settings come from `parse_config`. Unused when `importer` is set
    /// or the file is an OFX statement.
    #[serde(default)]
    pub mapping: GenericMapperConfig,
    /// A built-in importer to run instead of the generic column mapper, by
    /// its id (see [`importer_for_template`]).
    #[serde(default)]
    pub importer: Option<String>,
    /// The user's IANA timezone. Dates without a time zone are placed in it;
    /// with none, in UTC.
    #[serde(default)]
    pub timezone: Option<String>,
}

/// The activities a statement describes, in source order, and what was left
/// out or could not be read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterpretedStatement {
    pub activities: Vec<InterpretedActivity>,
    pub diagnostics: Vec<InterpretDiagnostic>,
}

/// An [`ActivityImport`] as review receives it, with its source row. Numbers
/// are decimal strings, so the text review shows keeps every digit.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterpretedActivity {
    pub source_row: usize,
    pub line_number: Option<i32>,
    /// An ISO 8601 UTC instant, or the date cell as written when no format
    /// reads it.
    pub date: String,
    pub activity_type: Option<String>,
    pub subtype: Option<String>,
    pub symbol: Option<String>,
    pub symbol_name: Option<String>,
    pub isin: Option<String>,
    pub instrument_type: Option<String>,
    pub exchange_mic: Option<String>,
    pub quote_ccy: Option<String>,
    pub quote_mode: Option<String>,
    pub provider_id: Option<String>,
    pub provider_symbol: Option<String>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub quantity: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub unit_price: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub amount: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub fee: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub tax: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub fx_rate: Option<Decimal>,
    /// The row's currency; `None` when the file gives none.
    pub currency: Option<String>,
    /// The statement's account reference, as written; review resolves it.
    pub account_id: Option<String>,
    /// The statement's text, as the source gives it.
    pub description: Option<String>,
    /// The payee's name, as the source gives it.
    pub payee: Option<String>,
    pub comment: Option<String>,
    pub is_external: Option<bool>,
    /// The source's id for the row, such as an OFX transaction id scoped by
    /// its account; duplicates are matched by it.
    pub source_record_id: Option<String>,
}

/// A note about a row: from the importer, or a number core could not hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum InterpretDiagnostic {
    Statement(Diagnostic),
    Value(ValueDiagnostic),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ValueDiagnostic {
    /// A number outside what a decimal holds, such as `1e40`. The field is
    /// left empty.
    #[serde(rename_all = "camelCase")]
    InvalidNumber {
        source_row: usize,
        field: &'static str,
    },
}

/// The system import template each built-in importer replaces. An account
/// linked to one of these ids gets the importer for a file it detects, and
/// generic column mapping otherwise; the template's stored mapping is never
/// applied. The template row stays only as this link key: deleting it would
/// cascade to every account's link.
const IMPORTER_TEMPLATES: [(&str, &str); 2] = [
    (wealthsimple::ID, WEALTHSIMPLE_TEMPLATE_ID),
    (schwab::ID, SCHWAB_TEMPLATE_ID),
];

/// The seeded Wealthsimple template, retired in favour of its importer.
pub const WEALTHSIMPLE_TEMPLATE_ID: &str = "system_wealthsimple";

/// The seeded Charles Schwab template, retired in favour of its importer.
pub const SCHWAB_TEMPLATE_ID: &str = "system_schwab";

/// The built-in importer bound to a template id, if any.
pub fn importer_for_template(template_id: &str) -> Option<&'static str> {
    IMPORTER_TEMPLATES
        .iter()
        .find(|(_, template)| *template == template_id)
        .map(|(importer, _)| *importer)
}

/// Reads the statement and interprets it: an OFX or QFX statement with the
/// OFX normalizer, any other file as a table with the requested built-in
/// importer or the generic column mapper.
pub fn interpret_statement(
    content: &[u8],
    request: InterpretStatementRequest,
) -> Result<InterpretedStatement> {
    let timezone = parse_timezone(request.timezone.as_deref())?;
    let uses_column_mapping = request.importer.is_none();
    let interpretation = if looks_like_ofx(content) {
        let document = read_ofx(content)?;
        OfxImporter.interpret(&StatementInput::Ofx(&document))
    } else {
        interpret_table(content, request, timezone)?
    };
    Ok(to_interpreted_statement(
        interpretation,
        timezone,
        uses_column_mapping,
    ))
}

/// The price of a BUY or SELL whose row gives none: its amount divided by its
/// quantity. `None` for an option, whose amount also counts the contract
/// multiplier.
fn trade_price(activity: &InterpretedActivity) -> Option<Decimal> {
    let is_trade = matches!(
        activity.activity_type.as_deref(),
        Some(ACTIVITY_TYPE_BUY | ACTIVITY_TYPE_SELL)
    );
    let is_option = activity.instrument_type.as_deref() == Some("OPTION")
        || activity
            .symbol
            .as_deref()
            .is_some_and(|symbol| normalize_option_symbol(symbol).is_some());
    if !is_trade || is_option {
        return None;
    }
    activity
        .amount?
        .checked_div(activity.quantity?)
        .filter(|price| *price > Decimal::ZERO)
}

/// Reads the file as a table and runs the requested built-in importer, or
/// applies the template's mapping.
fn interpret_table(
    content: &[u8],
    request: InterpretStatementRequest,
    timezone: Option<Tz>,
) -> Result<Interpretation> {
    let importer = match request.importer.as_deref() {
        None => None,
        Some(id) => Some(builtin::importer(id).ok_or_else(|| {
            Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown statement importer '{id}'"
            )))
        })?),
    };
    // An importer reads numbers as the export writes them, so a workbook's
    // number cells are written with a point whatever the upload settings say.
    let parse_config = match importer {
        Some(_) => ParseConfig {
            decimal_separator: None,
            thousands_separator: None,
            ..request.parse_config.clone()
        },
        None => request.parse_config.clone(),
    };
    let parsed = parse_statement(content, &parse_config)?;
    let table = StatementInput::Table(StatementTable {
        headers: &parsed.headers,
        rows: &parsed.rows,
    });

    Ok(match importer {
        Some(importer) => importer.interpret(&table),
        None => {
            let mut config = request.mapping;
            config.parse_config = parse_settings(&request.parse_config);
            let reference = match timezone {
                Some(tz) => Utc::now().with_timezone(&tz).naive_local(),
                None => Utc::now().naive_utc(),
            };
            GenericMapper::new(config, reference).interpret(&table)
        }
    })
}

fn to_interpreted_statement(
    interpretation: Interpretation,
    timezone: Option<Tz>,
    uses_column_mapping: bool,
) -> InterpretedStatement {
    let mut diagnostics: Vec<InterpretDiagnostic> = interpretation
        .diagnostics
        .into_iter()
        .map(InterpretDiagnostic::Statement)
        .collect();
    let activities = interpretation
        .rows
        .into_iter()
        .map(|row| {
            let source_row = row.source_row;
            let (activity, invalid) = to_activity_import(row, timezone);
            // A built-in importer knows its export, so a price it leaves out
            // stays out. So does one that is there but doesn't fit.
            let infer_price = uses_column_mapping && !invalid.contains(&"unitPrice");
            diagnostics.extend(invalid.into_iter().map(|field| {
                InterpretDiagnostic::Value(ValueDiagnostic::InvalidNumber { source_row, field })
            }));
            let mut activity = InterpretedActivity::new(source_row, activity);
            if infer_price && activity.unit_price.is_none() {
                activity.unit_price = trade_price(&activity);
            }
            activity
        })
        .collect();

    InterpretedStatement {
        activities,
        diagnostics,
    }
}

fn parse_timezone(timezone: Option<&str>) -> Result<Option<Tz>> {
    match timezone.map(str::trim).filter(|tz| !tz.is_empty()) {
        None => Ok(None),
        Some(name) => name.parse::<Tz>().map(Some).map_err(|_| {
            Error::Validation(ValidationError::InvalidInput(format!(
                "Unknown timezone '{name}'"
            )))
        }),
    }
}

fn parse_settings(config: &ParseConfig) -> ParseSettings {
    let defaults = ParseSettings::default();
    ParseSettings {
        date_format: config.date_format.clone().unwrap_or(defaults.date_format),
        decimal_separator: config
            .decimal_separator
            .clone()
            .unwrap_or(defaults.decimal_separator),
        thousands_separator: config
            .thousands_separator
            .clone()
            .unwrap_or(defaults.thousands_separator),
    }
}

/// The stored activity type for a kind. Exhaustive: a new kind must be
/// mapped here before it compiles.
fn activity_type(kind: &ActivityKind) -> &str {
    match kind {
        ActivityKind::Buy => ACTIVITY_TYPE_BUY,
        ActivityKind::Sell => ACTIVITY_TYPE_SELL,
        ActivityKind::Split => ACTIVITY_TYPE_SPLIT,
        ActivityKind::Dividend => ACTIVITY_TYPE_DIVIDEND,
        ActivityKind::Interest => ACTIVITY_TYPE_INTEREST,
        ActivityKind::Deposit => ACTIVITY_TYPE_DEPOSIT,
        ActivityKind::Withdrawal => ACTIVITY_TYPE_WITHDRAWAL,
        ActivityKind::TransferIn => ACTIVITY_TYPE_TRANSFER_IN,
        ActivityKind::TransferOut => ACTIVITY_TYPE_TRANSFER_OUT,
        ActivityKind::Fee => ACTIVITY_TYPE_FEE,
        ActivityKind::Tax => ACTIVITY_TYPE_TAX,
        ActivityKind::Credit => ACTIVITY_TYPE_CREDIT,
        ActivityKind::Adjustment => ACTIVITY_TYPE_ADJUSTMENT,
        // Review flags a type it doesn't know.
        ActivityKind::Other(label) => label,
    }
}

/// Places a statement date on the UTC timeline, formatted as JavaScript's
/// `toISOString` did for the review step.
fn date_text(date: Option<StatementDate>, raw: String, timezone: Option<Tz>) -> String {
    let instant = match date {
        None => return raw,
        Some(StatementDate::Instant(instant)) => Some(instant),
        Some(StatementDate::Local(local)) => match timezone {
            None => Some(Utc.from_utc_datetime(&local)),
            Some(tz) => local_to_utc(local, tz),
        },
    };
    match instant {
        Some(instant) => instant.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        None => raw,
    }
}

/// JavaScript's rules for a wall-clock time: the earlier of two repeated
/// times, and in a gap the offset in effect before it.
fn local_to_utc(local: NaiveDateTime, tz: Tz) -> Option<DateTime<Utc>> {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(time) => Some(time.with_timezone(&Utc)),
        LocalResult::Ambiguous(earliest, _) => Some(earliest.with_timezone(&Utc)),
        LocalResult::None => {
            let before = local.checked_sub_signed(Duration::days(1))?;
            let offset = tz
                .from_local_datetime(&before)
                .earliest()?
                .offset()
                .to_owned();
            let utc = local.checked_sub_signed(Duration::seconds(i64::from(
                chrono::Offset::fix(&offset).local_minus_utc(),
            )))?;
            Some(Utc.from_utc_datetime(&utc))
        }
    }
}

/// Reads a mapper number; `None` when a decimal cannot hold it.
fn decimal(
    text: Option<String>,
    field: &'static str,
    invalid: &mut Vec<&'static str>,
) -> Option<Decimal> {
    let text = text?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    match Decimal::from_str(trimmed).or_else(|_| Decimal::from_scientific(trimmed)) {
        Ok(value) => Some(value),
        Err(_) => {
            invalid.push(field);
            None
        }
    }
}

/// Converts one row's facts. Returns the fields whose numbers didn't fit.
pub fn to_activity_import(
    row: StatementRow,
    timezone: Option<Tz>,
) -> (ActivityImport, Vec<&'static str>) {
    let mut invalid = Vec::new();
    let line_number = i32::try_from(row.source_row + 1).ok();
    let activity = ActivityImport {
        id: None,
        date: date_text(row.date, row.date_text, timezone),
        symbol: row.symbol.unwrap_or_default(),
        activity_type: row
            .kind
            .as_ref()
            .map(activity_type)
            .unwrap_or_default()
            .to_string(),
        quantity: decimal(row.quantity, "quantity", &mut invalid),
        unit_price: decimal(row.unit_price, "unitPrice", &mut invalid),
        // Review fills the default currency.
        currency: row.currency.unwrap_or_default(),
        fee: decimal(row.fee, "fee", &mut invalid),
        tax: decimal(row.tax, "tax", &mut invalid),
        amount: decimal(row.amount, "amount", &mut invalid),
        comment: row.comment,
        description: row.description,
        payee: row.payee,
        // The statement's reference; review maps it to an account.
        account_id: row.account,
        account_name: None,
        symbol_name: row.name,
        exchange_mic: row.listing.exchange_mic,
        quote_ccy: row.listing.quote_ccy,
        instrument_type: row.instrument_type,
        quote_mode: row.listing.quote_mode,
        provider_id: row.listing.provider_id,
        provider_symbol: row.listing.provider_symbol,
        errors: None,
        warnings: None,
        duplicate_of_id: None,
        duplicate_of_line_number: None,
        is_draft: true,
        is_valid: false,
        line_number,
        fx_rate: decimal(row.fx_rate, "fxRate", &mut invalid),
        subtype: row.subtype,
        asset_id: None,
        isin: row.isin,
        force_import: false,
        is_external: row.is_external,
        source_group_id: None,
        charges: None,
        source_record_id: row.source_record_id,
        metadata: None,
    };
    (activity, invalid)
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

impl InterpretedActivity {
    fn new(source_row: usize, activity: ActivityImport) -> Self {
        Self {
            source_row,
            line_number: activity.line_number,
            date: activity.date,
            activity_type: non_empty(activity.activity_type),
            subtype: activity.subtype,
            symbol: non_empty(activity.symbol),
            symbol_name: activity.symbol_name,
            isin: activity.isin,
            instrument_type: activity.instrument_type,
            exchange_mic: activity.exchange_mic,
            quote_ccy: activity.quote_ccy,
            quote_mode: activity.quote_mode,
            provider_id: activity.provider_id,
            provider_symbol: activity.provider_symbol,
            quantity: activity.quantity,
            unit_price: activity.unit_price,
            amount: activity.amount,
            fee: activity.fee,
            tax: activity.tax,
            fx_rate: activity.fx_rate,
            currency: non_empty(activity.currency),
            account_id: activity.account_id,
            description: activity.description,
            payee: activity.payee,
            comment: activity.comment,
            is_external: activity.is_external,
            source_record_id: activity.source_record_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use rust_decimal_macros::dec;
    use serde_json::json;

    fn local(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .and_then(|date| date.and_hms_opt(h, min, 0))
            .expect("valid test date")
    }

    #[test]
    fn every_kind_converts_to_its_activity_type() {
        let kinds = [
            (ActivityKind::Buy, "BUY"),
            (ActivityKind::Sell, "SELL"),
            (ActivityKind::Split, "SPLIT"),
            (ActivityKind::Dividend, "DIVIDEND"),
            (ActivityKind::Interest, "INTEREST"),
            (ActivityKind::Deposit, "DEPOSIT"),
            (ActivityKind::Withdrawal, "WITHDRAWAL"),
            (ActivityKind::TransferIn, "TRANSFER_IN"),
            (ActivityKind::TransferOut, "TRANSFER_OUT"),
            (ActivityKind::Fee, "FEE"),
            (ActivityKind::Tax, "TAX"),
            (ActivityKind::Credit, "CREDIT"),
            (ActivityKind::Adjustment, "ADJUSTMENT"),
            (ActivityKind::Other("UNKNOWN".into()), "UNKNOWN"),
        ];
        for (kind, expected) in kinds {
            let label = activity_type(&kind).to_string();
            assert_eq!(label, expected);
            // The label a template uses reads back as the same kind.
            assert_eq!(ActivityKind::from_label(&label), kind);
        }
    }

    #[test]
    fn date_only_values_are_local_midnight_in_the_client_timezone() {
        let date = Some(StatementDate::Local(local(2026, 1, 15, 0, 0)));
        let toronto: Tz = "America/Toronto".parse().expect("known zone");
        let berlin: Tz = "Europe/Berlin".parse().expect("known zone");
        assert_eq!(
            date_text(date, String::new(), Some(toronto)),
            "2026-01-15T05:00:00.000Z"
        );
        assert_eq!(
            date_text(date, String::new(), Some(berlin)),
            "2026-01-14T23:00:00.000Z"
        );
        assert_eq!(
            date_text(date, String::new(), None),
            "2026-01-15T00:00:00.000Z"
        );
    }

    #[test]
    fn wall_clock_times_follow_javascript_around_dst_changes() {
        let toronto: Tz = "America/Toronto".parse().expect("known zone");
        // Spring forward: 02:30 doesn't exist; JavaScript reads it with EST.
        let gap = Some(StatementDate::Local(local(2026, 3, 8, 2, 30)));
        assert_eq!(
            date_text(gap, String::new(), Some(toronto)),
            "2026-03-08T07:30:00.000Z"
        );
        // Fall back: 01:30 happens twice; JavaScript takes the first (EDT).
        let repeated = Some(StatementDate::Local(local(2026, 11, 1, 1, 30)));
        assert_eq!(
            date_text(repeated, String::new(), Some(toronto)),
            "2026-11-01T05:30:00.000Z"
        );
    }

    #[test]
    fn unread_dates_keep_the_cell_text() {
        assert_eq!(date_text(None, "soon".into(), None), "soon");
    }

    #[test]
    fn numbers_keep_their_digits_and_oversized_ones_are_reported() {
        let row = StatementRow {
            source_row: 4,
            quantity: Some("1.50".into()),
            amount: Some("1e40".into()),
            fx_rate: Some("1.5e3".into()),
            ..StatementRow::default()
        };
        let (activity, invalid) = to_activity_import(row, None);
        assert_eq!(
            activity.quantity.map(|d| d.to_string()),
            Some("1.50".into())
        );
        assert_eq!(activity.amount, None);
        assert_eq!(activity.fx_rate.map(|d| d.to_string()), Some("1500".into()));
        assert_eq!(invalid, vec!["amount"]);
        assert_eq!(activity.line_number, Some(5));
    }

    #[test]
    fn unknown_timezone_is_rejected() {
        assert!(parse_timezone(Some("Mars/Olympus")).is_err());
        assert_eq!(parse_timezone(Some("")).ok(), Some(None));
    }

    #[test]
    fn interprets_a_csv_with_a_template() {
        let content = "Date,Type,Symbol,Qty,Price,Amount,Currency\n\
                       2026-01-15,Buy,AAPL,10,150.25,,USD\n\
                       2026-01-16,Skip me,,,,,\n\
                       2026-01-17,Deposit,,,,\"1,000.50\",\n";
        let request: InterpretStatementRequest = serde_json::from_value(json!({
            "parseConfig": { "dateFormat": "auto" },
            "mapping": {
                "fieldMappings": {
                    "date": "Date",
                    "activityType": "Type",
                    "symbol": "Symbol",
                    "quantity": "Qty",
                    "unitPrice": "Price",
                    "amount": "Amount",
                    "currency": "Currency",
                    "account": null
                },
                "activityMappings": {
                    "BUY": ["Buy"],
                    "DEPOSIT": ["Deposit"],
                    "_SKIP_": ["Skip me"]
                },
                "symbolMappings": {},
            },
            "timezone": "America/Toronto"
        }))
        .expect("request deserializes");

        let result = interpret_statement(content.as_bytes(), request).expect("interprets");
        let value = serde_json::to_value(&result).expect("serializes");
        let activities = value["activities"].as_array().expect("activities");
        assert_eq!(activities.len(), 2);
        assert_eq!(activities[0]["date"], "2026-01-15T05:00:00.000Z");
        assert_eq!(activities[0]["activityType"], "BUY");
        assert_eq!(activities[0]["symbol"], "AAPL");
        assert_eq!(activities[0]["quantity"], "10");
        assert_eq!(activities[0]["unitPrice"], "150.25");
        assert_eq!(activities[0]["currency"], "USD");
        assert_eq!(activities[0]["lineNumber"], 1);
        assert_eq!(activities[1]["sourceRow"], 2);
        assert_eq!(activities[1]["activityType"], "DEPOSIT");
        assert_eq!(activities[1]["amount"], "1000.50");
        assert!(activities[1]["currency"].is_null());
        assert_eq!(
            value["diagnostics"],
            json!([{ "kind": "skipped", "sourceRow": 1, "reason": "mappedToSkip" }])
        );
    }

    #[test]
    fn a_mapped_trade_without_a_price_takes_it_from_the_amount() {
        let content = "Date,Type,Symbol,Kind,Qty,Price,Amount\n\
                       2025-12-23,BUY,SOL,CRYPTO,0.3,,30.46895\n\
                       2025-12-23,SELL,AAPL,,-4,,\"1,000.00\"\n\
                       2025-12-23,BUY,AAPL,,4,200,1000\n\
                       2025-12-23,BUY,AAPL,,4,0,1000\n\
                       2025-12-23,BUY,AAPL,,4,10000000000000000000000000000000000000000,1000\n\
                       2025-12-23,BUY,AAPL,,0,,1000\n\
                       2025-12-23,BUY,AAPL,,4,,\n\
                       2025-12-23,BUY,AAPL,,4,,0\n\
                       2025-12-23,DIVIDEND,AAPL,,4,,1000\n\
                       2025-12-23,BUY,AAPL call,OPTION,1,,250\n\
                       2025-12-23,BUY,AAPL260116C00150000,,1,,250\n";
        let request: InterpretStatementRequest = serde_json::from_value(json!({
            "mapping": {
                "fieldMappings": {
                    "date": "Date",
                    "activityType": "Type",
                    "symbol": "Symbol",
                    "instrumentType": "Kind",
                    "quantity": "Qty",
                    "unitPrice": "Price",
                    "amount": "Amount"
                },
                "activityMappings": {
                    "BUY": ["BUY"],
                    "SELL": ["SELL"],
                    "DIVIDEND": ["DIVIDEND"]
                }
            }
        }))
        .expect("request deserializes");

        let result = interpret_statement(content.as_bytes(), request).expect("interprets");
        let prices: Vec<Option<String>> = result
            .activities
            .iter()
            .map(|row| {
                row.unit_price
                    .map(|price| price.round_dp(8).normalize().to_string())
            })
            .collect();
        assert_eq!(
            prices,
            [
                Some("101.56316667"),
                Some("250"),
                // A price in the file is kept, a zero one too.
                Some("200"),
                Some("0"),
                // A price that doesn't fit is reported, not replaced.
                None,
                // Nothing to divide.
                None,
                None,
                None,
                // Not a trade.
                None,
                // An option's amount covers a whole contract, not one share.
                None,
                None,
            ]
            .map(|price| price.map(str::to_string))
        );
    }

    #[test]
    fn prices_a_delta_export_that_has_no_price_column() {
        let content = r#""Date","Way","Base amount","Base currency (name)","Base type","Quote amount","Quote currency","Exchange","Sent/Received from","Sent to","Fee amount","Fee currency (name)","Broker","Notes","Sync Base Holding","Leverage Metadata"
"2025-12-23T17:57:00.000Z","BUY",0.3,"SOL* (Solana)","CRYPTO",30.46895,"USD","DGA",,,0.4,"USD",,,false,"#;
        let request: InterpretStatementRequest = serde_json::from_value(json!({
            "mapping": {
                "fieldMappings": {
                    "date": "Date",
                    "activityType": "Way",
                    "symbol": "Base currency (name)",
                    "instrumentType": "Base type",
                    "quantity": "Base amount",
                    "amount": "Quote amount",
                    "currency": "Quote currency",
                    "fee": "Fee amount"
                },
                "activityMappings": { "BUY": ["BUY"] },
                "symbolMappings": { "SOL* (Solana)": "SOL" }
            }
        }))
        .expect("request deserializes");

        let result = interpret_statement(content.as_bytes(), request).expect("interprets");
        let trade = &result.activities[0];
        assert_eq!(trade.symbol.as_deref(), Some("SOL"));
        assert_eq!(trade.quantity, Some(dec!(0.3)));
        assert_eq!(trade.amount, Some(dec!(30.46895)));
        assert_eq!(trade.fee, Some(dec!(0.4)));
        let price = trade.unit_price.expect("priced");
        assert_eq!(price.round_dp(8), dec!(101.56316667));
    }

    fn ofx_fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../statement-import/tests/fixtures/ofx")
            .join(name);
        std::fs::read(path).expect("fixture exists")
    }

    fn wealthsimple_fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../statement-import/src/wealthsimple/fixtures")
            .join(name);
        std::fs::read(path).expect("fixture exists")
    }

    fn interpret_ofx(name: &str, timezone: &str) -> serde_json::Value {
        let request: InterpretStatementRequest =
            serde_json::from_value(json!({ "timezone": timezone })).expect("request");
        let result = interpret_statement(&ofx_fixture(name), request).expect("interprets");
        serde_json::to_value(result).expect("serializes")
    }

    /// Lot 3 acceptance: an OFX 1.x (SGML) file and an OFX 2.x (XML) file of
    /// the same statement give the same rows.
    #[test]
    fn sgml_and_xml_ofx_statements_give_the_same_rows() {
        for timezone in ["America/Toronto", "Europe/Berlin"] {
            let sgml = interpret_ofx("bank-statement-sgml.ofx", timezone);
            let xml = interpret_ofx("bank-statement-xml.ofx", timezone);
            assert_eq!(sgml, xml, "{timezone}");
        }
        let rows = interpret_ofx("bank-statement-sgml.ofx", "America/Toronto");
        assert_eq!(
            rows["activities"][0],
            json!({
                "sourceRow": 0,
                "lineNumber": 1,
                // The posted day, at midnight in the user's timezone.
                "date": "2026-01-05T05:00:00.000Z",
                "activityType": "DEPOSIT",
                "subtype": null,
                "symbol": null,
                "symbolName": null,
                "isin": null,
                "instrumentType": null,
                "exchangeMic": null,
                "quoteCcy": null,
                "quoteMode": null,
                "providerId": null,
                "providerSymbol": null,
                "quantity": null,
                "unitPrice": null,
                "amount": "2500.00",
                "fee": null,
                "tax": null,
                "fxRate": null,
                "currency": "USD",
                "accountId": "000123456789",
                "description": "ACME PAYROLL - Salary & bonus",
                "payee": null,
                "comment": null,
                "isExternal": null,
                "sourceRecordId": "ofx:bank:021000021:000123456789:202601050001"
            })
        );
        let types: Vec<&str> = rows["activities"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| row["activityType"].as_str().expect("type"))
            .collect();
        assert_eq!(types, vec!["DEPOSIT", "WITHDRAWAL", "INTEREST"]);
        assert_eq!(rows["diagnostics"], json!([]));
    }

    /// Lot 3 acceptance: accounts that reuse a transaction id get different
    /// ids; a correction is reported for review, not applied or skipped.
    #[test]
    fn ofx_ids_are_scoped_by_account_and_corrections_are_reported() {
        let value = interpret_ofx("several-accounts.ofx", "UTC");
        let rows = value["activities"].as_array().expect("rows");
        let summary: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|row| {
                (
                    row["accountId"].as_str().expect("account"),
                    row["activityType"].as_str().expect("type"),
                    row["sourceRecordId"].as_str().expect("id"),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("5550001", "WITHDRAWAL", "ofx:bank:000312345:5550001:1001"),
                ("5550001", "WITHDRAWAL", "ofx:bank:000312345:5550001:1002"),
                ("5550002", "INTEREST", "ofx:bank:000312345:5550002:1001"),
                (
                    "4500000000001234",
                    "WITHDRAWAL",
                    "ofx:cc:4500000000001234:C-1"
                ),
                (
                    "4500000000001234",
                    "TRANSFER_IN",
                    "ofx:cc:4500000000001234:C-2"
                ),
            ]
        );
        assert_eq!(
            value["diagnostics"],
            json!([{
                "kind": "correction",
                "sourceRow": 1,
                "action": "REPLACE",
                "correctedId": "1001"
            }])
        );
    }

    /// Lot 3 acceptance: an investment statement is refused with a clear
    /// message, at upload and at interpretation.
    #[test]
    fn ofx_investment_statements_are_refused() {
        let content = ofx_fixture("investment-statement.ofx");
        let request: InterpretStatementRequest =
            serde_json::from_value(json!({})).expect("request");
        let error = interpret_statement(&content, request).expect_err("refused");
        assert!(
            error.to_string().contains("investment statement"),
            "{error}"
        );
        let error = parse_statement(&content, &ParseConfig::default()).expect_err("refused");
        assert!(
            error.to_string().contains("investment statement"),
            "{error}"
        );
    }

    /// Upload shows an OFX file's transactions as a table, one row per row
    /// the interpreter returns, and says the file is OFX.
    #[test]
    fn parse_reports_an_ofx_statement_and_its_transactions() {
        let parsed = parse_statement(
            &ofx_fixture("several-accounts.ofx"),
            &ParseConfig::default(),
        )
        .expect("parses");
        assert_eq!(parsed.format.as_deref(), Some("ofx"));
        assert_eq!(parsed.headers[0], "ACCTID");
        assert_eq!(parsed.row_count, 5);
        let accounts: Vec<&str> = parsed.rows.iter().map(|row| row[0].as_str()).collect();
        assert_eq!(
            accounts,
            vec![
                "5550001",
                "5550001",
                "5550002",
                "4500000000001234",
                "4500000000001234"
            ]
        );
        assert_eq!(
            serde_json::to_value(&parsed).expect("json")["statementAccounts"],
            json!([
                { "reference": "5550001", "transactionCount": 2 },
                { "reference": "5550002", "transactionCount": 1 },
                { "reference": "4500000000001234", "transactionCount": 2 }
            ])
        );
        let csv =
            parse_statement(b"Date,Amount\n2026-01-01,1\n", &ParseConfig::default()).expect("csv");
        assert_eq!(csv.format, None);
        let csv_json = serde_json::to_value(&csv).expect("json");
        let csv_fields = csv_json.as_object().expect("object");
        assert!(!csv_fields.contains_key("format"));
        assert!(!csv_fields.contains_key("statementAccounts"));
    }

    #[test]
    fn runs_the_requested_importer_instead_of_the_mapping() {
        let request: InterpretStatementRequest = serde_json::from_value(json!({
            "parseConfig": {},
            // A stored mapping is ignored when an importer runs.
            "mapping": { "fieldMappings": { "date": "settlement_date" } },
            "importer": "wealthsimple",
            "timezone": "America/Toronto"
        }))
        .expect("request deserializes");
        let result = interpret_statement(&wealthsimple_fixture("activities-january.csv"), request)
            .expect("interprets");
        let value = serde_json::to_value(&result).expect("serializes");
        let activities = value["activities"].as_array().expect("activities");
        assert_eq!(activities.len(), 16);
        // 14:30:12 in Toronto.
        assert_eq!(activities[1]["date"], "2026-01-05T19:30:12.000Z");
        assert_eq!(activities[1]["activityType"], "BUY");
        assert_eq!(activities[1]["amount"], "1205.00");
        assert_eq!(activities[1]["accountId"], "WK0000001CAD");
        assert_eq!(activities[1]["description"], "Vanguard S&P 500 Index ETF");
        assert_eq!(activities[2]["activityType"], "TRANSFER_OUT");
        assert_eq!(activities[2]["subtype"], "FxExchange");
        assert_eq!(activities[2]["isExternal"], false);
        assert_eq!(activities[13]["activityType"], "ADJUSTMENT");
        assert_eq!(activities[13]["subtype"], "RETURN_OF_CAPITAL");
        assert_eq!(value["diagnostics"], json!([]));
    }

    #[test]
    fn reports_unknown_types_from_the_importer() {
        let request: InterpretStatementRequest =
            serde_json::from_value(json!({ "importer": "wealthsimple" })).expect("request");
        let result =
            interpret_statement(&wealthsimple_fixture("edge-cases.csv"), request).expect("runs");
        let value = serde_json::to_value(&result).expect("serializes");
        assert_eq!(value["activities"].as_array().map(Vec::len), Some(22));
        assert!(value["activities"][9]["activityType"].is_null());
        assert_eq!(
            value["diagnostics"],
            json!([
                { "kind": "unknownType", "sourceRow": 9, "raw": "MysteryEvent" },
                { "kind": "unknownType", "sourceRow": 10, "raw": "CorporateAction (MERGER)" },
                { "kind": "unknownType", "sourceRow": 17, "raw": "LegacyCorporateAction (NAME_CHANGE)" },
                { "kind": "unknownType", "sourceRow": 18, "raw": "LegacyCorporateAction (NAME_CHANGE)" },
                { "kind": "unknownType", "sourceRow": 19, "raw": "Correction (ANOMALY)" }
            ])
        );
        // The option contract leaves as an expiry does; the write-off is a fee.
        assert_eq!(value["activities"][16]["activityType"], "ADJUSTMENT");
        assert_eq!(value["activities"][16]["subtype"], "OPTION_EXPIRY");
        assert_eq!(value["activities"][20]["activityType"], "FEE");
        // The staking reward reaches core as asset-backed income in the coin.
        let reward = &value["activities"][12];
        assert_eq!(reward["activityType"], "INTEREST");
        assert_eq!(reward["subtype"], "STAKING_REWARD");
        assert_eq!(reward["instrumentType"], "CRYPTO");
    }

    #[test]
    fn rejects_an_unknown_importer() {
        let request: InterpretStatementRequest =
            serde_json::from_value(json!({ "importer": "nope" })).expect("request");
        assert!(interpret_statement(b"a,b\n1,2\n", request).is_err());
    }

    #[test]
    fn binds_each_importer_to_its_retired_template() {
        assert_eq!(
            importer_for_template(WEALTHSIMPLE_TEMPLATE_ID),
            Some("wealthsimple")
        );
        assert_eq!(importer_for_template(SCHWAB_TEMPLATE_ID), Some("schwab"));
        assert_eq!(importer_for_template("system_td_webbroker"), None);
        assert_eq!(importer_for_template("acct_123"), None);
        // Every bound importer exists.
        for (importer, _) in IMPORTER_TEMPLATES {
            assert!(builtin::importer(importer).is_some());
        }
    }

    #[test]
    fn the_parse_reports_the_importers_it_detects() {
        let parsed = parse_statement(
            &wealthsimple_fixture("activities-january.csv"),
            &ParseConfig::default(),
        )
        .expect("parses");
        assert_eq!(parsed.detected_importers, vec!["wealthsimple".to_string()]);
        let value = serde_json::to_value(&parsed).expect("serializes");
        assert_eq!(value["detectedImporters"], json!(["wealthsimple"]));

        let other = parse_statement(
            b"Date,Type,Amount\n2026-01-01,BUY,5\n",
            &ParseConfig::default(),
        )
        .expect("parses");
        assert!(other.detected_importers.is_empty());
    }

    fn schwab_fixture(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../statement-import/src/schwab/fixtures")
            .join(name);
        std::fs::read(path).expect("fixture exists")
    }

    fn interpret_schwab(content: &[u8]) -> InterpretedStatement {
        let request: InterpretStatementRequest = serde_json::from_value(json!({
            "importer": "schwab",
            "timezone": "America/Toronto"
        }))
        .expect("request");
        interpret_statement(content, request).expect("interprets")
    }

    #[test]
    fn reads_a_schwab_history_under_its_title_line() {
        let content = schwab_fixture("history-2022.csv");
        let parsed = parse_statement(&content, &ParseConfig::default()).expect("parses");
        assert_eq!(parsed.headers[0], "Date");
        assert_eq!(parsed.detected_importers, vec!["schwab".to_string()]);
        // The title is not a setting the next file should inherit.
        assert_eq!(parsed.detected_config.skip_top_rows, Some(0));

        let statement = interpret_schwab(&content);
        let types: Vec<_> = statement
            .activities
            .iter()
            .map(|row| row.activity_type.as_deref().unwrap_or_default())
            .collect();
        assert_eq!(types, ["BUY", "DIVIDEND", "INTEREST"]);
        assert_eq!(statement.activities[0].date, "2022-04-01T04:00:00.000Z");
        let value = serde_json::to_value(&statement).expect("serializes");
        assert_eq!(
            value["diagnostics"],
            json!([{ "kind": "skipped", "sourceRow": 3, "reason": "summaryRow" }])
        );
    }

    #[test]
    fn keeps_the_users_own_header_settings_for_a_titled_file() {
        // A saved mapping that already skips the title reads the same table.
        let content = schwab_fixture("history-2022.csv");
        let config = ParseConfig {
            skip_top_rows: Some(1),
            ..ParseConfig::default()
        };
        let parsed = parse_statement(&content, &config).expect("parses");
        assert_eq!(parsed.headers[0], "Date");
        assert_eq!(parsed.rows.len(), 4);

        // A title only Schwab's importer knows stays a row for other files.
        let parsed = parse_statement(
            b"Statement for account 1\nDate,Type,Amount\n2026-01-01,BUY,5\n",
            &ParseConfig::default(),
        )
        .expect("parses");
        assert_eq!(parsed.headers[0], "Statement for account 1");
    }

    #[test]
    fn decodes_a_schwab_history_saved_as_windows_1252_or_with_a_bom() {
        let utf8 = schwab_fixture("history-2022.csv");
        let text = String::from_utf8(utf8).expect("fixture is UTF-8");
        let text = text.replace("SAMPLE CORP", "SOCIÉTÉ SAMPLE…");

        // Windows-1252: É is 0xC9, … is 0x85.
        let cp1252: Vec<u8> = text
            .chars()
            .map(|c| match c {
                'É' => 0xC9,
                '…' => 0x85,
                c => u8::try_from(c).expect("ASCII"),
            })
            .collect();
        // UTF-8 with a BOM; the fixture already ends its lines with CRLF.
        assert!(text.contains("\r\n"));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend(text.into_bytes());

        for content in [cp1252, bom] {
            let parsed = parse_statement(&content, &ParseConfig::default()).expect("parses");
            assert_eq!(parsed.detected_importers, vec!["schwab".to_string()]);
            let statement = interpret_schwab(&content);
            let buy = &statement.activities[0];
            assert_eq!(buy.activity_type.as_deref(), Some("BUY"));
            assert_eq!(buy.description.as_deref(), Some("SOCIÉTÉ SAMPLE…"));
            assert_eq!(buy.amount, Some(Decimal::new(150000, 2)));
        }
    }

    #[test]
    fn names_a_schwab_export_its_importer_does_not_read() {
        for (file, kind) in [
            ("equity-awards.csv", "schwabEquityAwards"),
            ("bank-checking.csv", "schwabBank"),
            ("positions.csv", "schwabPositions"),
            ("realized-lot-details.csv", "schwabRealizedGainLoss"),
        ] {
            let parsed =
                parse_statement(&schwab_fixture(file), &ParseConfig::default()).expect(file);
            assert!(parsed.detected_importers.is_empty(), "{file}");
            let value = serde_json::to_value(&parsed).expect("serializes");
            assert_eq!(
                value["unsupportedStatement"],
                json!({ "importer": "schwab", "kind": kind }),
                "{file}"
            );
        }
        let history = parse_statement(
            &schwab_fixture("history-current.csv"),
            &ParseConfig::default(),
        )
        .expect("parses");
        let value = serde_json::to_value(&history).expect("serializes");
        assert!(value.get("unsupportedStatement").is_none());
    }

    /// Rows the TypeScript converter produced for the same inputs, under two
    /// timezones. Written by `statement-parity.generate.test.ts` before that
    /// converter was removed.
    #[test]
    fn matches_the_typescript_converter() {
        use serde_json::Value;
        use std::collections::BTreeMap;
        use wealthfolio_statement_import::generic::GenericMapper;

        const NUMERIC: [&str; 6] = ["quantity", "unitPrice", "amount", "fee", "tax", "fxRate"];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/statement-import-parity");
        let read = |name: &str| -> Value {
            let text = std::fs::read_to_string(dir.join(name)).expect("fixture exists");
            serde_json::from_str(&text).expect("fixture is JSON")
        };
        let cases = read("cases.json");
        let reference = NaiveDateTime::parse_from_str(
            cases["reference"].as_str().expect("reference"),
            "%Y-%m-%dT%H:%M:%S",
        )
        .expect("reference date");

        let mut mismatches = Vec::new();
        let mut number_text = BTreeMap::<String, usize>::new();
        let mut compared = 0usize;
        for file in [
            "expected-America_Toronto.json",
            "expected-Europe_Berlin.json",
        ] {
            let expected = read(file);
            let tz: Tz = expected["timezone"]
                .as_str()
                .and_then(|name| name.parse().ok())
                .expect("timezone");
            for case in cases["cases"].as_array().expect("cases") {
                let name = case["name"].as_str().expect("name");
                let mut config: GenericMapperConfig =
                    serde_json::from_value(case["mapping"].clone()).expect("mapping");
                config.parse_config =
                    serde_json::from_value(case["parseConfig"].clone()).expect("parse config");
                let headers: Vec<String> =
                    serde_json::from_value(case["headers"].clone()).expect("headers");
                let rows: Vec<Vec<String>> =
                    serde_json::from_value(case["rows"].clone()).expect("rows");
                let table = StatementTable {
                    headers: &headers,
                    rows: &rows,
                };
                let actual: Vec<Value> = GenericMapper::new(config, reference)
                    .interpret(&StatementInput::Table(table))
                    .rows
                    .into_iter()
                    .map(|row| {
                        let source_row = row.source_row;
                        let (activity, _) = to_activity_import(row, Some(tz));
                        let mut value =
                            serde_json::to_value(InterpretedActivity::new(source_row, activity))
                                .expect("serializes");
                        if let Value::Object(map) = &mut value {
                            map.retain(|key, field| !field.is_null() && key != "lineNumber");
                        }
                        value
                    })
                    .collect();
                let wanted = expected["expected"][name]
                    .as_array()
                    .expect("expected rows");
                if actual.len() != wanted.len() {
                    mismatches.push(format!(
                        "{file} {name}: {} rows, expected {}",
                        actual.len(),
                        wanted.len()
                    ));
                    continue;
                }
                for (got, want) in actual.iter().zip(wanted) {
                    compared += 1;
                    let (Value::Object(got), Value::Object(want)) = (got, want) else {
                        unreachable!("rows are objects");
                    };
                    // The converter predates notes: the templates map the
                    // statement's text as the comment, which now fills the
                    // description, kept as the file gives it where the
                    // comment was trimmed.
                    let mut want = want.clone();
                    if let Some(text) = want.remove("comment") {
                        want.insert("description".to_string(), text);
                    }
                    let want = &want;
                    let mut got = got.clone();
                    if let Some(Value::String(text)) = got.get_mut("description") {
                        *text = text.trim().to_string();
                    }
                    let got = &got;
                    let keys: std::collections::BTreeSet<&String> =
                        got.keys().chain(want.keys()).collect();
                    for key in keys {
                        let (g, w) = (got.get(key), want.get(key));
                        if g == w {
                            continue;
                        }
                        let as_decimal = |v: Option<&Value>| {
                            v.and_then(Value::as_str).and_then(|t| {
                                Decimal::from_str(t)
                                    .or_else(|_| Decimal::from_scientific(t))
                                    .ok()
                            })
                        };
                        if NUMERIC.contains(&key.as_str())
                            && as_decimal(g).is_some()
                            && as_decimal(g) == as_decimal(w)
                        {
                            let pair = format!(
                                "{} -> {}",
                                w.unwrap_or(&Value::Null),
                                g.unwrap_or(&Value::Null)
                            );
                            *number_text.entry(pair).or_default() += 1;
                            continue;
                        }
                        mismatches.push(format!(
                            "{file} {name} row {}: {key}: rust {:?}, ts {:?}",
                            want["sourceRow"], g, w
                        ));
                    }
                }
            }
        }
        // Equal decimals written differently, e.g. "+5" read as "5".
        eprintln!("compared {compared} rows; number text normalized: {number_text:?}");
        assert!(
            mismatches.is_empty(),
            "{} differences:\n{}",
            mismatches.len(),
            mismatches
                .iter()
                .take(80)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}
