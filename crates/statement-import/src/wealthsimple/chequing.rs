//! The Wealthsimple chequing export, also written for savings accounts.
//!
//! One row per transaction, for one or more accounts:
//!
//! `transaction_date, transaction_time, account_number, account_name,
//! account_type, transaction_type, transaction_sub_type, status, payee,
//! payee_email, amount, currency, notes, tags`
//!
//! Exports from before December 2026 have no `account_name` and no `tags`.
//!
//! The type comes from `transaction_type` and the sign of `amount` (negative
//! is money out):
//!
//! - **Internal transfers** between the user's accounts, and **credit card
//!   payments:** a transfer. The file doesn't say which account is on the
//!   other side.
//! - **Interest** received: interest.
//! - **Spending** with the prepaid card: a withdrawal; a positive one gives
//!   money back, so it is a reimbursement: money from outside, where a
//!   `REFUND` is a reversed fee and counts as income.
//! - **Promotions** and **cashback:** a bonus. Any other reimbursement, such
//!   as a cash machine's fee, is a reimbursement.
//! - **Deposits, withdrawals, payments to people, cash withdrawals** and
//!   **interest a parent pays** on a child's account: a deposit or a
//!   withdrawal, by the sign.
//! - A row whose sign goes against a type that has only one stays in review.
//! - Only **completed** transactions are read. A cancelled one never moved
//!   money; the next export has the others once they are completed.
//!
//! The date is `transaction_date` alone, as in the card export: the duplicate
//! check compares UTC days, and an evening `transaction_time` can fall on the
//! next one, away from the same row imported before by its columns.
//! `account_number` is the account reference, as names can repeat. The
//! description is the payee, or the type where the file names no payee.
//! `payee_email` isn't read: nothing needs it.

use super::{BONUS, DECIMAL_SEPARATOR, THOUSANDS_SEPARATOR};
use crate::dates;
use crate::js;
use crate::numbers;
use crate::symbols::{normalize_label, REIMBURSEMENT};
use crate::{ActivityKind, Diagnostic, Interpretation, SkipReason, StatementRow, StatementTable};

/// The columns that identify the export, which are in both layouts. Detection
/// needs all of them; the importer reads all but `transaction_time`.
const SIGNATURE: [&str; 10] = [
    "transaction_date",
    "transaction_time",
    "account_number",
    "transaction_type",
    "transaction_sub_type",
    "status",
    "payee",
    "amount",
    "currency",
    "notes",
];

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

/// The activity kind and subtype of a normalized type and sub-type.
fn kind_for(
    label: &str,
    sub_label: &str,
    negative: bool,
) -> Option<(ActivityKind, Option<&'static str>)> {
    Some(match (label, negative) {
        ("INTERNALTRANSFER" | "CREDITCARDPAYMENT", true) => (ActivityKind::TransferOut, None),
        ("INTERNALTRANSFER" | "CREDITCARDPAYMENT", false) => (ActivityKind::TransferIn, None),
        ("INTEREST", false) => (ActivityKind::Interest, None),
        ("PROMOTION", false) => (ActivityKind::Credit, Some(BONUS)),
        ("REIMBURSEMENT", false) if sub_label == "CASHBACK" => (ActivityKind::Credit, Some(BONUS)),
        ("REIMBURSEMENT" | "SPEND", false) => (ActivityKind::Credit, Some(REIMBURSEMENT)),
        (
            "SPEND" | "DEPOSIT" | "WITHDRAWAL" | "P2PPAYMENT" | "PREPAIDCARD"
            | "PARENTPAIDINTEREST",
            true,
        ) => (ActivityKind::Withdrawal, None),
        ("DEPOSIT" | "WITHDRAWAL" | "P2PPAYMENT" | "PREPAIDCARD" | "PARENTPAIDINTEREST", false) => {
            (ActivityKind::Deposit, None)
        }
        _ => return None,
    })
}

pub(super) fn interpret_table(table: &StatementTable<'_>, columns: &Columns) -> Interpretation {
    let mut interpretation = Interpretation::default();
    for (source_row, row) in table.rows.iter().enumerate() {
        let skipped = match normalize_label(columns.text(row, "status")).as_str() {
            "COMPLETED" => None,
            "CANCELLED" => Some(SkipReason::Cancelled),
            _ => Some(SkipReason::Pending),
        };
        if let Some(reason) = skipped {
            interpretation
                .diagnostics
                .push(Diagnostic::Skipped { source_row, reason });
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
        let sub_label = columns.text(row, "transaction_sub_type");
        let (kind, subtype) = kind_for(
            &normalize_label(label),
            &normalize_label(sub_label),
            negative,
        )
        .map_or((None, None), |(kind, subtype)| (Some(kind), subtype));
        if kind.is_none() {
            interpretation.diagnostics.push(Diagnostic::UnknownType {
                source_row,
                raw: label.to_string(),
            });
        }
        let date_text = columns.text(row, "transaction_date").to_string();
        let payee = columns.text(row, "payee").to_string();
        interpretation.rows.push(StatementRow {
            source_row,
            date: dates::parse_iso(&date_text),
            date_text,
            kind,
            subtype: subtype.map(str::to_string),
            amount: amount.map(numbers::without_sign),
            currency: columns.optional(row, "currency"),
            account: columns.optional(row, "account_number"),
            description: if payee.is_empty() {
                columns.optional(row, "transaction_type")
            } else {
                Some(payee.clone())
            },
            payee: Some(payee),
            comment: columns.optional(row, "notes"),
            ..StatementRow::default()
        });
    }
    interpretation
}
