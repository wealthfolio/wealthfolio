//! The Charles Schwab brokerage transaction history (the "History" CSV).
//!
//! The export has one row per transaction, for one account:
//!
//! `Date, Action, Symbol, Description, Quantity, Price, Fees & Comm, Amount`
//!
//! Layouts since 2014 differ around those columns, so they are read by name:
//! a title line above the header until late 2023 (the reader drops it, see
//! [`SchwabImporter::title_rows`]), a trailing comma on each line in early
//! exports, a `Transactions Total` line at the end until 2024, and `Price`
//! before `Quantity` in January 2024.
//!
//! What the importer reads, and why:
//!
//! - **Date:** the first date of `MM/DD/YYYY as of MM/DD/YYYY`, the day Schwab
//!   posted the row, as a date. Cash moves on it, and it is the date the
//!   retired `system_schwab` template read, so rows imported through a copy of
//!   it have the best chance to match. Core places it at midnight in the
//!   user's timezone.
//! - **Numbers:** `$`, `,` thousands and a negative in parentheses, as Schwab
//!   writes them. `Amount` is signed; numbers are stated without their sign.
//! - **Currency:** USD. The export has no currency column and writes every
//!   amount in dollars.
//! - **Description:** `Description`, which the template mapped as the
//!   comment, now the description. The security's name is the description
//!   of a row that names a security.
//! - **Options:** a contract is written `XYZ 11/20/2026 15.00 C`, or as an
//!   OCC symbol padded with spaces. Both are stated as the compact OCC symbol
//!   with the `OPTION` instrument type, so asset review finds one contract.
//!   An expired contract is an `OPTION_EXPIRY` adjustment. So is an assigned
//!   or exercised one, as the Wealthsimple importer reads an exercise: the
//!   contract leaves with no cash, and its shares come on their own row, a
//!   trade at the strike. A contract row that carries cash or a fee, as a
//!   cash-settled contract's would, stays in review, since the adjustment
//!   books none, and so does one without units. A contract whose root
//!   carries a digit (`XYZ1`) was adjusted and no longer covers 100 shares,
//!   so its rows stay in review too.
//! - **Bonds:** a security named by its CUSIP is a `BOND`. Schwab quotes a
//!   bond per $100 of face value; when the row's own numbers show it, the
//!   price is stated per $1 of face value, the unit its quantity counts.
//! - **Signs:** cash movements, transfers and adjustments take their direction
//!   from `Amount`, or from `Quantity` when shares move.
//! - **Rows that stay in review**, with their action as written: cancelled
//!   trades (`Cancel Buy` keeps the buy it cancels in the file), corporate
//!   actions that state shares without a ratio or a cost (reverse splits,
//!   mergers, name changes, spin-offs, conversions, stock dividends), cash
//!   paid for shares that leave on another row (cash mergers, redemptions,
//!   cash in lieu), negative income adjustments, and actions no source
//!   documents. A stock split states the shares added, not the ratio, so it
//!   stays in review until the user gives one.
//! - **Skipped:** only the `Transactions Total` line, with that reason.
//!
//! Facts only: which account, asset and duplicate each row is stays with core
//! and review.

use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;

use crate::js;
use crate::numbers;
use crate::symbols::{self, normalize_label};
use crate::{
    ActivityKind, Diagnostic, Interpretation, SkipReason, StatementDate, StatementImporter,
    StatementInput, StatementRow, StatementTable,
};

#[cfg(test)]
mod tests;

/// The importer's stable id.
pub const ID: &str = "schwab";

/// The brokerage history's columns. Detection needs all of them.
const SIGNATURE: [&str; 8] = [
    "Date",
    "Action",
    "Symbol",
    "Description",
    "Quantity",
    "Price",
    "Fees & Comm",
    "Amount",
];

/// Schwab writes `.` decimals and `,` thousands.
const DECIMAL_SEPARATOR: &str = ".";
const THOUSANDS_SEPARATOR: &str = ",";

