//! Statement importers: turn what a reader decoded from a statement into
//! activity facts.
//!
//! The crate is pure by construction. It depends on no workspace crate and on
//! nothing that can reach the network, storage or portfolio state
//! (`tests/dependencies.rs` keeps that list closed). An importer states what a
//! row says; core converts the rows to its import contract and decides what
//! they mean (accounting, classification, duplicate identity).
//!
//! The generic column mapper ([`generic::GenericMapper`]) is configured by an
//! import template. Built-in importers ([`builtin`]) read one source each,
//! such as [`wealthsimple`] and [`schwab`]. The OFX normalizer
//! ([`ofx::OfxImporter`]) reads bank and credit card statements.

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use serde::Serialize;

pub mod builtin;
mod dates;
pub mod generic;
mod js;
mod numbers;
pub mod ofx;
pub mod schwab;
mod symbols;
#[cfg(test)]
mod tests;
pub mod wealthsimple;

pub use symbols::{normalize_instrument_type, split_instrument_prefixed_symbol};

/// A decoded table: headers and rows as plain text. A column is its index;
/// its header is the label templates use to find it.
#[derive(Debug, Clone, Copy)]
pub struct StatementTable<'a> {
    pub headers: &'a [String],
    pub rows: &'a [Vec<String>],
}

/// What a reader produced. Tables come from CSV and spreadsheets; a typed
/// records format keeps its records, so importers match on it.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum StatementInput<'a> {
    Table(StatementTable<'a>),
    /// The statements of an OFX or QFX file.
    Ofx(&'a ofx::OfxDocument),
}

/// Interprets one statement source.
pub trait StatementImporter {
    /// Stable identifier, such as `"generic"`.
    fn id(&self) -> &'static str;
    /// Name shown when the importer is offered.
    fn name(&self) -> &'static str;
    /// Whether the input carries this source's signature. Detection only
    /// proposes an importer; every row is still interpreted and checked.
    fn detect(&self, input: &StatementInput<'_>) -> bool;
    /// Pure: no network, no portfolio state.
    fn interpret(&self, input: &StatementInput<'_>) -> Interpretation;
    /// How many title lines this source writes above its header, read from a
    /// file's first records. The reader drops them before it takes the
    /// header, so the table has the source's columns. `0` when the records
    /// don't start with this source's title.
    fn title_rows(&self, _records: &[Vec<String>]) -> usize {
        0
    }
    /// What the input is when it is another file from this importer's source
    /// that the importer doesn't read, such as a broker's positions export:
    /// a stable code the app names the file by. `None` for anything else.
    fn unsupported(&self, _input: &StatementInput<'_>) -> Option<&'static str> {
        None
    }
}

/// The rows an importer produced, and what it has to say about the others.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Interpretation {
    /// One per source row that became an activity, in source order.
    pub rows: Vec<StatementRow>,
    pub diagnostics: Vec<Diagnostic>,
}

/// The crate's own activity kinds. Core maps each one to its activity type
/// with an exhaustive match, so a new kind doesn't compile until core maps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ActivityKind {
    Buy,
    Sell,
    Split,
    Dividend,
    Interest,
    Deposit,
    Withdrawal,
    TransferIn,
    TransferOut,
    Fee,
    Tax,
    Credit,
    Adjustment,
    /// A label a template maps to that isn't one of the kinds above, kept as
    /// written so review reports it.
    Other(String),
}

impl ActivityKind {
    /// The kind a template's type label names, matched exactly as written.
    pub fn from_label(label: &str) -> Self {
        match label {
            "BUY" => Self::Buy,
            "SELL" => Self::Sell,
            "SPLIT" => Self::Split,
            "DIVIDEND" => Self::Dividend,
            "INTEREST" => Self::Interest,
            "DEPOSIT" => Self::Deposit,
            "WITHDRAWAL" => Self::Withdrawal,
            "TRANSFER_IN" => Self::TransferIn,
            "TRANSFER_OUT" => Self::TransferOut,
            "FEE" => Self::Fee,
            "TAX" => Self::Tax,
            "CREDIT" => Self::Credit,
            "ADJUSTMENT" => Self::Adjustment,
            other => Self::Other(other.to_string()),
        }
    }
}

/// A date as the statement gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum StatementDate {
    /// A calendar day: the value carries no time of day.
    Day(NaiveDate),
    /// Wall-clock time with no zone. Core places it in the device's timezone.
    Local(NaiveDateTime),
    /// An instant: the value carried an offset, or was a Unix timestamp.
    Instant(DateTime<Utc>),
}

/// The listing a template's symbol mapping attaches to a symbol.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub exchange_mic: Option<String>,
    pub quote_ccy: Option<String>,
    pub quote_mode: Option<String>,
    pub provider_id: Option<String>,
    pub provider_symbol: Option<String>,
}

