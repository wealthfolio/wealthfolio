//! The generic column mapper: an import template's configuration applied to
//! a table. Ported from the frontend's `createDraftActivities`; it reads each
//! row the way that converter did, so a file imported again keeps its
//! duplicate keys.
//!
//! It never matches in `detect`: it runs only when a template is chosen or
//! applies.

mod config;

pub use config::{FieldMapping, GenericMapperConfig, OrderedMap, ParseSettings, SymbolMappingMeta};

use std::collections::{HashMap, HashSet};

use chrono::NaiveDateTime;

use crate::dates::{self, DateOrder};
use crate::js;
use crate::numbers;
use crate::symbols::{self, normalize_label};
use crate::{
    ActivityKind, Diagnostic, Interpretation, Listing, SkipReason, StatementImporter,
    StatementInput, StatementRow, StatementTable,
};

/// The activity-mapping target that leaves a row out.
pub const ACTIVITY_SKIP: &str = "_SKIP_";

/// Template field names (the keys of `fieldMappings`).
pub mod fields {
    pub const DATE: &str = "date";
    pub const ACCOUNT: &str = "account";
    pub const ACTIVITY_TYPE: &str = "activityType";
    pub const SYMBOL: &str = "symbol";
    pub const ISIN: &str = "isin";
    pub const QUANTITY: &str = "quantity";
    pub const UNIT_PRICE: &str = "unitPrice";
    pub const AMOUNT: &str = "amount";
    pub const CURRENCY: &str = "currency";
    pub const FEE: &str = "fee";
    pub const TAX: &str = "tax";
    /// The statement's text.
    pub const DESCRIPTION: &str = "description";
    /// The payee's name.
    pub const PAYEE: &str = "payee";
    /// The user's notes.
    pub const NOTES: &str = "notes";
    /// The field templates saved for the statement's text before notes had a
    /// field of their own; it fills the description when none is mapped.
    pub const LEGACY_COMMENT: &str = "comment";
    pub const FX_RATE: &str = "fxRate";
    pub const SUBTYPE: &str = "subtype";
    pub const INSTRUMENT_TYPE: &str = "instrumentType";

    pub(crate) const NUMERIC: [&str; 6] = [QUANTITY, UNIT_PRICE, AMOUNT, FEE, TAX, FX_RATE];
}

/// Mapping labels of 12 characters matched longer labels by prefix in older
/// templates.
const LEGACY_ACTIVITY_MAPPING_PREFIX_LENGTH: usize = 12;

/// The generic mapper, configured by one template.
#[derive(Debug, Clone)]
pub struct GenericMapper {
    config: GenericMapperConfig,
    /// "Now" in the user's timezone: date-fns reads two-digit years and fields
    /// a pattern leaves out from it.
    reference: NaiveDateTime,
}

impl GenericMapper {
    pub fn new(config: GenericMapperConfig, reference: NaiveDateTime) -> Self {
        Self { config, reference }
    }
}

impl StatementImporter for GenericMapper {
    fn id(&self) -> &'static str {
        "generic"
    }

    fn name(&self) -> &'static str {
        "Column mapping"
    }

    fn detect(&self, _input: &StatementInput<'_>) -> bool {
        false
    }

    fn interpret(&self, input: &StatementInput<'_>) -> Interpretation {
        match input {
            StatementInput::Table(table) => interpret_table(&self.config, self.reference, table),
            StatementInput::Ofx(_) => Interpretation {
                rows: Vec::new(),
                diagnostics: vec![Diagnostic::UnsupportedInput],
            },
        }
    }
}

