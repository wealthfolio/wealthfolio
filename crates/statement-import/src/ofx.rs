//! OFX and QFX bank and credit card statements.
//!
//! Core reads the file (OFX 1.x SGML or 2.x XML) into the typed records
//! below; [`OfxImporter`] turns their transactions into rows. Values stay as
//! the file writes them: the importer reads the sign, the date and the type,
//! and core reads the numbers.
//!
//! A transaction id (`FITID`) is unique only within one institution and
//! account, so the row's source record id carries both.

use std::collections::HashMap;

use chrono::NaiveDate;

use crate::{
    ActivityKind, Diagnostic, Interpretation, StatementDate, StatementImporter, StatementInput,
    StatementRow,
};

/// The bank and credit card statements of one OFX file, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfxDocument {
    pub statements: Vec<OfxStatement>,
}

/// Which kind of account a statement is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfxAccountKind {
    /// `STMTRS`: a bank account, identified by its bank (`BANKID`, a routing
    /// or sort code) and account number.
    Bank {
        bank_id: String,
        /// `ACCTTYPE`: `CHECKING`, `SAVINGS`, `MONEYMRKT`, `CREDITLINE`, `CD`.
        account_type: String,
    },
    /// `CCSTMTRS`: a credit card, identified by its card account number.
    CreditCard,
}

/// One account's statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfxStatement {
    pub kind: OfxAccountKind,
    /// `ACCTID`.
    pub account_id: String,
    /// `CURDEF`: the currency amounts are in unless a transaction says
    /// otherwise.
    pub currency: Option<String>,
    pub transactions: Vec<OfxTransaction>,
}

/// One `STMTTRN`, its values as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfxTransaction {
    /// `TRNTYPE`, such as `DEBIT`, `CREDIT`, `INT` or `FEE`.
    pub trn_type: String,
    /// `DTPOSTED`, such as `20260115` or `20260115120000.000[-5:EST]`.
    pub posted: String,
    /// `TRNAMT`, signed: negative takes money out of the account.
    pub amount: String,
    /// `FITID`.
    pub fitid: String,
    /// `NAME`, or the name of a `PAYEE` aggregate.
    pub name: Option<String>,
    pub memo: Option<String>,
    /// `CURRENCY/CURSYM`: the amount is in this currency instead of the
    /// statement's.
    pub currency: Option<String>,
    /// `CORRECTFITID`: the earlier transaction this one corrects.
    pub correct_fitid: Option<String>,
    /// `CORRECTACTION`: `REPLACE` or `DELETE`.
    pub correct_action: Option<String>,
}

impl OfxStatement {
    /// How the statement names its account, for account assignment.
    pub fn account_reference(&self) -> &str {
        &self.account_id
    }

    /// A transaction id scoped by institution and account. `None` when the
    /// file gives no id.
    fn source_record_id(&self, fitid: &str) -> Option<String> {
        let fitid = fitid.trim();
        if fitid.is_empty() {
            return None;
        }
        Some(match &self.kind {
            OfxAccountKind::Bank { bank_id, .. } => {
                format!(
                    "ofx:bank:{}:{}:{fitid}",
                    bank_id.trim(),
                    self.account_id.trim()
                )
            }
            // A card number names its issuer (its first digits).
            OfxAccountKind::CreditCard => format!("ofx:cc:{}:{fitid}", self.account_id.trim()),
        })
    }
}

/// Column labels of [`inspection_table`]: the OFX tags each column shows.
pub const INSPECTION_HEADERS: [&str; 9] = [
    "ACCTID",
    "DTPOSTED",
    "TRNTYPE",
    "TRNAMT",
    "CURRENCY",
    "NAME",
    "MEMO",
    "FITID",
    "CORRECTFITID",
];

