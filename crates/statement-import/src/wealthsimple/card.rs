//! The Wealthsimple credit card export.
//!
//! One row per card transaction:
//!
//! `transaction_date, account_name, transaction_type, status, merchant,
//! amount, currency, notes, category, tags`
//!
//! The card import's types, from `transaction_type` and the sign of `amount`
//! (negative is money spent):
//!
//! - **Purchase:** a withdrawal; a positive one gives money back, so it is a
//!   refund.
//! - **Refund:** a credit with the `REFUND` subtype; a negative one is a
//!   purchase.
//! - **Cashback and redeemed rewards:** a bonus when credited.
//! - **Payment:** money paid onto the card, a transfer in; a negative one
//!   takes it back, a transfer out.
//! - **Pending** transactions are left out: their amount and date can still
//!   change, and the next export has them once they are completed.
//!
//! `transaction_date` is a date without a time. The merchant is the description.
//! `account_name` is the account reference: the export names the card, not
//! its number. `category`, `notes` and `tags` aren't read.

use crate::dates;
use crate::js;
use crate::numbers;
use crate::symbols::normalize_label;
use crate::{ActivityKind, Diagnostic, Interpretation, SkipReason, StatementRow, StatementTable};

/// The columns the importer reads, plus `status` and `category`, which mark
/// this export. Detection needs all of them.
const SIGNATURE: [&str; 8] = [
    "transaction_date",
    "account_name",
    "transaction_type",
    "status",
    "merchant",
    "amount",
    "currency",
    "category",
];

/// The export writes plain decimals with `.`.
const DECIMAL_SEPARATOR: &str = ".";
const THOUSANDS_SEPARATOR: &str = "auto";

/// The subtype of a credit that gives back money spent.
const REFUND: &str = "REFUND";

/// The signature columns' positions.
pub(super) struct Columns {
    positions: [usize; SIGNATURE.len()],
}

impl Columns {
    pub(super) fn new(table: &StatementTable<'_>) -> Option<Self> {
        let mut positions = [0; SIGNATURE.len()];
        for (slot, name) in positions.iter_mut().zip(SIGNATURE) {
            *slot = table
                .headers
                .iter()
                .rposition(|header| js::trim(header).eq_ignore_ascii_case(name))?;
        }
        Some(Self { positions })
    }

    /// The cell's trimmed text as written.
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
}

pub(super) fn interpret_table(table: &StatementTable<'_>, columns: &Columns) -> Interpretation {
    let mut interpretation = Interpretation::default();
    for (source_row, row) in table.rows.iter().enumerate() {
        if normalize_label(columns.text(row, "status")) == "PENDING" {
            interpretation.diagnostics.push(Diagnostic::Skipped {
                source_row,
                reason: SkipReason::Pending,
            });
            continue;
        }
        let amount = numbers::parse_signed(
            Some(columns.text(row, "amount")),
            DECIMAL_SEPARATOR,
            THOUSANDS_SEPARATOR,
        );
        let negative = amount
            .as_deref()
            .is_some_and(|amount| amount.starts_with('-'));
        let label = columns.text(row, "transaction_type");
        let (kind, subtype) = match (normalize_label(label).as_str(), negative) {
            ("PURCHASE" | "REFUND", true) => (Some(ActivityKind::Withdrawal), None),
            ("PURCHASE" | "REFUND", false) => (Some(ActivityKind::Credit), Some(REFUND)),
            ("CASHBACK" | "REWARDS" | "REWARDSREDEMPTION", false) => {
                (Some(ActivityKind::Credit), Some(super::BONUS))
            }
            ("PAYMENT", false) => (Some(ActivityKind::TransferIn), None),
            ("PAYMENT", true) => (Some(ActivityKind::TransferOut), None),
            _ => (None, None),
        };
        if kind.is_none() {
            interpretation.diagnostics.push(Diagnostic::UnknownType {
                source_row,
                raw: label.to_string(),
            });
        }
        let date_text = columns.text(row, "transaction_date").to_string();
        interpretation.rows.push(StatementRow {
            source_row,
            date: dates::parse_iso(&date_text),
            date_text,
            kind,
            subtype: subtype.map(str::to_string),
            amount: amount.map(numbers::without_sign),
            currency: columns.optional(row, "currency"),
            account: columns.optional(row, "account_name"),
            description: columns.optional(row, "merchant"),
            ..StatementRow::default()
        });
    }
    interpretation
}
