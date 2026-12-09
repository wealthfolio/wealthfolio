//! The Wealthsimple activities export (the "custom statement" CSV).
//!
//! The export has one row per activity, for one or more accounts:
//!
//! `effective_date, effective_time, settlement_date, account_id, account_name,
//! account_type, activity_type, activity_sub_type, description, direction,
//! symbol, underlying symbol, name, currency, quantity, unit_price,
//! commission, net_cash_amount`
//!
//! What the importer reads, and why:
//!
//! - **Date:** `effective_date` alone, as a date. Core places it at midnight in
//!   the user's timezone. `effective_time` is left out: which timezone it is in
//!   isn't known, and adding it would move some rows' duplicate keys.
//! - **Type:** `activity_sub_type` first, then `activity_type`, as the retired
//!   template read them. A lone `-` in any cell means the cell is empty.
//! - **Signs:** `quantity` and `net_cash_amount` are signed. Trades without a
//!   side, cash movements, FX legs and internal security transfers take their
//!   direction from them; every number is then stated without its sign.
//! - **Quantity:** on cash rows (income, tax, fees, cash movements, FX legs,
//!   return of capital) the export repeats the amount in `quantity`; it is
//!   read only on rows that count units.
//! - **Crypto:** securities in the `Crypto` account are coins, so their rows
//!   carry the `CRYPTO` instrument type for asset resolution.
//! - **Comment:** the security `name`, as the template set it, so rows
//!   imported earlier through a copy of it have the best chance to match.
//! - **FX conversions:** each leg is a transfer within the account
//!   (`is_external: false`) with the `FxExchange` subtype, which core's
//!   transfer linker reads to pair the legs.
//! - **Splits:** the export states the shares added, not the ratio, so a split
//!   row stays in review until the user gives one.
//!
//! Facts only: which account, asset and duplicate each row is stays with core
//! and review.

use crate::dates;
use crate::js;
use crate::numbers;
use crate::symbols::{self, normalize_label};
use crate::{
    ActivityKind, Diagnostic, Interpretation, StatementDate, StatementImporter, StatementInput,
    StatementRow, StatementTable,
};

#[cfg(test)]
mod tests;

/// The importer's stable id.
pub const ID: &str = "wealthsimple";

/// The columns the importer reads, plus `effective_time` and
/// `settlement_date`, which mark this export. Detection needs all of them.
const SIGNATURE: [&str; 13] = [
    "effective_date",
    "effective_time",
    "settlement_date",
    "account_id",
    "activity_type",
    "activity_sub_type",
    "symbol",
    "name",
    "currency",
    "quantity",
    "unit_price",
    "commission",
    "net_cash_amount",
];

/// The export writes plain decimals with `.`.
const DECIMAL_SEPARATOR: &str = ".";
const THOUSANDS_SEPARATOR: &str = "auto";