/// What one source row says. Facts only: no asset id, no account id, no
/// duplicate key.
///
/// Numbers are decimal text with `.` as the separator and no sign, as read
/// from the cell; core turns them into decimals.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatementRow {
    /// Index of the source row in the table's rows.
    pub source_row: usize,
    /// The date cell, trimmed; empty when the row has none.
    pub date_text: String,
    /// The date read from `date_text`; `None` when no format reads it.
    pub date: Option<StatementDate>,
    pub kind: Option<ActivityKind>,
    pub subtype: Option<String>,
    pub symbol: Option<String>,
    /// The security's name.
    pub name: Option<String>,
    pub isin: Option<String>,
    pub instrument_type: Option<String>,
    pub listing: Listing,
    pub quantity: Option<String>,
    pub unit_price: Option<String>,
    pub amount: Option<String>,
    pub fee: Option<String>,
    pub tax: Option<String>,
    pub fx_rate: Option<String>,
    /// The row's currency; `None` when the file gives none.
    pub currency: Option<String>,
    /// The statement's reference to the account, such as an account number.
    pub account: Option<String>,
    /// The statement's own text for the transaction, as the source gives it;
    /// `Some("")` when its column is blank.
    pub description: Option<String>,
    /// The payee's name, as the source gives it; `Some("")` when its column
    /// is blank.
    pub payee: Option<String>,
    /// The user's notes.
    pub comment: Option<String>,
    /// Whether a transfer crosses the tracked-account boundary, when the
    /// statement says so.
    pub is_external: Option<bool>,
    /// The source's own id for the transaction, scoped so it is unique within
    /// one account. Core keys duplicates by it instead of by the values.
    pub source_record_id: Option<String>,
}

/// Something an importer reports about a row it did not turn into an
/// activity, or could not fully read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Diagnostic {
    /// The row was left out on purpose.
    #[serde(rename_all = "camelCase")]
    Skipped {
        source_row: usize,
        reason: SkipReason,
    },
    /// The row's type label maps to no activity kind. The row is still
    /// returned, without a kind, so review shows it as an error.
    #[serde(rename_all = "camelCase")]
    UnknownType { source_row: usize, raw: String },
    /// The importer can't read this kind of input.
    UnsupportedInput,
    /// The row replaces or deletes an earlier transaction. It is returned as
    /// written and not applied; review shows it as an error.
    #[serde(rename_all = "camelCase")]
    Correction {
        source_row: usize,
        /// `REPLACE` or `DELETE`, as the statement writes it.
        action: String,
        /// The id of the transaction it corrects.
        corrected_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SkipReason {
    /// The template maps the row's type to "skip".
    MappedToSkip,
    /// The user left the row out in the mapping step.
    SkippedByUser,
    /// The row and others on its day add and take away the same units of a
    /// security, with no cash: together they change nothing.
    CancelsOut,
    /// The row is one side of a split that another row of its day states.
    CombinedIntoSplit,
    /// The transaction isn't completed yet: its amount and date can change.
    Pending,
    /// The transaction was cancelled, so it never moved money.
    Cancelled,
    /// The statement's total line, not an activity.
    SummaryRow,
}