/// `normalizeActivityLabel`: trim, upper-case, runs of spaces and `-` as `_`.
fn normalize_activity_label(value: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in js::upper(js::trim(value)).chars() {
        if js::is_space(c) || c == '-' {
            if !in_run {
                out.push('_');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out
}

/// `findMappedActivityType`: only the template's explicit mappings count, plus
/// a narrow match for old 12-character truncated labels.
pub fn find_mapped_activity_type<'a>(
    csv_value: &str,
    activity_mappings: &'a OrderedMap<Option<Vec<String>>>,
) -> Option<&'a str> {
    let normalized = normalize_activity_label(csv_value);
    let normalized_len = normalized.encode_utf16().count();
    let mut legacy_match: Option<&str> = None;
    for (activity_type, csv_values) in activity_mappings.iter() {
        for value in csv_values.iter().flatten() {
            let mapped = normalize_activity_label(value);
            if normalized == mapped {
                return Some(activity_type);
            }
            let is_legacy = mapped.encode_utf16().count() == LEGACY_ACTIVITY_MAPPING_PREFIX_LENGTH
                && normalized_len > LEGACY_ACTIVITY_MAPPING_PREFIX_LENGTH
                && normalized.starts_with(&mapped)
                && !mapped.ends_with('_')
                && !normalized[mapped.len()..].starts_with('_');
            if is_legacy {
                if legacy_match.is_some_and(|existing| existing != activity_type) {
                    return None;
                }
                legacy_match = Some(activity_type);
            }
        }
    }
    legacy_match
}

/// `mapActivityType`.
fn map_activity_type<'a>(
    csv_value: Option<&str>,
    activity_mappings: &'a OrderedMap<Option<Vec<String>>>,
) -> Option<&'a str> {
    match csv_value {
        None | Some("") => None,
        Some(value) => find_mapped_activity_type(value, activity_mappings),
    }
}

/// Column lookup: a single header gives its cell as written; fallback headers
/// give the first non-blank cell, trimmed.
struct Columns<'a> {
    index: HashMap<&'a str, usize>,
    mappings: &'a HashMap<String, Option<FieldMapping>>,
}

impl<'a> Columns<'a> {
    fn new(headers: &'a [String], mappings: &'a HashMap<String, Option<FieldMapping>>) -> Self {
        let mut index = HashMap::new();
        for (position, header) in headers.iter().enumerate() {
            // A repeated header resolves to its last copy.
            index.insert(header.as_str(), position);
        }
        Self { index, mappings }
    }

    fn mapping(&self, field: &str) -> Option<&'a FieldMapping> {
        self.mappings.get(field).and_then(Option::as_ref)
    }

    fn value<'r>(&self, row: &'r [String], field: &str) -> Option<&'r str> {
        self.value_for(row, self.mapping(field)?)
    }

    /// The statement's text or the payee's name as the file gives it: the
    /// first nonblank cell of its columns, untrimmed. A mapped column with a
    /// blank cell gives "", which the import tells apart from no column: its
    /// key once hashed no text.
    fn source_text(&self, row: &[String], mapping: &FieldMapping) -> String {
        let headers: &[String] = match mapping {
            FieldMapping::Single(header) => std::slice::from_ref(header),
            FieldMapping::Fallback(headers) => headers,
        };
        headers
            .iter()
            .filter_map(|header| row.get(*self.index.get(header.as_str())?))
            .find(|cell| !js::trim(cell).is_empty())
            // A CRLF file can leave its "\r" on the last column: a line
            // ending, not part of the text.
            .map(|cell| cell.strip_suffix('\r').unwrap_or(cell).to_string())
            .unwrap_or_default()
    }

    fn value_for<'r>(&self, row: &'r [String], mapping: &FieldMapping) -> Option<&'r str> {
        match mapping {
            FieldMapping::Single(header) => {
                if header.is_empty() {
                    return None;
                }
                let position = *self.index.get(header.as_str())?;
                row.get(position).map(String::as_str)
            }
            FieldMapping::Fallback(headers) => headers.iter().find_map(|header| {
                let position = *self.index.get(header.as_str())?;
                let value = js::trim(row.get(position)?);
                (!value.is_empty()).then_some(value)
            }),
        }
    }
}

const SIGNED_FX_TRANSFER_LABELS: [&str; 6] = [
    "FXEXCHANGE",
    "FXCONVERSION",
    "CURRENCYEXCHANGE",
    "CURRENCYCONVERSION",
    "FOREIGNEXCHANGE",
    "FOREIGNEXCHANGECONVERSION",
];
const SIGNED_CASH_MOVEMENT_LABELS: [&str; 3] = ["TRANSFER", "TRANSFERTF", "MONEYMOVEMENT"];
const SIGNED_SECURITY_TRANSFER_LABELS: [&str; 1] = ["INTERNALSECURITYTRANSFER"];
const REIMBURSEMENT_LABELS: [&str; 4] = [
    "REIMBURSEMENT",
    "REIMBURSED",
    "REIMBURSE",
    "EXPENSEREIMBURSEMENT",
];
const REFUND_LABELS: [&str; 6] = [
    "REFUND",
    "RETURN",
    "REVERSAL",
    "MERCHANTREFUND",
    "PURCHASEREFUND",
    "PURCHASERETURN",
];
fn explicit_credit_subtype(label: &str) -> Option<&'static str> {
    match label {
        "CASHBACK" | "REWARDS" | "REWARDSREDEMPTION" | "BONUS" => Some(symbols::BONUS),
        "REBATE" => Some(symbols::REBATE),
        _ if REIMBURSEMENT_LABELS.contains(&label) => Some(symbols::REIMBURSEMENT),
        _ if REFUND_LABELS.contains(&label) => Some(symbols::REFUND),
        _ => None,
    }
}