const CURRENCY: &str = "USD";
const OPTION: &str = "OPTION";
const BOND: &str = "BOND";
const OPTION_EXPIRY: &str = "OPTION_EXPIRY";
const RETURN_OF_CAPITAL: &str = "RETURN_OF_CAPITAL";
const REFUND: &str = "REFUND";
const BONUS: &str = "BONUS";

/// Codes for Schwab's other exports, which this importer doesn't read.
pub const EQUITY_AWARDS: &str = "schwabEquityAwards";
pub const BANK: &str = "schwabBank";
pub const POSITIONS: &str = "schwabPositions";
pub const REALIZED_GAIN_LOSS: &str = "schwabRealizedGainLoss";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Income {
    Dividend,
    Interest,
}

/// How an action is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// A purchase or sale, with its position intent when the action names
    /// one (`Buy to Open`, `Sell Short`, ...).
    Trade { buy: bool, intent: bool },
    /// Income, with its subtype.
    Income(Income, Option<&'static str>),
    /// A correction to income: more of it when positive. A negative one takes
    /// income back, which no activity type states, so it stays in review.
    IncomeAdjustment(Income),
    /// Tax withheld when negative; withheld tax given back when positive.
    Tax,
    /// A charge when negative; a charge given back when positive.
    Fee,
    /// Money credited to the account, with its subtype. A negative one stays
    /// in review: the file doesn't say what it takes back.
    Credit(Option<&'static str>),
    /// Cash in or out of the account: a deposit or a withdrawal by sign.
    CashMovement,
    /// Cash or shares moved to or from another account: between Schwab
    /// accounts (internal), or from or to another firm or an employer's plan
    /// (external).
    Transfer { external: bool },
    /// An option contract that expired.
    Expiry,
    /// An option contract that was assigned or exercised; its shares come on
    /// their own row.
    Exercise,
    /// Shares added by a split.
    Split,
    /// Known, but no activity type states what the row does, or a fact is
    /// missing; it stays in review with its action.
    Review,
}

/// The actions the samples hold, normalized (upper case, no spaces, `_` or
/// `-`).
fn rule(label: &str) -> Option<Rule> {
    use Income::{Dividend, Interest};
    Some(match label {
        "BUY" | "REINVESTSHARES" => Rule::Trade {
            buy: true,
            intent: false,
        },
        "SELL" => Rule::Trade {
            buy: false,
            intent: false,
        },
        "BUYTOOPEN" | "BUYTOCLOSE" | "BUYTOCOVER" => Rule::Trade {
            buy: true,
            intent: true,
        },
        "SELLTOOPEN" | "SELLTOCLOSE" | "SELLSHORT" => Rule::Trade {
            buy: false,
            intent: true,
        },
        "DIVIDEND"
        | "CASHDIVIDEND"
        | "QUALIFIEDDIVIDEND"
        | "NONQUALIFIEDDIV"
        | "SPECIALDIVIDEND"
        | "SPECIALQUALDIV"
        | "SPECIALNONQUALDIV"
        | "PRYRCASHDIV"
        | "PRYRSPECIALDIV"
        | "PRYRNONQUALDIV"
        | "PRYRDIVREINVEST"
        | "REINVESTDIVIDEND"
        | "QUALDIVREINVEST"
        | "LONGTERMCAPGAIN"
        | "SHORTTERMCAPGAIN"
        | "LONGTERMCAPGAINREINVEST"
        | "SHORTTERMCAPGAINREINVEST" => Rule::Income(Dividend, None),
        "RETURNOFCAPITAL" => Rule::Income(Dividend, Some(RETURN_OF_CAPITAL)),
        "BANKINTEREST" | "CREDITINTEREST" | "BONDINTEREST" => Rule::Income(Interest, None),
        "DIVADJUSTMENT" | "QUALDIVREINVESTADJ" => Rule::IncomeAdjustment(Dividend),
        "INTERESTADJ" => Rule::IncomeAdjustment(Interest),
        "NRAWITHHOLDING" | "NRAWITHHOLD" | "NRATAXADJ" | "PRYRNRATAX" | "FOREIGNTAXPAID"
        | "FOREIGNTAXRECLAIM" | "IRSWITHHOLDADJ" => Rule::Tax,
        "SERVICEFEE" | "ADRMGMTFEE" | "ADVISORFEE" | "WIREFEE" | "AUTOS1FEE" | "MARGININTEREST" => {
            Rule::Fee
        }
        "MISCCASHENTRY" | "MISCCREDITS" => Rule::Credit(None),
        "PROMOTIONALAWARD" => Rule::Credit(Some(BONUS)),
        "MONEYLINKTRANSFER"
        | "MONEYLINKDEPOSIT"
        | "MONEYLINKWITHDRAWAL"
        | "MONEYLINKADJ"
        | "WIREFUNDS"
        | "WIRESENT"
        | "FUNDSDISBURSED"
        | "WIRERECEIVED"
        | "WIREFUNDSRECEIVED"
        | "WIREFUNDSADJ"
        | "WIRETRANSFER"
        | "FUNDSRECEIVED"
        | "FUNDSPAID"
        | "RETURNEDCHECK"
        | "AUTOS1DEBIT"
        | "AUTOS1CREDIT"
        | "VISAPURCHASE" => Rule::CashMovement,
        "JOURNAL" | "JOURNALEDSHARES" | "INTERNALTRANSFER" | "BANKTRANSFER" | "FUTURESMMSWEEP" => {
            Rule::Transfer { external: false }
        }
        "SECURITYTRANSFER" | "STOCKPLANACTIVITY" => Rule::Transfer { external: true },
        "EXPIRED" => Rule::Expiry,
        "ASSIGNED" | "EXERCISED" | "EXCHANGEOREXERCISE" => Rule::Exercise,
        "STOCKSPLIT" => Rule::Split,
        "CANCELBUY" | "CANCELSELL" | "REVERSESPLIT" | "OPTIONSFRWDSPLIT" | "STOCKMERGER"
        | "NAMECHANGE" | "CONVERSION" | "SPINOFF" | "STOCKDIVDIST" | "CASHINLIEU"
        | "CASHMERGER" | "CASHMERGERADJ" | "FULLREDEMPTION" | "FULLREDEMPTIONADJ" | "RECEIVED"
        | "REINVESTMENTADJ" | "ADJUSTMENT" | "SCHWABSUBINCCR" => Rule::Review,
        _ => return None,
    })
}

/// Reads the Schwab brokerage transaction history.
#[derive(Debug, Clone, Copy, Default)]
pub struct SchwabImporter;

impl StatementImporter for SchwabImporter {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Charles Schwab"
    }

    fn detect(&self, input: &StatementInput<'_>) -> bool {
        match input {
            StatementInput::Table(table) => Columns::new(table.headers).is_some(),
            StatementInput::Ofx(_) => false,
        }
    }

    fn interpret(&self, input: &StatementInput<'_>) -> Interpretation {
        match input {
            StatementInput::Table(table) => interpret_table(table),
            StatementInput::Ofx(_) => Interpretation {
                rows: Vec::new(),
                diagnostics: vec![Diagnostic::UnsupportedInput],
            },
        }
    }

    /// Exports before late 2023 start with one title line, such as
    /// `"Transactions  for account XXXX-1234 as of 12/20/2014 21:16:49 ET"`,
    /// then the header.
    fn title_rows(&self, records: &[Vec<String>]) -> usize {
        match records {
            [title, header, ..] if is_title(title) && Columns::new(header).is_some() => 1,
            _ => 0,
        }
    }

    fn unsupported(&self, input: &StatementInput<'_>) -> Option<&'static str> {
        match input {
            StatementInput::Table(table) => other_export(table),
            StatementInput::Ofx(_) => None,
        }
    }
}

/// One non-blank cell that opens with Schwab's title words.
fn is_title(record: &[String]) -> bool {
    let mut cells = record
        .iter()
        .map(|cell| js::trim(cell))
        .filter(|cell| !cell.is_empty());
    let (Some(title), None) = (cells.next(), cells.next()) else {
        return false;
    };
    let title = title.to_ascii_lowercase();
    title.starts_with("transactions") && title.contains("for account")
}

/// Schwab's other exports, by their header or the title the reader left as
/// the header.
fn other_export(table: &StatementTable<'_>) -> Option<&'static str> {
    let has = |name: &str| {
        table
            .headers
            .iter()
            .any(|header| js::trim(header).eq_ignore_ascii_case(name))
    };
    let title = table
        .headers
        .first()
        .map(|header| js::trim(header).to_ascii_lowercase())
        .unwrap_or_default();
    if has("Action") && has("FeesAndCommissions") {
        Some(EQUITY_AWARDS)
    } else if has("CheckNumber") && has("RunningBalance") {
        Some(BANK)
    } else if title.starts_with("positions for") || has("Qty (Quantity)") {
        Some(POSITIONS)
    } else if title.starts_with("realized gain/loss")
        && title.contains(" for ")
        && title.contains(" as of ")
    {
        // Its columns are a generic lot report's; only Schwab's title, which
        // names the account and the time, is Schwab's.
        Some(REALIZED_GAIN_LOSS)
    } else {
        None
    }
}

/// The signature columns' positions.
struct Columns {
    positions: [usize; SIGNATURE.len()],
}

impl Columns {
    fn new(headers: &[String]) -> Option<Self> {
        let mut positions = [0; SIGNATURE.len()];
        for (slot, name) in positions.iter_mut().zip(SIGNATURE) {
            // Of two columns with one name, the reader gives the last the
            // plain name; read that one, as templates do.
            *slot = headers
                .iter()
                .rposition(|header| js::trim(header).eq_ignore_ascii_case(name))?;
        }
        Some(Self { positions })
    }

    /// The cell's trimmed text.
    fn text<'r>(&self, row: &'r [String], column: &str) -> &'r str {
        SIGNATURE
            .iter()
            .position(|name| *name == column)
            .and_then(|index| row.get(self.positions[index]))
            .map_or("", |cell| js::trim(cell))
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

/// Whether a cash cell holds anything but zero. Text that doesn't read as a
/// number counts, since what it moves is unknown.
fn holds_cash(columns: &Columns, row: &[String], column: &str) -> bool {
    if columns.text(row, column).is_empty() {
        return false;
    }
    match columns.signed(row, column) {
        Some(value) => sign(Some(&value)).is_some(),
        None => true,
    }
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
    let Some(columns) = Columns::new(table.headers) else {
        return Interpretation {
            rows: Vec::new(),
            diagnostics: vec![Diagnostic::UnsupportedInput],
        };
    };
    let mut interpretation = Interpretation::default();
    let mut cancels = Vec::new();
    for (source_row, row) in table.rows.iter().enumerate() {
        if is_total(columns.text(row, "Date")) {
            interpretation.diagnostics.push(Diagnostic::Skipped {
                source_row,
                reason: SkipReason::SummaryRow,
            });
            continue;
        }
        let (statement_row, unknown) = interpret_row(&columns, source_row, row);
        match normalize_label(columns.text(row, "Action")).as_str() {
            "CANCELBUY" => cancels.push((interpretation.rows.len(), ActivityKind::Buy)),
            "CANCELSELL" => cancels.push((interpretation.rows.len(), ActivityKind::Sell)),
            _ => {}
        }
        if let Some(raw) = unknown {
            interpretation
                .diagnostics
                .push(Diagnostic::UnknownType { source_row, raw });
        }
        interpretation.rows.push(statement_row);
    }
    hold_cancelled_trades(&columns, table, &mut interpretation, &cancels);
    interpretation
}

/// A cancellation names the trade it reverses only by repeating it, so the
/// trade with the same security, quantity, price and amount goes to review
/// with it: importing one without the other books a trade that didn't
/// happen. Of the trades posted no later than the cancellation, the nearest
/// in the file is taken, each one once.
fn hold_cancelled_trades(
    columns: &Columns,
    table: &StatementTable<'_>,
    interpretation: &mut Interpretation,
    cancels: &[(usize, ActivityKind)],
) {
    // The file's own cells, as numbers: a bond's price is converted on the
    // trade but not on its cancellation, and a workbook may write $20 for
    // $20.00.
    let facts = |row: &StatementRow| {
        let cells = &table.rows[row.source_row];
        let number = |column| columns.unsigned(cells, column).map(|text| magnitude(&text));
        (
            js::upper(columns.text(cells, "Symbol")),
            number("Quantity"),
            number("Price"),
            number("Amount"),
        )
    };
    let posted = |row: &StatementRow| match row.date {
        Some(StatementDate::Local(date)) => Some(date),
        _ => None,
    };
    let mut held = Vec::new();
    for (cancel, side) in cancels {
        let wanted = facts(&interpretation.rows[*cancel]);
        let cancelled_on = posted(&interpretation.rows[*cancel]);
        let original = interpretation
            .rows
            .iter()
            .enumerate()
            .filter(|(index, row)| {
                row.kind.as_ref() == Some(side)
                    && !held.iter().any(|(taken, _)| taken == index)
                    && facts(row) == wanted
                    && match (posted(row), cancelled_on) {
                        (Some(traded), Some(cancelled)) => traded <= cancelled,
                        _ => true,
                    }
            })
            .min_by_key(|(index, _)| index.abs_diff(*cancel))
            .map(|(index, _)| index);
        if let Some(index) = original {
            held.push((index, *cancel));
        }
    }
    // The trade waits under its cancellation's action, so review says why.
    for (index, cancel) in held {
        let cancel_row = interpretation.rows[cancel].source_row;
        let raw = columns.text(&table.rows[cancel_row], "Action").to_string();
        let row = &mut interpretation.rows[index];
        row.kind = None;
        row.subtype = None;
        let source_row = row.source_row;
        interpretation
            .diagnostics
            .push(Diagnostic::UnknownType { source_row, raw });
    }
}

/// A plain decimal without its trailing zeros: `20.00` and `20` are one
/// number.
fn magnitude(text: &str) -> String {
    match text.split_once('.') {
        Some((whole, fraction)) => match fraction.trim_end_matches('0') {
            "" => whole.to_string(),
            fraction => format!("{whole}.{fraction}"),
        },
        None => text.to_string(),
    }
}

/// The `Transactions Total` line that ends exports until 2024.
fn is_total(date: &str) -> bool {
    date.to_ascii_lowercase().starts_with("transactions total")
}

/// One row's facts, and its action when the row stays in review.
fn interpret_row(
    columns: &Columns,
    source_row: usize,
    row: &[String],
) -> (StatementRow, Option<String>) {
    let action = columns.text(row, "Action");
    let signed_amount = columns.signed(row, "Amount");
    let signed_quantity = columns.signed(row, "Quantity");
    let amount_sign = sign(signed_amount.as_deref());
    let security = Security::read(columns.text(row, "Symbol"));
    let found = rule(&normalize_label(action));

    let mut subtype = None;
    let mut is_external = None;
    let kind = found.and_then(|rule| {
        Some(match rule {
            Rule::Trade { buy, intent } => {
                // An adjusted contract doesn't cover 100 shares, and the file
                // doesn't say how many it does.
                if security.as_ref().is_some_and(Security::is_adjusted_option) {
                    return None;
                }
                let side = if buy { "BUY" } else { "SELL" };
                if intent {
                    subtype = symbols::canonicalize_subtype(side, Some(action));
                }
                if buy {
                    ActivityKind::Buy
                } else {
                    ActivityKind::Sell
                }
            }
            // Negative income, such as a reversed dividend, isn't income.
            Rule::Income(income, label) => match amount_sign {
                Some(Sign::Negative) => return None,
                _ => {
                    subtype = label.map(str::to_string);
                    income_kind(income)
                }
            },
            Rule::IncomeAdjustment(income) => match amount_sign {
                Some(Sign::Positive) => income_kind(income),
                _ => return None,
            },
            Rule::Tax => match amount_sign {
                Some(Sign::Positive) => {
                    subtype = Some(REFUND.to_string());
                    ActivityKind::Credit
                }
                _ => ActivityKind::Tax,
            },
            Rule::Fee => match amount_sign {
                Some(Sign::Positive) => {
                    subtype = Some(REFUND.to_string());
                    ActivityKind::Credit
                }
                _ => ActivityKind::Fee,
            },
            Rule::Credit(label) => match amount_sign {
                Some(Sign::Negative) => return None,
                _ => {
                    subtype = label.map(str::to_string);
                    ActivityKind::Credit
                }
            },
            Rule::CashMovement => match amount_sign {
                Some(Sign::Negative) => ActivityKind::Withdrawal,
                Some(Sign::Positive) => ActivityKind::Deposit,
                None => return None,
            },
            Rule::Transfer { external } => {
                is_external = external.then_some(true);
                let direction = sign(signed_quantity.as_deref()).or(amount_sign);
                match direction {
                    Some(Sign::Positive) => ActivityKind::TransferIn,
                    Some(Sign::Negative) => ActivityKind::TransferOut,
                    None => return None,
                }
            }
            Rule::Expiry | Rule::Exercise => {
                if !security
                    .as_ref()
                    .is_some_and(|security| security.is_option() && !security.is_adjusted_option())
                {
                    return None;
                }
                // The contract leaves with no cash; an exercise's shares move
                // on their own row. Cash or a fee here would settle the
                // contract itself, which the adjustment doesn't book, and
                // without units it closes nothing.
                if holds_cash(columns, row, "Amount")
                    || holds_cash(columns, row, "Fees & Comm")
                    || sign(signed_quantity.as_deref()).is_none()
                {
                    return None;
                }
                subtype = Some(OPTION_EXPIRY.to_string());
                ActivityKind::Adjustment
            }
            Rule::Split => match sign(signed_quantity.as_deref()) {
                Some(Sign::Positive) => ActivityKind::Split,
                _ => return None,
            },
            Rule::Review => return None,
        })
    });

    // The row is still returned without a kind, so review shows it as an
    // error; the diagnostic carries what the file wrote.
    let unknown = (kind.is_none() && !action.is_empty()).then(|| action.to_string());

    let description = columns.optional(row, "Description");
    let mut unit_price = columns.unsigned(row, "Price");
    let quantity = columns.unsigned(row, "Quantity");
    // A split's amount is its ratio, which the file doesn't give: its cash
    // column is not one.
    let amount = match kind {
        Some(ActivityKind::Split) => None,
        _ => columns.unsigned(row, "Amount"),
    };
    let fee = columns.unsigned(row, "Fees & Comm");
    // A CUSIP names stocks and funds too, so a row is typed a bond only on
    // evidence: a trade priced per $100 of face value, or bond interest.
    let cusip = security.as_ref().is_some_and(Security::named_by_cusip);
    let mut fixed_income = cusip && normalize_label(action) == "BONDINTEREST";
    if cusip && matches!(kind, Some(ActivityKind::Buy | ActivityKind::Sell)) {
        match quoted_price_unit(
            quantity.as_deref(),
            unit_price.as_deref(),
            amount.as_deref(),
            fee.as_deref(),
        ) {
            Some(PriceUnit::PerHundred) => {
                unit_price = unit_price.as_deref().map(divide_by_hundred);
                fixed_income = true;
            }
            Some(PriceUnit::PerUnit) => {}
            // Neither unit gives the amount, such as with accrued interest:
            // review asks for the price.
            None => unit_price = None,
        }
    }

    let date_text = columns.text(row, "Date").to_string();
    let date = posted_date(&date_text);
    let instrument_type = match &security {
        Some(_) if fixed_income => Some(BOND.to_string()),
        Some(security) => security.instrument_type().map(str::to_string),
        None => None,
    };
    let statement_row = StatementRow {
        source_row,
        date_text,
        date,
        kind,
        subtype,
        name: security.as_ref().and(description.clone()),
        symbol: security.map(|security| security.symbol),
        instrument_type,
        quantity,
        unit_price,
        amount,
        fee,
        currency: Some(CURRENCY.to_string()),
        description,
        is_external,
        ..StatementRow::default()
    };
    (statement_row, unknown)
}

fn income_kind(income: Income) -> ActivityKind {
    match income {
        Income::Dividend => ActivityKind::Dividend,
        Income::Interest => ActivityKind::Interest,
    }
}

/// The first date of `MM/DD/YYYY` or `MM/DD/YYYY as of MM/DD/YYYY`, as a
/// local date. A workbook's date cell reads as `YYYY-MM-DD`, or as
/// `YYYY-MM-DDTHH:MM:SS` when the cell stores the date as ISO text.
fn posted_date(text: &str) -> Option<StatementDate> {
    let first = text.split_whitespace().next()?;
    let first = first.split_once('T').map_or(first, |(date, _)| date);
    NaiveDate::parse_from_str(first, "%m/%d/%Y")
        .or_else(|_| NaiveDate::parse_from_str(first, "%Y-%m-%d"))
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(StatementDate::Local)
}

/// The security a row names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Security {
    symbol: String,
    kind: SecurityKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecurityKind {
    Listed,
    /// An option contract; `adjusted` when its root carries a digit.
    Option {
        adjusted: bool,
    },
    /// Named by its CUSIP: a bond, or a stock or fund without a ticker.
    Cusip,
}

/// `XYZ 11/20/2026 15.00 C`
static SCHWAB_OPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Z][A-Z0-9./]{0,5})\s+(\d{2})/(\d{2})/(\d{4})\s+(\d+(?:\.\d+)?)\s+([CP])$")
        .expect("static pattern")
});