/// The transactions as a table, one row per transaction in file order, for
/// showing the file. Row `n` is the transaction the importer reports as
/// `source_row` `n`. The importer reads the records, not this table.
pub fn inspection_table(document: &OfxDocument) -> (Vec<String>, Vec<Vec<String>>) {
    let headers = INSPECTION_HEADERS.iter().map(|h| h.to_string()).collect();
    let rows = transactions(document)
        .map(|(statement, transaction)| {
            vec![
                statement.account_reference().to_string(),
                transaction.posted.clone(),
                transaction.trn_type.clone(),
                transaction.amount.clone(),
                transaction_currency(statement, transaction).unwrap_or_default(),
                transaction.name.clone().unwrap_or_default(),
                transaction.memo.clone().unwrap_or_default(),
                transaction.fitid.clone(),
                transaction.correct_fitid.clone().unwrap_or_default(),
            ]
        })
        .collect();
    (headers, rows)
}

/// The statement's accounts in file order, as [`OfxStatement::account_reference`]
/// names them, each with how many transactions it has. An account with no
/// transactions, or with a blank reference, is left out.
pub fn statement_accounts(document: &OfxDocument) -> Vec<(String, usize)> {
    let mut accounts: Vec<(String, usize)> = Vec::new();
    let mut positions: HashMap<&str, usize> = HashMap::new();
    for statement in &document.statements {
        let reference = crate::js::trim(statement.account_reference());
        let count = statement.transactions.len();
        if reference.is_empty() || count == 0 {
            continue;
        }
        match positions.get(reference) {
            Some(&position) => accounts[position].1 += count,
            None => {
                positions.insert(reference, accounts.len());
                accounts.push((reference.to_string(), count));
            }
        }
    }
    accounts
}

/// Every transaction with its statement, in file order.
fn transactions(
    document: &OfxDocument,
) -> impl Iterator<Item = (&OfxStatement, &OfxTransaction)> + '_ {
    document.statements.iter().flat_map(|statement| {
        statement
            .transactions
            .iter()
            .map(move |transaction| (statement, transaction))
    })
}

fn transaction_currency(statement: &OfxStatement, transaction: &OfxTransaction) -> Option<String> {
    transaction
        .currency
        .as_deref()
        .or(statement.currency.as_deref())
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_uppercase)
}

/// Turns the transactions of OFX bank and credit card statements into rows.
#[derive(Debug, Clone, Copy, Default)]
pub struct OfxImporter;

impl StatementImporter for OfxImporter {
    fn id(&self) -> &'static str {
        "ofx"
    }

    fn name(&self) -> &'static str {
        "OFX / QFX"
    }

    fn detect(&self, input: &StatementInput<'_>) -> bool {
        matches!(input, StatementInput::Ofx(_))
    }

    fn interpret(&self, input: &StatementInput<'_>) -> Interpretation {
        let StatementInput::Ofx(document) = input else {
            return Interpretation {
                rows: Vec::new(),
                diagnostics: vec![Diagnostic::UnsupportedInput],
            };
        };
        let mut interpretation = Interpretation::default();
        for (source_row, (statement, transaction)) in transactions(document).enumerate() {
            if let Some(corrected_id) = transaction.correct_fitid.as_deref() {
                interpretation.diagnostics.push(Diagnostic::Correction {
                    source_row,
                    action: transaction
                        .correct_action
                        .as_deref()
                        .map(|a| a.trim().to_uppercase())
                        .unwrap_or_default(),
                    corrected_id: corrected_id.trim().to_string(),
                });
            }
            interpretation
                .rows
                .push(row(source_row, statement, transaction));
        }
        interpretation
    }
}

fn row(source_row: usize, statement: &OfxStatement, transaction: &OfxTransaction) -> StatementRow {
    let amount = signed_amount(&transaction.amount);
    let negative = amount.as_ref().is_some_and(|(negative, _)| *negative);
    let (kind, subtype) = kind_for(&statement.kind, &transaction.trn_type, negative);
    StatementRow {
        source_row,
        date_text: transaction.posted.trim().to_string(),
        date: posted_date(&transaction.posted)
            .map(|date| StatementDate::Local(date.and_hms_opt(0, 0, 0).unwrap_or_default())),
        kind: Some(kind),
        subtype: subtype.map(str::to_string),
        amount: amount.map(|(_, magnitude)| magnitude),
        currency: transaction_currency(statement, transaction),
        account: Some(statement.account_reference().to_string()),
        description: description(transaction),
        source_record_id: statement.source_record_id(&transaction.fitid),
        ..StatementRow::default()
    }
}