const CASH_LIKE_TYPES: [&str; 7] = [
    "DIVIDEND",
    "INTEREST",
    "TAX",
    "FEE",
    "DEPOSIT",
    "WITHDRAWAL",
    "CREDIT",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Positive,
    Negative,
}

fn signed_direction(value: Option<&str>) -> Option<Direction> {
    let number = js::number(value?)?;
    if number == 0.0 {
        return None;
    }
    Some(if number < 0.0 {
        Direction::Negative
    } else {
        Direction::Positive
    })
}

fn infer_signed_fx_transfer_type(
    raw_type: Option<&str>,
    signed_amount: Option<&str>,
) -> Option<&'static str> {
    if !SIGNED_FX_TRANSFER_LABELS.contains(&normalize_label(raw_type.unwrap_or("")).as_str()) {
        return None;
    }
    Some(match signed_direction(signed_amount)? {
        Direction::Negative => "TRANSFER_OUT",
        Direction::Positive => "TRANSFER_IN",
    })
}

fn infer_trade_type_from_position_intent(value: Option<&str>) -> Option<&'static str> {
    let alias = normalize_label(value.unwrap_or(""));
    let alias = alias.as_str();
    if symbols::BUY_OPEN_ALIASES.contains(&alias) || symbols::BUY_CLOSE_ALIASES.contains(&alias) {
        return Some("BUY");
    }
    if symbols::SELL_OPEN_ALIASES.contains(&alias) || symbols::SELL_CLOSE_ALIASES.contains(&alias) {
        return Some("SELL");
    }
    None
}

fn infer_signed_trade_type(
    raw_type: Option<&str>,
    raw_subtype: Option<&str>,
    signed_quantity: Option<&str>,
    signed_amount: Option<&str>,
) -> Option<&'static str> {
    if normalize_label(raw_type.unwrap_or("")) != "TRADE" {
        return None;
    }
    let subtype = normalize_label(raw_subtype.unwrap_or(""));
    if subtype == "BUY" || subtype == "DRIP" {
        return Some("BUY");
    }
    if subtype == "SELL" {
        return Some("SELL");
    }
    if let Some(side) = infer_trade_type_from_position_intent(raw_subtype) {
        return Some(side);
    }
    if let Some(direction) = signed_direction(signed_quantity) {
        return Some(if direction == Direction::Negative {
            "SELL"
        } else {
            "BUY"
        });
    }
    Some(match signed_direction(signed_amount)? {
        Direction::Positive => "SELL",
        Direction::Negative => "BUY",
    })
}

fn infer_signed_cash_movement_type(
    raw_type: Option<&str>,
    signed_amount: Option<&str>,
    mapped_type: Option<&str>,
) -> Option<&'static str> {
    if !SIGNED_CASH_MOVEMENT_LABELS.contains(&normalize_label(raw_type.unwrap_or("")).as_str()) {
        return None;
    }
    if !matches!(mapped_type, Some("DEPOSIT" | "WITHDRAWAL")) {
        return None;
    }
    Some(match signed_direction(signed_amount)? {
        Direction::Negative => "WITHDRAWAL",
        Direction::Positive => "DEPOSIT",
    })
}

fn infer_signed_security_transfer_type(
    raw_type: Option<&str>,
    signed_quantity: Option<&str>,
    signed_amount: Option<&str>,
) -> Option<&'static str> {
    if !SIGNED_SECURITY_TRANSFER_LABELS.contains(&normalize_label(raw_type.unwrap_or("")).as_str())
    {
        return None;
    }
    let direction =
        signed_direction(signed_quantity).or_else(|| signed_direction(signed_amount))?;
    Some(match direction {
        Direction::Negative => "TRANSFER_OUT",
        Direction::Positive => "TRANSFER_IN",
    })
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|v| !v.is_empty())
}