/// `SPY   250321C00500000`, padded or compact.
static OCC_OPTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([A-Z][A-Z0-9./]{0,5})\s*(\d{6})([CP])(\d{8})$").expect("static pattern")
});

impl Security {
    fn read(symbol: &str) -> Option<Self> {
        let symbol = js::upper(symbol);
        let symbol = symbol.trim();
        if symbol.is_empty() {
            return None;
        }
        if let Some((occ, root)) = occ_symbol(symbol) {
            let adjusted = root.chars().any(|c| c.is_ascii_digit());
            return Some(Self {
                symbol: occ,
                kind: SecurityKind::Option { adjusted },
            });
        }
        let kind = if is_cusip(symbol) {
            SecurityKind::Cusip
        } else {
            SecurityKind::Listed
        };
        Some(Self {
            symbol: symbol.to_string(),
            kind,
        })
    }

    fn is_option(&self) -> bool {
        matches!(self.kind, SecurityKind::Option { .. })
    }

    fn is_adjusted_option(&self) -> bool {
        self.kind == SecurityKind::Option { adjusted: true }
    }

    fn named_by_cusip(&self) -> bool {
        self.kind == SecurityKind::Cusip
    }

    fn instrument_type(&self) -> Option<&'static str> {
        match self.kind {
            SecurityKind::Listed => None,
            SecurityKind::Option { .. } => Some(OPTION),
            // A CUSIP alone doesn't say what the security is.
            SecurityKind::Cusip => None,
        }
    }
}