/// How a type label is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// BUY or SELL: from the sub-type, else the signs.
    Trade,
    Fixed(Kind),
    /// DEPOSIT or WITHDRAWAL from the sign of the amount; the label decides
    /// only when the amount has no sign.
    CashMovement {
        outgoing: bool,
    },
    /// One leg of a currency conversion within the account.
    FxLeg,
    /// A security moved in or out: between the user's own accounts
    /// (internal), or from or to a wallet or broker elsewhere (external).
    SecurityTransfer {
        external: bool,
    },
    /// Crypto paid for staking, in units of the coin.
    Staking,
    /// A cost basis adjustment, with its subtype.
    Adjustment(&'static str),
    /// Known, but no type states what the row does; it stays in review with
    /// its raw type.
    Review,
    /// Money paid to the user; a negative one takes it back, so it is a fee.
    Credit(Option<&'static str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Dividend,
    Interest,
    Split,
    Tax,
    Fee,
}

const RETURN_OF_CAPITAL: &str = "RETURN_OF_CAPITAL";
const NOTIONAL_DISTRIBUTION: &str = "NOTIONAL_DISTRIBUTION";
const FX_EXCHANGE: &str = "FxExchange";
const STAKING_REWARD: &str = "STAKING_REWARD";
const REFUND: &str = "REFUND";
const REBATE: &str = "REBATE";

/// The labels the export writes, normalized (upper case, no spaces, `_` or
/// `-`). The list is the retired `system_wealthsimple` template's, with its
/// fixes: NRT is tax, return of capital and non-cash distributions are cost
/// basis adjustments, a corporate action is a split only when its sub-type
/// says so, staking rewards and external security transfers are read, and
/// an option exercise and a correction (`ANOMALY`, `WRITE_OFF`) stay in
/// review: no single type states what their rows do.
fn rule(label: &str) -> Option<Rule> {
    Some(match label {
        "BUY" | "SELL" | "DRIP" | "TRADE" => Rule::Trade,
        "DIVIDEND" => Rule::Fixed(Kind::Dividend),
        "INTEREST" => Rule::Fixed(Kind::Interest),
        "SUBDIVISION" | "SPLIT" => Rule::Fixed(Kind::Split),
        "TAX" | "NRT" | "NONRESIDENTTAX" => Rule::Fixed(Kind::Tax),
        "FEE" => Rule::Fixed(Kind::Fee),
        "MONEYMOVEMENT" | "EFT" | "TRANSFER" | "TRANSFERTF" | "ETRFIN" | "WDAIN"
        | "CONTRIBUTION" => Rule::CashMovement { outgoing: false },
        "ETRFOUT" | "OBPOUT" | "WDAOUT" | "SPEND" => Rule::CashMovement { outgoing: true },
        "FXEXCHANGE" => Rule::FxLeg,
        "INTERNALSECURITYTRANSFER" => Rule::SecurityTransfer { external: false },
        "SECURITYTRANSFER" => Rule::SecurityTransfer { external: true },
        "CRYPTOSTAKINGREWARD" | "STAKINGREWARD" => Rule::Staking,
        "RETURNOFCAPITAL" => Rule::Adjustment(RETURN_OF_CAPITAL),
        "NONCASHDISTRIBUTION" => Rule::Adjustment(NOTIONAL_DISTRIBUTION),
        // An adjustment without a subtype changes neither cash nor units, so
        // a write-off would import and book nothing. Units are corrected up
        // and down in pairs, which an adjustment can't state either.
        "CORRECTION" | "WRITEOFF" | "ANOMALY" => Rule::Review,
        "REFUND" => Rule::Credit(Some(REFUND)),
        "CASHBACK" => Rule::Credit(Some(REBATE)),
        "ADMINISTRATIVEPAYMENT" | "MANAGEMENTFEEREFUND" | "GIVEAWAY" | "BONUSPAYMENT" => {
            Rule::Credit(None)
        }
        _ => return None,
    })
}

/// Reads the Wealthsimple activities export.
#[derive(Debug, Clone, Copy, Default)]
pub struct WealthsimpleImporter;

impl StatementImporter for WealthsimpleImporter {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Wealthsimple"
    }

    fn detect(&self, input: &StatementInput<'_>) -> bool {
        match input {
            StatementInput::Table(table) => Columns::new(table).is_some(),
        }
    }

    fn interpret(&self, input: &StatementInput<'_>) -> Interpretation {
        match input {
            StatementInput::Table(table) => interpret_table(table),
        }
    }
}

/// The account type that holds crypto; its symbols are coins (`ETH`).
const CRYPTO_ACCOUNT: &str = "Crypto";
const CRYPTO: &str = "CRYPTO";

/// The signature columns' positions, and `account_type`'s when the file has
/// it.
struct Columns {
    positions: [usize; SIGNATURE.len()],
    account_type: Option<usize>,
}

impl Columns {
    fn new(table: &StatementTable<'_>) -> Option<Self> {
        let mut positions = [0; SIGNATURE.len()];
        for (slot, name) in positions.iter_mut().zip(SIGNATURE) {
            // Of two columns with one name, the reader gives the last the
            // plain name; read that one, as templates do.
            *slot = table
                .headers
                .iter()
                .rposition(|header| js::trim(header).eq_ignore_ascii_case(name))?;
        }
        let account_type = table
            .headers
            .iter()
            .rposition(|header| js::trim(header).eq_ignore_ascii_case("account_type"));
        Some(Self {
            positions,
            account_type,
        })
    }

    fn is_crypto_account(&self, row: &[String]) -> bool {
        self.account_type
            .and_then(|index| row.get(index))
            .is_some_and(|cell| js::trim(cell).eq_ignore_ascii_case(CRYPTO_ACCOUNT))
    }