fn interpret_table(
    config: &GenericMapperConfig,
    reference: NaiveDateTime,
    table: &StatementTable<'_>,
) -> Interpretation {
    let columns = Columns::new(table.headers, &config.field_mappings);
    let skipped: HashSet<usize> = config.skipped_row_indexes.iter().copied().collect();
    let settings = &config.parse_config;
    let decimal_separator = settings.decimal_separator.as_str();
    let thousands_separator = settings.thousands_separator.as_str();
    let date_format = settings.date_format.as_str();
    let mappings = &config.activity_mappings;

    // Resolve Auto once per numeric column, over the rows that are imported.
    let imported_rows: Vec<&Vec<String>> = table
        .rows
        .iter()
        .enumerate()
        .filter(|(index, row)| {
            !skipped.contains(index)
                && map_activity_type(columns.value(row, fields::ACTIVITY_TYPE), mappings)
                    != Some(ACTIVITY_SKIP)
        })
        .map(|(_, row)| row)
        .collect();
    let mut column_decimal: HashMap<&str, String> = HashMap::new();
    for field in fields::NUMERIC {
        if let Some(mapping) = columns.mapping(field) {
            let analysis = numbers::analyze_numeric_column(
                imported_rows
                    .iter()
                    .map(|row| columns.value_for(row, mapping)),
                decimal_separator,
                thousands_separator,
            );
            column_decimal.insert(field, analysis.decimal_separator);
        }
    }
    let decimal_for = |field: &str| -> &str {
        column_decimal
            .get(field)
            .map(String::as_str)
            .unwrap_or(decimal_separator)
    };

    // One unambiguous numeric date fixes the day/month order for the column.
    let date_order: Option<DateOrder> = if date_format == "auto" {
        dates::detect_date_order(
            table
                .rows
                .iter()
                .map(|row| columns.value(row, fields::DATE).unwrap_or("")),
        )
    } else {
        None
    };

    let ignores_asset_fields = config.ignore_asset_fields;
    let description_mapping = columns
        .mapping(fields::DESCRIPTION)
        .or_else(|| columns.mapping(fields::LEGACY_COMMENT));
    // Reserve exactly the rows that become activities instead of growing by
    // doubling, which can leave nearly half the vector unused.
    let mut interpretation = Interpretation {
        rows: Vec::with_capacity(imported_rows.len()),
        diagnostics: Vec::new(),
    };

    for (row_index, row) in table.rows.iter().enumerate() {
        if skipped.contains(&row_index) {
            interpretation.diagnostics.push(Diagnostic::Skipped {
                source_row: row_index,
                reason: SkipReason::SkippedByUser,
            });
            continue;
        }
        let value = |field: &str| columns.value(row, field);
        let asset_value = |field: &str| {
            if ignores_asset_fields {
                None
            } else {
                value(field)
            }
        };

        let raw_date = value(fields::DATE);
        let raw_type = value(fields::ACTIVITY_TYPE);
        let mapped_type = map_activity_type(raw_type, mappings);
        if mapped_type == Some(ACTIVITY_SKIP) {
            interpretation.diagnostics.push(Diagnostic::Skipped {
                source_row: row_index,
                reason: SkipReason::MappedToSkip,
            });
            continue;
        }
        let raw_symbol = asset_value(fields::SYMBOL);
        let raw_isin = asset_value(fields::ISIN);
        let raw_quantity = asset_value(fields::QUANTITY);
        let raw_unit_price = asset_value(fields::UNIT_PRICE);
        let raw_amount = value(fields::AMOUNT);
        let raw_currency = value(fields::CURRENCY);
        let raw_fee = value(fields::FEE);
        let raw_tax = value(fields::TAX);
        let description = description_mapping.map(|mapping| columns.source_text(row, mapping));
        let payee = columns
            .mapping(fields::PAYEE)
            .map(|mapping| columns.source_text(row, mapping));
        // A mapped notes column gives "" when blank, also as a fallback list,
        // so the import tells it apart from no column (its old key hashed no
        // text).
        let comment = columns
            .mapping(fields::NOTES)
            .map(|_| value(fields::NOTES).map(js::trim).unwrap_or("").to_string());
        let raw_account = value(fields::ACCOUNT);
        let raw_fx_rate = value(fields::FX_RATE);
        let raw_subtype = value(fields::SUBTYPE);
        let raw_instrument_type = asset_value(fields::INSTRUMENT_TYPE);

        let date = dates::parse_date_value(raw_date, date_format, date_order, reference);
        let signed_amount =
            numbers::parse_signed(raw_amount, decimal_for(fields::AMOUNT), thousands_separator);
        let signed_quantity = numbers::parse_signed(
            raw_quantity,
            decimal_for(fields::QUANTITY),
            thousands_separator,
        );

        let signed_trade_type = infer_signed_trade_type(
            raw_type,
            raw_subtype,
            signed_quantity.as_deref(),
            signed_amount.as_deref(),
        );
        let raw_type_position_intent = infer_trade_type_from_position_intent(raw_type);
        let signed_fx_type = infer_signed_fx_transfer_type(raw_type, signed_amount.as_deref());
        let signed_cash_type =
            infer_signed_cash_movement_type(raw_type, signed_amount.as_deref(), mapped_type);
        let signed_security_type = infer_signed_security_transfer_type(
            raw_type,
            signed_quantity.as_deref(),
            signed_amount.as_deref(),
        );
        let activity_type: Option<&str> = signed_trade_type
            .or(raw_type_position_intent)
            .or(signed_fx_type)
            .or(signed_cash_type)
            .or(signed_security_type)
            .or(mapped_type);

        // `mapSymbol`: the template's symbol mapping and listing.
        let trimmed_raw_symbol = raw_symbol.map(js::trim);
        let (mapped_symbol, meta): (Option<String>, Option<&SymbolMappingMeta>) =
            match non_empty(raw_symbol) {
                None => (None, None),
                Some(_) => {
                    let trimmed = trimmed_raw_symbol.unwrap_or("");
                    let mapped = config
                        .symbol_mappings
                        .get(trimmed)
                        .and_then(Option::as_deref)
                        .filter(|m| !m.is_empty())
                        .unwrap_or(trimmed);
                    (
                        Some(mapped.to_string()),
                        config
                            .symbol_mapping_meta
                            .get(trimmed)
                            .and_then(Option::as_ref),
                    )
                }
            };
        let (prefix_symbol, prefix_instrument_type) = mapped_symbol
            .as_deref()
            .and_then(symbols::split_instrument_prefixed_symbol)
            .map_or((None, None), |(symbol, kind)| (Some(symbol), kind));

        let quantity = signed_quantity.map(numbers::without_sign);
        let unit_price = numbers::parse_unsigned(
            raw_unit_price,
            decimal_for(fields::UNIT_PRICE),
            thousands_separator,
        );
        let has_nonzero_quantity_or_price = js::has_non_zero_value(quantity.as_deref())
            || js::has_non_zero_value(unit_price.as_deref());

        // A Symbol cell that isn't a symbol (a fund name) resolves by the row's
        // valid ISIN and stays on as the name.
        let isin_symbol = match (non_empty(trimmed_raw_symbol), non_empty(activity_type)) {
            (Some(trimmed), Some(activity_type))
                if symbols::should_resolve_import_asset(
                    activity_type,
                    raw_subtype,
                    trimmed,
                    has_nonzero_quantity_or_price,
                ) && config
                    .symbol_mappings
                    .get(trimmed)
                    .and_then(Option::as_deref)
                    .is_none_or(str::is_empty) =>
            {
                symbols::isin_fallback_symbol(trimmed, raw_isin)
            }
            _ => None,
        };
        let symbol = isin_symbol.clone().or_else(|| prefix_symbol.clone());
        let mapped_symbol_name = meta.and_then(|m| m.symbol_name.clone());
        let name = mapped_symbol_name.or_else(|| isin_symbol.as_ref().and(prefix_symbol.clone()));

        // Instrument type: the CSV column, then a symbol prefix, then the
        // symbol mapping (JavaScript `||`: the last one is kept even if empty).
        let instrument_type = raw_instrument_type
            .and_then(symbols::normalize_instrument_type)
            .map(str::to_string)
            .or_else(|| prefix_instrument_type.map(str::to_string))
            .or_else(|| meta.and_then(|m| m.instrument_type.clone()));

        let mut amount = signed_amount.map(numbers::without_sign);
        let currency = raw_currency.map(js::trim).filter(|c| !c.is_empty());
        let fee = numbers::parse_unsigned(raw_fee, decimal_for(fields::FEE), thousands_separator);
        let mut tax =
            numbers::parse_unsigned(raw_tax, decimal_for(fields::TAX), thousands_separator);
        let fx_rate = numbers::parse_unsigned(
            raw_fx_rate,
            decimal_for(fields::FX_RATE),
            thousands_separator,
        );

        // Subtype: the column, a position-intent type label, or the FX label.
        let signed_fx_subtype = signed_fx_type.map(|_| normalize_label(raw_type.unwrap_or("")));
        let position_intent_subtype = raw_type_position_intent.and(raw_type).map(str::to_string);
        let normalized_subtype = non_empty(raw_subtype.map(js::trim))
            .map(str::to_string)
            .or(position_intent_subtype)
            .or(signed_fx_subtype);
        // A statement credit describes how the money arrived. Prefer an explicit
        // reason in either column, with the subtype breaking ties.
        let inferred_credit_subtype = if activity_type == Some("CREDIT") {
            let labels = [
                normalize_label(raw_subtype.unwrap_or("")),
                normalize_label(raw_type.unwrap_or("")),
            ];
            labels
                .iter()
                .find_map(|label| explicit_credit_subtype(label))
                .or_else(|| {
                    labels
                        .iter()
                        .any(|label| {
                            matches!(label.as_str(), "STATEMENTCREDIT" | "CREDITADJUSTMENT")
                        })
                        .then_some(symbols::REFUND)
                })
                .map(str::to_string)
        } else {
            None
        };
        let canonical_subtype = match normalized_subtype.as_deref() {
            Some(subtype)
                if !subtype.is_empty() && Some(js::upper(subtype).as_str()) != activity_type =>
            {
                symbols::canonicalize_subtype(activity_type.unwrap_or(""), Some(subtype))
            }
            _ => None,
        };
        let subtype = inferred_credit_subtype.or(canonical_subtype);

        // Some brokers (Schwab) put a tax row's value in the Tax column.
        if activity_type == Some("TAX")
            && !js::has_positive_value(amount.as_deref())
            && !js::has_positive_value(fee.as_deref())
            && js::has_positive_value(tax.as_deref())
        {
            amount = tax.take();
        }
        // ...or a cash row's value in Quantity.
        let (quantity, amount) = match activity_type {
            Some(activity_type)
                if !activity_type.is_empty()
                    && CASH_LIKE_TYPES.contains(&activity_type)
                    && !symbols::is_asset_backed_income_subtype(
                        activity_type,
                        subtype.as_deref(),
                    )
                    && !js::is_truthy_number(amount.as_deref())
                    && js::is_truthy_number(quantity.as_deref())
                    && !js::is_truthy_number(unit_price.as_deref()) =>
            {
                (None, quantity)
            }
            _ => (quantity, amount),
        };

        let is_transfer = matches!(activity_type, Some("TRANSFER_IN" | "TRANSFER_OUT"));
        let is_external = is_transfer.then(|| {
            signed_fx_type.is_none()
                && !raw_type.is_some_and(|raw| js::upper(js::trim(raw)).contains("INTERNAL"))
        });

        if activity_type.is_none() {
            if let Some(raw) = non_empty(raw_type.map(js::trim)) {
                interpretation.diagnostics.push(Diagnostic::UnknownType {
                    source_row: row_index,
                    raw: raw.to_string(),
                });
            }
        }

        interpretation.rows.push(StatementRow {
            source_row: row_index,
            date_text: date.text,
            date: date.date,
            kind: activity_type.map(ActivityKind::from_label),
            subtype,
            symbol,
            name,
            isin: raw_isin
                .map(js::trim)
                .filter(|i| !i.is_empty())
                .map(str::to_string),
            instrument_type,
            listing: Listing {
                exchange_mic: meta.and_then(|m| m.exchange_mic.clone()),
                quote_ccy: meta.and_then(|m| m.quote_ccy.clone()),
                quote_mode: meta.and_then(|m| m.quote_mode.clone()),
                provider_id: meta.and_then(|m| m.provider_id.clone()),
                provider_symbol: meta.and_then(|m| m.provider_symbol.clone()),
            },
            quantity,
            unit_price,
            amount,
            fee,
            tax,
            fx_rate,
            currency: currency.map(str::to_string),
            account: raw_account
                .map(js::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string),
            description,
            payee,
            comment,
            is_external,
            source_record_id: None,
        });
    }
    interpretation
}