/// A contract in either of Schwab's notations as the compact OCC symbol, and
/// its root.
fn occ_symbol(symbol: &str) -> Option<(String, String)> {
    if let Some(parts) = OCC_OPTION.captures(symbol) {
        let root = parts[1].to_string();
        return Some((
            format!("{root}{}{}{}", &parts[2], &parts[3], &parts[4]),
            root,
        ));
    }
    let parts = SCHWAB_OPTION.captures(symbol)?;
    let root = parts[1].to_string();
    let (month, day, year) = (&parts[2], &parts[3], &parts[4]);
    // Valid dates only, in the century OCC's two-digit year covers.
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?;
    let century_year = year.strip_prefix("20")?;
    let strike = strike_thousandths(&parts[5])?;
    Some((
        format!("{root}{century_year}{month}{day}{}{strike:08}", &parts[6]),
        root,
    ))
}

/// A strike such as `135.00` in thousandths of a dollar, as OCC writes it.
fn strike_thousandths(strike: &str) -> Option<u64> {
    let (whole, fraction) = strike.split_once('.').unwrap_or((strike, ""));
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 3 {
        return None;
    }
    let whole: u64 = whole.parse().ok()?;
    let fraction: u64 = format!("{fraction:0<3}").parse().ok()?;
    let value = whole.checked_mul(1000)?.checked_add(fraction)?;
    (value <= 99_999_999).then_some(value)
}