    /// The cell's trimmed text as written.
    fn raw<'r>(&self, row: &'r [String], column: &str) -> &'r str {
        SIGNATURE
            .iter()
            .position(|name| *name == column)
            .and_then(|index| row.get(self.positions[index]))
            .map_or("", |cell| js::trim(cell))
    }

    /// The cell's trimmed text; a lone `-` is an empty cell.
    fn text<'r>(&self, row: &'r [String], column: &str) -> &'r str {
        let value = self.raw(row, column);
        if value == "-" {
            ""
        } else {
            value
        }
    }

    fn optional(&self, row: &[String], column: &str) -> Option<String> {
        let value = self.text(row, column);
        (!value.is_empty()).then(|| value.to_string())
    }

    fn signed(&self, row: &[String], column: &str) -> Option<String> {
        numbers::parse_signed(
            Some(self.text(row, column)),
            DECIMAL_SEPARATOR,
            THOUSANDS_SEPARATOR,
        )
    }

    fn unsigned(&self, row: &[String], column: &str) -> Option<String> {
        numbers::parse_unsigned(
            Some(self.text(row, column)),
            DECIMAL_SEPARATOR,
            THOUSANDS_SEPARATOR,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Positive,
    Negative,
}

fn sign(value: Option<&str>) -> Option<Sign> {
    let number = js::number(value?)?;
    if number == 0.0 {
        None
    } else if number < 0.0 {
        Some(Sign::Negative)
    } else {
        Some(Sign::Positive)
    }
}

fn interpret_table(table: &StatementTable<'_>) -> Interpretation {
    let Some(columns) = Columns::new(table) else {
        return Interpretation {
            rows: Vec::new(),
            diagnostics: vec![Diagnostic::UnsupportedInput],
        };
    };
    let mut interpretation = Interpretation::default();
    for (source_row, row) in table.rows.iter().enumerate() {
        let (statement_row, unknown) = interpret_row(&columns, source_row, row);
        if let Some(raw) = unknown {
            interpretation
                .diagnostics
                .push(Diagnostic::UnknownType { source_row, raw });
        }
        interpretation.rows.push(statement_row);
    }
    interpretation
}

/// One row's facts, and the raw type when no rule reads it.
fn interpret_row(
    columns: &Columns,
    source_row: usize,
    row: &[String],
) -> (StatementRow, Option<String>) {
    let activity_type = columns.text(row, "activity_type");
    let sub_type = columns.text(row, "activity_sub_type");
    let signed_quantity = columns.signed(row, "quantity");
    let signed_amount = columns.signed(row, "net_cash_amount");

    let found = rule(&normalize_label(sub_type))
        .map(|rule| (rule, sub_type))
        .or_else(|| rule(&normalize_label(activity_type)).map(|rule| (rule, activity_type)));

    let mut subtype = None;
    let mut is_external = None;
    let kind = found.and_then(|(rule, label)| {
        Some(match rule {
            Rule::Trade => {
                let (side, intent) = trade_side(
                    label,
                    sub_type,
                    signed_quantity.as_deref(),
                    signed_amount.as_deref(),
                );
                subtype = intent;
                side
            }
            Rule::Fixed(kind) => match kind {
                Kind::Dividend => ActivityKind::Dividend,
                Kind::Interest => ActivityKind::Interest,
                Kind::Split => ActivityKind::Split,
                Kind::Tax => ActivityKind::Tax,
                Kind::Fee => ActivityKind::Fee,
            },
            Rule::CashMovement { outgoing } => match sign(signed_amount.as_deref()) {
                Some(Sign::Negative) => ActivityKind::Withdrawal,
                Some(Sign::Positive) => ActivityKind::Deposit,
                None if outgoing => ActivityKind::Withdrawal,
                None => ActivityKind::Deposit,
            },
            Rule::FxLeg => {
                subtype = Some(FX_EXCHANGE.to_string());
                is_external = Some(false);
                match sign(signed_amount.as_deref()) {
                    Some(Sign::Negative) => ActivityKind::TransferOut,
                    _ => ActivityKind::TransferIn,
                }
            }
            Rule::SecurityTransfer { external } => {
                is_external = Some(external);
                let direction =
                    sign(signed_quantity.as_deref()).or_else(|| sign(signed_amount.as_deref()));
                match direction {
                    Some(Sign::Positive) => ActivityKind::TransferIn,
                    _ => ActivityKind::TransferOut,
                }
            }
            Rule::Adjustment(label) => {
                subtype = Some(label.to_string());
                ActivityKind::Adjustment
            }
            Rule::Review => return None,
            Rule::Staking => {
                subtype = Some(STAKING_REWARD.to_string());
                ActivityKind::Interest
            }
            Rule::Credit(label) => {
                if sign(signed_amount.as_deref()) == Some(Sign::Negative) {
                    ActivityKind::Fee
                } else {
                    subtype = label.map(str::to_string);
                    ActivityKind::Credit
                }
            }
        })
    });

    // The row is still returned without a kind, so review shows it as an
    // error; the diagnostic carries what the file wrote.
    let unknown = match (kind.is_some(), activity_type, sub_type) {
        (true, _, _) | (false, "", "") => None,
        (false, activity_type, "") => Some(activity_type.to_string()),
        (false, "", sub_type) => Some(sub_type.to_string()),
        (false, activity_type, sub_type) => Some(format!("{activity_type} ({sub_type})")),
    };

    let symbol = columns.optional(row, "symbol");
    let name = columns.optional(row, "name");
    // On cash rows the export repeats the amount in `quantity`; only these
    // rows count units. A row no rule reads keeps what the file wrote, for
    // review.
    let counts_units = found.is_none_or(|(rule, _)| match rule {
        Rule::Trade | Rule::SecurityTransfer { .. } | Rule::Staking | Rule::Review => true,
        Rule::Fixed(kind) => kind == Kind::Split,
        _ => false,
    });
    let instrument_type =
        (symbol.is_some() && columns.is_crypto_account(row)).then(|| CRYPTO.to_string());
    let date_text = columns.text(row, "effective_date").to_string();
    let date: Option<StatementDate> = (!date_text.is_empty())
        .then(|| dates::parse_iso(&date_text))
        .flatten();

    let statement_row = StatementRow {
        source_row,
        date_text,
        date,
        kind,
        subtype,
        name: symbol.as_ref().and(name.clone()),
        symbol,
        instrument_type,
        quantity: counts_units
            .then(|| columns.unsigned(row, "quantity"))
            .flatten(),
        unit_price: columns.unsigned(row, "unit_price"),
        amount: columns.unsigned(row, "net_cash_amount"),
        fee: columns.unsigned(row, "commission"),
        currency: columns.optional(row, "currency"),
        // As written, so the reference is the one account assignment shows.
        account: Some(columns.raw(row, "account_id"))
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        comment: name,
        is_external,
        ..StatementRow::default()
    };
    (statement_row, unknown)
}

/// A trade's side, and its position intent when the sub-type names one
/// (options: `STO`, `BTC`, ...).
fn trade_side(
    label: &str,
    sub_type: &str,
    signed_quantity: Option<&str>,
    signed_amount: Option<&str>,
) -> (ActivityKind, Option<String>) {
    match normalize_label(label).as_str() {
        "BUY" | "DRIP" => return (ActivityKind::Buy, None),
        "SELL" => return (ActivityKind::Sell, None),
        _ => {}
    }
    let intent = normalize_label(sub_type);
    let intent = intent.as_str();
    if symbols::BUY_OPEN_ALIASES.contains(&intent) || symbols::BUY_CLOSE_ALIASES.contains(&intent) {
        return (
            ActivityKind::Buy,
            symbols::canonicalize_subtype("BUY", Some(sub_type)),
        );
    }
    if symbols::SELL_OPEN_ALIASES.contains(&intent) || symbols::SELL_CLOSE_ALIASES.contains(&intent)
    {
        return (
            ActivityKind::Sell,
            symbols::canonicalize_subtype("SELL", Some(sub_type)),
        );
    }
    let side = match sign(signed_quantity) {
        Some(Sign::Negative) => ActivityKind::Sell,
        Some(Sign::Positive) => ActivityKind::Buy,
        // Cash comes in on a sale and goes out on a purchase.
        None => match sign(signed_amount) {
            Some(Sign::Positive) => ActivityKind::Sell,
            _ => ActivityKind::Buy,
        },
    };
    (side, None)
}