/// The calendar day the bank posted the transaction, as the file writes it.
/// The time and zone that may follow are left out: a bank posts on a day,
/// and `20260115000000[0:GMT]` read as an instant would fall on the 14th
/// west of UTC.
fn posted_date(posted: &str) -> Option<NaiveDate> {
    let digits = posted.trim().get(..8)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    NaiveDate::parse_from_str(digits, "%Y%m%d").ok()
}

/// The amount's sign and its magnitude as decimal text with `.` as the
/// separator. OFX writes a point and no grouping, but some banks write a
/// decimal comma: a lone comma is the decimal separator, and with both the
/// later one is. `None` when the text isn't a number.
fn signed_amount(amount: &str) -> Option<(bool, String)> {
    let text: String = amount.chars().filter(|c| !c.is_whitespace()).collect();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(&text)),
    };
    let digits = match (digits.rfind('.'), digits.rfind(',')) {
        (Some(point), Some(comma)) if comma > point => digits.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => digits.replace(',', ""),
        (None, Some(_)) => digits.replace(',', "."),
        _ => digits.to_string(),
    };
    let valid = !digits.is_empty()
        && digits.bytes().any(|b| b.is_ascii_digit())
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && digits.matches('.').count() <= 1;
    if !valid {
        return None;
    }
    let is_zero = digits.bytes().all(|b| b == b'0' || b == b'.');
    Some((negative && !is_zero, digits))
}

/// The activity a transaction is, from its statement's kind, its type and
/// the sign of its amount.
///
/// Bank accounts: interest (`INT`, and `DIV`, which credit unions use for
/// interest on share accounts) is interest when paid and a fee when charged;
/// fees and service charges are fees, and a refunded one is a refund; every
/// other type is a deposit or a withdrawal by its sign, transfers included,
/// since the statement doesn't say where the money went.
///
/// Credit cards use the card import's types: purchases are withdrawals,
/// cash advances transfers out, interest charged is interest, and fees are
/// fees. Money in is a payment (a transfer in) whatever its type: card
/// issuers write payments as `CREDIT` as often as `PAYMENT`, and the file
/// doesn't tell a payment from a merchant refund, so review can change it.
/// Interest or a fee given back is a refund.
fn kind_for(
    account: &OfxAccountKind,
    trn_type: &str,
    negative: bool,
) -> (ActivityKind, Option<&'static str>) {
    let trn_type = trn_type.trim().to_uppercase();
    let refund = (ActivityKind::Credit, Some(REFUND));
    match account {
        OfxAccountKind::Bank { .. } => match (trn_type.as_str(), negative) {
            ("INT" | "DIV", false) => (ActivityKind::Interest, None),
            ("INT" | "DIV", true) => (ActivityKind::Fee, None),
            ("FEE" | "SRVCHG", true) => (ActivityKind::Fee, None),
            ("FEE" | "SRVCHG", false) => refund,
            (_, false) => (ActivityKind::Deposit, None),
            (_, true) => (ActivityKind::Withdrawal, None),
        },
        OfxAccountKind::CreditCard => match (trn_type.as_str(), negative) {
            ("INT", true) => (ActivityKind::Interest, None),
            ("FEE" | "SRVCHG", true) => (ActivityKind::Fee, None),
            ("CASH" | "ATM", true) => (ActivityKind::TransferOut, None),
            (_, true) => (ActivityKind::Withdrawal, None),
            ("INT" | "FEE" | "SRVCHG", false) => refund,
            (_, false) => (ActivityKind::TransferIn, None),
        },
    }
}

/// The subtype of a credit that gives back money spent.
const REFUND: &str = "REFUND";

/// The payee and memo, the memo left out when it repeats the payee.
fn description(transaction: &OfxTransaction) -> Option<String> {
    let name = transaction.name.as_deref().map(str::trim).unwrap_or("");
    let memo = transaction.memo.as_deref().map(str::trim).unwrap_or("");
    let text = match (name.is_empty(), memo.is_empty()) {
        (true, true) => return None,
        (false, true) => name.to_string(),
        (true, false) => memo.to_string(),
        (false, false) if memo.eq_ignore_ascii_case(name) => name.to_string(),
        (false, false) => format!("{name} - {memo}"),
    };
    Some(text)
}