/// A nine-character CUSIP with a valid check digit. Schwab names bonds,
/// Treasuries and CDs this way, and every other security by its ticker.
fn is_cusip(symbol: &str) -> bool {
    let bytes = symbol.as_bytes();
    if bytes.len() != 9 || !bytes.iter().any(u8::is_ascii_digit) {
        return false;
    }
    let mut sum = 0;
    for (index, byte) in bytes[..8].iter().enumerate() {
        let value = match byte {
            b'0'..=b'9' => u32::from(byte - b'0'),
            b'A'..=b'Z' => u32::from(byte - b'A') + 10,
            b'*' => 36,
            b'@' => 37,
            b'#' => 38,
            _ => return false,
        };
        let value = if index % 2 == 1 { value * 2 } else { value };
        sum += value / 10 + value % 10;
    }
    let check = (10 - sum % 10) % 10;
    bytes[8].is_ascii_digit() && u32::from(bytes[8] - b'0') == check
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PriceUnit {
    /// Per unit: quantity × price is the amount.
    PerUnit,
    /// Per $100 of face value: quantity × price / 100 is the amount.
    PerHundred,
}

/// How a CUSIP trade's price is quoted, read from its amount within the fee
/// and 1%; `None` when neither unit gives the amount, or the row lacks one
/// of the numbers.
fn quoted_price_unit(
    quantity: Option<&str>,
    price: Option<&str>,
    amount: Option<&str>,
    fee: Option<&str>,
) -> Option<PriceUnit> {
    let number = |value: Option<&str>| value.and_then(js::number);
    let (quantity, price, amount) = (number(quantity)?, number(price)?, number(amount)?);
    let tolerance = number(fee).unwrap_or(0.0) + amount * 0.01;
    let matches = |total: f64| (total - amount).abs() <= tolerance;
    if matches(quantity * price) {
        Some(PriceUnit::PerUnit)
    } else if matches(quantity * price / 100.0) {
        Some(PriceUnit::PerHundred)
    } else {
        None
    }
}

/// Moves a plain decimal's point two places left, digit for digit.
fn divide_by_hundred(value: &str) -> String {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let whole = format!("{whole:0>3}");
    let (whole, moved) = whole.split_at(whole.len() - 2);
    let whole = whole.trim_start_matches('0');
    let fraction = format!("{moved}{fraction}");
    let fraction = fraction.trim_end_matches('0');
    match (whole.is_empty(), fraction.is_empty()) {
        (true, true) => "0".to_string(),
        (true, false) => format!("0.{fraction}"),
        (false, true) => whole.to_string(),
        (false, false) => format!("{whole}.{fraction}"),
    }
}
