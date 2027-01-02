//! Fixtures in `fixtures/` use the export's real header with made-up values.
//! No value holds a comma or a quote, so these tests split lines on commas;
//! core's tests read the same files through its CSV reader.

use chrono::NaiveDate;

use super::{WealthsimpleImporter, ID};
use crate::builtin;
use crate::{
    ActivityKind, Diagnostic, Interpretation, SkipReason, StatementDate, StatementImporter,
    StatementInput, StatementRow, StatementTable,
};

const JANUARY: &str = include_str!("fixtures/activities-january.csv");
const OVERLAP: &str = include_str!("fixtures/activities-overlap.csv");
const FX: &str = include_str!("fixtures/fx-conversions.csv");
const EDGE_CASES: &str = include_str!("fixtures/edge-cases.csv");
const CREDIT_CARD: &str = include_str!("fixtures/credit-card.csv");
const CHEQUING: &str = include_str!("fixtures/chequing.csv");

fn table(csv: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut lines = csv.lines().filter(|line| !line.trim().is_empty());
    let split = |line: &str| line.split(',').map(str::to_string).collect::<Vec<_>>();
    let headers = split(lines.next().expect("header line"));
    let rows = lines.map(split).collect();
    (headers, rows)
}

fn interpret(csv: &str) -> Interpretation {
    let (headers, rows) = table(csv);
    WealthsimpleImporter.interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }))
}

fn detect(csv: &str) -> Vec<&'static str> {
    let (headers, rows) = table(csv);
    builtin::detect(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }))
}

fn kinds(result: &Interpretation) -> Vec<Option<ActivityKind>> {
    result.rows.iter().map(|row| row.kind.clone()).collect()
}

/// A wall-clock time; core places it in the user's timezone.
fn at(y: i32, m: u32, d: u32, h: u32, min: u32, sec: u32) -> Option<StatementDate> {
    NaiveDate::from_ymd_opt(y, m, d)
        .and_then(|date| date.and_hms_opt(h, min, sec))
        .map(StatementDate::Local)
}

/// The edge cases' header with the given rows.
fn export(rows: &[&str]) -> String {
    let header = EDGE_CASES.lines().next().expect("header");
    std::iter::once(header)
        .chain(rows.iter().copied())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn detects_the_activities_export_by_its_header() {
    for fixture in [JANUARY, OVERLAP, FX, EDGE_CASES, CREDIT_CARD, CHEQUING] {
        assert_eq!(detect(fixture), vec![ID]);
    }
    // Header case and surrounding spaces don't matter.
    let upper = JANUARY.replacen("effective_date,", " EFFECTIVE_DATE ,", 1);
    assert_eq!(detect(&upper), vec![ID]);
}

/// A day without a time; core places it at midnight in the user's timezone.
fn day(y: i32, m: u32, d: u32) -> Option<StatementDate> {
    at(y, m, d, 0, 0, 0)
}

#[test]
fn reads_the_credit_card_export_with_the_card_import_types() {
    let result = interpret(CREDIT_CARD);
    let read: Vec<_> = result
        .rows
        .iter()
        .map(|row| {
            (
                row.source_row,
                row.date,
                row.kind.clone(),
                row.subtype.as_deref(),
                row.amount.as_deref(),
                row.description.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        read,
        vec![
            (
                0,
                day(2026, 2, 3),
                Some(ActivityKind::Withdrawal),
                None,
                Some("42.18"),
                Some("Corner Grocer")
            ),
            (
                1,
                day(2026, 2, 3),
                Some(ActivityKind::Withdrawal),
                None,
                Some("42.18"),
                Some("Corner Grocer")
            ),
            (
                2,
                day(2026, 2, 5),
                Some(ActivityKind::Credit),
                Some("REFUND"),
                Some("15.00"),
                Some("Hardware Depot")
            ),
            (
                3,
                day(2026, 2, 10),
                Some(ActivityKind::TransferIn),
                None,
                Some("250.00"),
                None
            ),
            (
                4,
                day(2026, 2, 12),
                Some(ActivityKind::Withdrawal),
                None,
                Some("6.50"),
                Some("Night Train Cafe")
            ),
        ]
    );
    for row in &result.rows {
        assert_eq!(row.account.as_deref(), Some("Wealthsimple credit card"));
        assert_eq!(row.currency.as_deref(), Some("CAD"));
        assert_eq!(
            (&row.symbol, &row.quantity, row.is_external),
            (&None, &None, None)
        );
    }
    // The pending hotel charge can still change; the next export has it.
    assert_eq!(
        result.diagnostics,
        vec![Diagnostic::Skipped {
            source_row: 5,
            reason: SkipReason::Pending
        }]
    );
}

#[test]
fn reads_a_card_row_against_its_type_by_its_sign() {
    let header = CREDIT_CARD.lines().next().expect("header");
    let result = interpret(&[
        header,
        "2026-03-01,Wealthsimple credit card,Purchase,Completed,Shoe Shop,20.00,CAD,,Clothing,",
        "2026-03-02,Wealthsimple credit card,Refund,Completed,Shoe Shop,-20.00,CAD,,Clothing,",
        "2026-03-03,Wealthsimple credit card,Payment,Completed,,-250.00,CAD,,Uncategorized,",
        "2026-03-04,Wealthsimple credit card,Cash advance,Completed,,-60.00,CAD,,Uncategorized,",
        "2026-03-05,Wealthsimple credit card,Cashback,Completed,,5.00,CAD,,Uncategorized,",
    ].join("\n"));
    assert_eq!(result.rows[4].subtype.as_deref(), Some("BONUS"));
    assert_eq!(
        kinds(&result),
        vec![
            Some(ActivityKind::Credit),
            Some(ActivityKind::Withdrawal),
            Some(ActivityKind::TransferOut),
            None,
            Some(ActivityKind::Credit),
        ]
    );
    assert_eq!(
        result.diagnostics,
        vec![Diagnostic::UnknownType {
            source_row: 3,
            raw: "Cash advance".to_string()
        }]
    );
}

#[test]
fn reads_the_chequing_export() {
    let result = interpret(CHEQUING);
    let read: Vec<_> = result
        .rows
        .iter()
        .map(|row| {
            (
                row.kind.clone().expect("a known type"),
                row.subtype.as_deref(),
                row.amount.as_deref().expect("an amount"),
                row.description.as_deref().expect("a description"),
            )
        })
        .collect();
    assert_eq!(
        read,
        vec![
            (ActivityKind::Interest, None, "4.25", "Interest"),
            (
                ActivityKind::TransferOut,
                None,
                "100.00",
                "Internal Transfer"
            ),
            (
                ActivityKind::TransferIn,
                None,
                "100.00",
                "Internal Transfer"
            ),
            (
                ActivityKind::TransferOut,
                None,
                "250.00",
                "Credit Card Payment"
            ),
            (ActivityKind::Deposit, None, "1500.00", "Deposit"),
            (ActivityKind::Deposit, None, "60.00", "Sam Sample"),
            (ActivityKind::Withdrawal, None, "85.40", "Sample Hydro"),
            (ActivityKind::Withdrawal, None, "20.00", "P 2 P Payment"),
            (ActivityKind::Withdrawal, None, "12.75", "Spend"),
            (
                ActivityKind::Credit,
                Some("REIMBURSEMENT"),
                "12.75",
                "Spend"
            ),
            (ActivityKind::Withdrawal, None, "43.00", "Corner ATM"),
            (
                ActivityKind::Credit,
                Some("REIMBURSEMENT"),
                "3.00",
                "Reimbursement"
            ),
            (ActivityKind::Credit, Some("BONUS"), "1.10", "Reimbursement"),
            (ActivityKind::Credit, Some("BONUS"), "25.00", "Promotion"),
            (
                ActivityKind::Withdrawal,
                None,
                "0.90",
                "Parent Paid Interest"
            ),
        ]
    );

    let transfer = &result.rows[1];
    assert_eq!(transfer.date, at(2026, 2, 2, 0, 0, 0));
    assert_eq!(transfer.account.as_deref(), Some("10000001"));
    assert_eq!(transfer.currency.as_deref(), Some("CAD"));
    assert_eq!(transfer.comment.as_deref(), Some("Holiday fund"));
    // Blank, not missing: the duplicate check needs it to find earlier imports.
    assert_eq!(transfer.payee.as_deref(), Some(""));
    assert_eq!(transfer.is_external, None);
    // One file can hold several accounts.
    assert_eq!(result.rows[2].account.as_deref(), Some("10000002"));
    assert_eq!(result.rows[5].payee.as_deref(), Some("Sam Sample"));
    // Nothing keeps the payee's email address.
    assert!(!format!("{result:?}").contains("example.com"));

    // Neither moved money: one never will, the other can still change.
    assert_eq!(
        result.diagnostics,
        vec![
            Diagnostic::Skipped {
                source_row: 15,
                reason: SkipReason::Cancelled
            },
            Diagnostic::Skipped {
                source_row: 16,
                reason: SkipReason::Pending
            },
        ]
    );
}

#[test]
fn reads_the_chequing_export_without_account_names_and_tags() {
    let csv = "transaction_date,transaction_time,account_number,account_type,transaction_type,transaction_sub_type,status,payee,payee_email,amount,currency,notes\n\
        2026-02-05,18:45:10,10000001,Chequing,Deposit,E Transfer,Completed,Sam Sample,sam@example.com,60.00,CAD,\n";
    assert_eq!(detect(csv), vec![ID]);
    let result = interpret(csv);
    assert_eq!(kinds(&result), vec![Some(ActivityKind::Deposit)]);
    assert_eq!(result.rows[0].account.as_deref(), Some("10000001"));
}

#[test]
fn reads_the_direction_of_a_grouped_chequing_amount() {
    let header = CHEQUING.lines().next().expect("header");
    let (headers, mut rows) = table(&format!(
        "{header}\n2026-03-04,00:00:00,10000001,Chequing,Chequing,Withdrawal,E Transfer,Completed,Sam Sample,,AMOUNT,CAD,,"
    ));
    // Set as a cell, since `table` splits on every comma.
    for cell in rows[0].iter_mut().filter(|cell| *cell == "AMOUNT") {
        *cell = "-1,000.00".to_string();
    }
    let result = WealthsimpleImporter.interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }));
    assert_eq!(kinds(&result), vec![Some(ActivityKind::Withdrawal)]);
    assert_eq!(result.rows[0].amount.as_deref(), Some("1000.00"));
}

#[test]
fn reads_the_direction_of_a_grouped_card_amount() {
    let header = CREDIT_CARD.lines().next().expect("header");
    let (headers, mut rows) = table(&format!(
        "{header}\n2026-03-04,Wealthsimple credit card,Purchase,Completed,Corner Grocer,AMOUNT,CAD,,Groceries,"
    ));
    // Set as a cell, since `table` splits on every comma.
    for cell in rows[0].iter_mut().filter(|cell| *cell == "AMOUNT") {
        *cell = "-1,000.00".to_string();
    }
    let result = WealthsimpleImporter.interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }));
    assert_eq!(kinds(&result), vec![Some(ActivityKind::Withdrawal)]);
    assert_eq!(result.rows[0].amount.as_deref(), Some("1000.00"));
}

#[test]
fn keeps_a_chequing_row_it_cannot_type_in_review() {
    let header = CHEQUING.lines().next().expect("header");
    let result = interpret(
        &[
            header,
            "2026-03-01,00:00:00,10000001,Chequing,Chequing,Interest,,Completed,,,-4.25,CAD,,",
            "2026-03-02,00:00:00,10000001,Chequing,Chequing,Cheque,,Completed,,,-60.00,CAD,,",
            "2026-03-03,00:00:00,10000001,Chequing,Chequing,Withdrawal,E Transfer,Completed,Sam Sample,,60.00,CAD,,",
        ]
        .join("\n"),
    );
    assert_eq!(
        kinds(&result),
        vec![None, None, Some(ActivityKind::Deposit)]
    );
    assert_eq!(
        result.diagnostics,
        vec![
            Diagnostic::UnknownType {
                source_row: 0,
                raw: "Interest".to_string()
            },
            Diagnostic::UnknownType {
                source_row: 1,
                raw: "Cheque".to_string()
            },
        ]
    );
}

#[test]
fn does_not_detect_other_files() {
    assert!(
        detect("Date,Type,Symbol,Quantity,Price,Amount\n2026-01-05,BUY,AAPL,1,1,1\n").is_empty()
    );
    // The retired template's column, without the export's own date columns.
    assert!(detect(
        "transaction_date,account_id,activity_type,activity_sub_type,symbol,name,currency,quantity,unit_price,commission,net_cash_amount\n"
    )
    .is_empty());
    // One signature column missing.
    let without_commission = JANUARY.replacen(",commission,", ",fees,", 1);
    assert!(detect(&without_commission).is_empty());
}

#[test]
fn the_registry_finds_the_importer_by_id() {
    let importer = builtin::importer(ID).expect("registered");
    assert_eq!(importer.id(), "wealthsimple");
    assert_eq!(importer.name(), "Wealthsimple");
    assert!(builtin::importer("generic").is_none());
    assert!(builtin::importer("unknown").is_none());
}

#[test]
fn reads_every_row_of_a_statement_including_the_last() {
    let result = interpret(JANUARY);
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    assert_eq!(
        kinds(&result),
        [
            ActivityKind::Deposit,
            ActivityKind::Buy,
            ActivityKind::TransferOut,
            ActivityKind::TransferIn,
            ActivityKind::Buy,
            ActivityKind::Dividend,
            ActivityKind::Dividend,
            ActivityKind::Tax,
            ActivityKind::Deposit,
            ActivityKind::Buy,
            ActivityKind::Interest,
            ActivityKind::Withdrawal,
            ActivityKind::Sell,
            ActivityKind::Adjustment,
            ActivityKind::Adjustment,
            ActivityKind::Dividend,
        ]
        .map(Some)
    );
    let rows: Vec<usize> = result.rows.iter().map(|row| row.source_row).collect();
    assert_eq!(rows, (0..16).collect::<Vec<_>>());
    let last = result.rows.last().expect("last row");
    assert_eq!(last.amount.as_deref(), Some("1.10"));
    assert_eq!(last.date, at(2026, 1, 31, 7, 0, 0));
}

#[test]
fn reads_a_trade_with_its_effective_date_and_the_security_name_as_description() {
    let result = interpret(JANUARY);
    let buy = &result.rows[1];
    assert_eq!(
        buy,
        &StatementRow {
            source_row: 1,
            date_text: "2026-01-05".into(),
            // The effective date, not the settlement date, at its time.
            date: at(2026, 1, 5, 14, 30, 12),
            kind: Some(ActivityKind::Buy),
            symbol: Some("VFV".into()),
            name: Some("Vanguard S&P 500 Index ETF".into()),
            quantity: Some("10".into()),
            unit_price: Some("120.50".into()),
            amount: Some("1205.00".into()),
            fee: Some("0".into()),
            currency: Some("CAD".into()),
            account: Some("WK0000001CAD".into()),
            description: Some("Vanguard S&P 500 Index ETF".into()),
            ..StatementRow::default()
        }
    );
    let sell = &result.rows[12];
    assert_eq!(sell.kind, Some(ActivityKind::Sell));
    assert_eq!(sell.quantity.as_deref(), Some("2"));
    assert_eq!(sell.amount.as_deref(), Some("250.00"));
}

#[test]
fn reads_the_account_of_each_row() {
    let result = interpret(JANUARY);
    let accounts: std::collections::BTreeSet<&str> = result
        .rows
        .iter()
        .filter_map(|row| row.account.as_deref())
        .collect();
    assert_eq!(
        accounts.into_iter().collect::<Vec<_>>(),
        ["WK0000001CAD", "WK0000002CAD"]
    );
}

#[test]
fn reads_eft_rows_from_the_sign_of_the_amount() {
    let result = interpret(JANUARY);
    let deposit = &result.rows[0];
    assert_eq!(deposit.kind, Some(ActivityKind::Deposit));
    assert_eq!(deposit.amount.as_deref(), Some("1500.00"));
    assert_eq!(deposit.subtype, None);
    assert_eq!(deposit.is_external, None);
    // Cash rows have no security, so no name and no description.
    assert_eq!(deposit.description, None);
    assert_eq!(deposit.symbol, None);
    let withdrawal = &result.rows[11];
    assert_eq!(withdrawal.kind, Some(ActivityKind::Withdrawal));
    assert_eq!(withdrawal.amount.as_deref(), Some("200.00"));
}

#[test]
fn reads_an_fx_conversion_as_two_internal_legs_the_linker_pairs() {
    let result = interpret(JANUARY);
    for (row, kind, currency, amount) in [
        (&result.rows[2], ActivityKind::TransferOut, "CAD", "137.50"),
        (&result.rows[3], ActivityKind::TransferIn, "USD", "100.00"),
    ] {
        assert_eq!(row.kind, Some(kind));
        assert_eq!(row.subtype.as_deref(), Some("FxExchange"));
        assert_eq!(row.is_external, Some(false));
        assert_eq!(row.currency.as_deref(), Some(currency));
        assert_eq!(row.amount.as_deref(), Some(amount));
        assert_eq!(row.symbol, None);
        assert_eq!(row.date, at(2026, 1, 8, 10, 0, 5));
    }
}

#[test]
fn reads_the_dash_sub_type_as_empty() {
    let result = interpret(JANUARY);
    let dividend = &result.rows[5];
    assert_eq!(dividend.kind, Some(ActivityKind::Dividend));
    assert_eq!(dividend.subtype, None);
    assert_eq!(dividend.amount.as_deref(), Some("4.20"));
}

#[test]
fn cash_rows_carry_no_quantity() {
    // The export repeats the amount in `quantity` on every cash row.
    let result = interpret(JANUARY);
    for index in [0, 2, 3, 5, 6, 7, 10, 11, 13, 14, 15] {
        let row = &result.rows[index];
        assert_eq!(row.quantity, None, "row {index}: {:?}", row.kind);
        assert!(row.amount.is_some(), "row {index}");
    }
    for index in [1, 4, 9, 12] {
        assert!(result.rows[index].quantity.is_some(), "trade {index}");
    }
}

#[test]
fn reads_nrt_as_tax() {
    let result = interpret(JANUARY);
    let tax = &result.rows[7];
    assert_eq!(tax.kind, Some(ActivityKind::Tax));
    assert_eq!(tax.amount.as_deref(), Some("0.02"));
    assert_eq!(tax.symbol.as_deref(), Some("AAPL"));
}

#[test]
fn reads_return_of_capital_and_non_cash_distributions_as_cost_basis_adjustments() {
    let result = interpret(JANUARY);
    let return_of_capital = &result.rows[13];
    assert_eq!(return_of_capital.kind, Some(ActivityKind::Adjustment));
    assert_eq!(
        return_of_capital.subtype.as_deref(),
        Some("RETURN_OF_CAPITAL")
    );
    assert_eq!(return_of_capital.amount.as_deref(), Some("1.50"));
    assert_eq!(return_of_capital.symbol.as_deref(), Some("ZWC"));
    let distribution = &result.rows[14];
    assert_eq!(distribution.kind, Some(ActivityKind::Adjustment));
    assert_eq!(
        distribution.subtype.as_deref(),
        Some("NOTIONAL_DISTRIBUTION")
    );
    assert_eq!(distribution.amount.as_deref(), Some("2.25"));
}

#[test]
fn reads_every_leg_of_same_day_conversions() {
    let result = interpret(FX);
    assert!(result.diagnostics.is_empty());
    assert_eq!(
        kinds(&result),
        [
            ActivityKind::TransferOut,
            ActivityKind::TransferIn,
            ActivityKind::TransferOut,
            ActivityKind::TransferIn,
            ActivityKind::TransferOut,
            ActivityKind::TransferIn,
        ]
        .map(Some)
    );
    assert!(result
        .rows
        .iter()
        .all(|row| row.is_external == Some(false) && row.subtype.as_deref() == Some("FxExchange")));
}

#[test]
fn keeps_a_split_without_its_ratio_for_review() {
    let result = interpret(EDGE_CASES);
    let split = &result.rows[0];
    assert_eq!(split.kind, Some(ActivityKind::Split));
    assert_eq!(split.quantity.as_deref(), Some("1.5"));
    // The export states the shares added, not the ratio review asks for.
    assert_eq!(split.amount, None);
}

#[test]
fn reads_a_trade_side_from_its_signs_or_its_position_intent() {
    let result = interpret(EDGE_CASES);
    let sale = &result.rows[1];
    assert_eq!(sale.kind, Some(ActivityKind::Sell));
    assert_eq!(sale.quantity.as_deref(), Some("2"));
    let option = &result.rows[2];
    assert_eq!(option.kind, Some(ActivityKind::Sell));
    assert_eq!(option.subtype.as_deref(), Some("POSITION_OPEN"));
    assert_eq!(option.fee.as_deref(), Some("0.75"));
    assert_eq!(option.unit_price.as_deref(), Some("3.50"));
}

/// A contract's price is stated per share or for the whole contract; the
/// cash says which, and the app keeps it per share.
#[test]
fn an_option_price_is_per_share() {
    for stated in ["2.00", "200.00"] {
        let row = format!(
            "2026-03-06,10:20:00,,WK0000001CAD,My TFSA,TFSA,Trade,BUY,Bought 2 contracts,LONG,ZZQR270618C00050000,ZZQR270618C00050000,ZZQR Jun 18 2027 50 Call,USD,2,{stated},1.50,-401.50"
        );
        let result = interpret(&export(&[&row]));
        let price = result.rows[0]
            .unit_price
            .as_deref()
            .and_then(crate::js::number);
        assert_eq!(price, Some(2.0), "{stated}");
    }
}

#[test]
fn reads_internal_security_transfers_as_internal_without_a_counterpart() {
    let result = interpret(EDGE_CASES);
    let incoming = &result.rows[3];
    assert_eq!(incoming.kind, Some(ActivityKind::TransferIn));
    assert_eq!(incoming.is_external, Some(false));
    assert_eq!(incoming.quantity.as_deref(), Some("5"));
    let outgoing = &result.rows[4];
    assert_eq!(outgoing.kind, Some(ActivityKind::TransferOut));
    assert_eq!(outgoing.is_external, Some(false));
}

#[test]
fn reads_credits_tax_and_outgoing_transfers() {
    let result = interpret(EDGE_CASES);
    assert_eq!(result.rows[5].kind, Some(ActivityKind::Credit));
    assert_eq!(result.rows[5].subtype.as_deref(), Some("REFUND"));
    assert_eq!(result.rows[6].kind, Some(ActivityKind::Credit));
    // Cash back is money from outside the portfolio.
    assert_eq!(result.rows[6].subtype.as_deref(), Some("BONUS"));
    assert_eq!(result.rows[7].kind, Some(ActivityKind::Tax));
    assert_eq!(result.rows[8].kind, Some(ActivityKind::Withdrawal));
    assert_eq!(result.rows[8].amount.as_deref(), Some("75.00"));
}

#[test]
fn an_unknown_type_is_a_review_error_not_a_skip() {
    let result = interpret(EDGE_CASES);
    // Every row comes back; the unknown ones without a kind.
    assert_eq!(result.rows.len(), 22);
    for index in [9, 10, 17, 18, 19] {
        assert_eq!(result.rows[index].kind, None, "row {index}");
    }
    assert_eq!(
        result.diagnostics,
        vec![
            Diagnostic::UnknownType {
                source_row: 9,
                raw: "MysteryEvent".into(),
            },
            // A corporate action is a split only when its sub-type says so.
            Diagnostic::UnknownType {
                source_row: 10,
                raw: "CorporateAction (MERGER)".into(),
            },
            // A name change to another symbol: the file holds no units of
            // either before it, so nothing says what it does.
            Diagnostic::UnknownType {
                source_row: 17,
                raw: "LegacyCorporateAction (NAME_CHANGE)".into(),
            },
            Diagnostic::UnknownType {
                source_row: 18,
                raw: "LegacyCorporateAction (NAME_CHANGE)".into(),
            },
            // A units correction without the row that undoes it.
            Diagnostic::UnknownType {
                source_row: 19,
                raw: "Correction (ANOMALY)".into(),
            },
        ]
    );
    // Review gets the units the file wrote.
    assert_eq!(result.rows[18].quantity.as_deref(), Some("5"));
}

#[test]
fn reads_a_staking_reward_as_interest_paid_in_the_coin() {
    let result = interpret(EDGE_CASES);
    let reward = &result.rows[12];
    assert_eq!(reward.kind, Some(ActivityKind::Interest));
    assert_eq!(reward.subtype.as_deref(), Some("STAKING_REWARD"));
    assert_eq!(reward.symbol.as_deref(), Some("ETH"));
    assert_eq!(reward.instrument_type.as_deref(), Some("CRYPTO"));
    assert_eq!(reward.quantity.as_deref(), Some("0.0012"));
    assert_eq!(reward.unit_price.as_deref(), Some("3000.00"));
    assert_eq!(reward.amount.as_deref(), Some("3.60"));
    assert_eq!(reward.currency.as_deref(), Some("USD"));
}

#[test]
fn reads_security_transfers_with_a_wallet_elsewhere_as_external() {
    let result = interpret(EDGE_CASES);
    let incoming = &result.rows[13];
    assert_eq!(incoming.kind, Some(ActivityKind::TransferIn));
    assert_eq!(incoming.is_external, Some(true));
    assert_eq!(incoming.quantity.as_deref(), Some("2"));
    assert_eq!(incoming.amount.as_deref(), Some("300.00"));
    let outgoing = &result.rows[14];
    assert_eq!(outgoing.kind, Some(ActivityKind::TransferOut));
    assert_eq!(outgoing.is_external, Some(true));
    assert_eq!(outgoing.quantity.as_deref(), Some("0.5"));
}

#[test]
fn a_negative_refund_is_a_fee() {
    let result = interpret(EDGE_CASES);
    let reversal = &result.rows[15];
    assert_eq!(reversal.kind, Some(ActivityKind::Fee));
    assert_eq!(reversal.subtype, None);
    assert_eq!(reversal.amount.as_deref(), Some("0.40"));
}

#[test]
fn leaves_a_lone_units_correction_to_review() {
    let result = interpret(EDGE_CASES);
    let units = &result.rows[19];
    assert_eq!(units.kind, None);
    assert_eq!(units.symbol.as_deref(), Some("ETH"));
    assert_eq!(units.quantity.as_deref(), Some("0.0003"));
}

#[test]
fn leaves_out_units_corrected_up_and_down_on_one_day() {
    let result = interpret(&export(&[
        "2026-03-15,00:00:00,,WK0000003CAD,My Crypto,Crypto,Correction,ANOMALY,Corrected quantity of shares by 0.0003,LONG,ETH,ETH,Ethereum,,0.0003,,,",
        "2026-03-15,00:00:00,,WK0000003CAD,My Crypto,Crypto,Correction,ANOMALY,Corrected quantity of shares by -0.0003,LONG,ETH,ETH,Ethereum,,-0.0003,,,",
    ]));
    assert!(result.rows.is_empty(), "{:?}", result.rows);
    assert_eq!(
        result.diagnostics,
        [0, 1].map(|source_row| Diagnostic::Skipped {
            source_row,
            reason: SkipReason::CancelsOut,
        })
    );
}

#[test]
fn a_write_off_is_a_fee_or_a_credit() {
    // It brings the account's cash to zero: booking nothing would leave
    // the balance the broker wrote off.
    let result = interpret(EDGE_CASES);
    let write_off = &result.rows[20];
    assert_eq!(write_off.kind, Some(ActivityKind::Fee));
    assert_eq!(write_off.amount.as_deref(), Some("0.07"));
    let result = interpret(&export(&[
        "2026-03-15,00:00:00,,WK0000001CAD,My TFSA,TFSA,Correction,WRITE_OFF,Write-off,,,,,CAD,0.07,,,0.07",
    ]));
    assert_eq!(result.rows[0].kind, Some(ActivityKind::Credit));
    assert_eq!(result.rows[0].subtype, None);
}

#[test]
fn a_management_fee_refund_is_a_refund() {
    let result = interpret(&export(&[
        "2026-03-13,08:00:00,,WK0000001CAD,My TFSA,TFSA,AdministrativePayment,MANAGEMENT_FEE_REFUND,CAD credited,,,,,CAD,0.40,,,0.40",
    ]));
    assert_eq!(result.rows[0].kind, Some(ActivityKind::Credit));
    assert_eq!(result.rows[0].subtype.as_deref(), Some("REFUND"));
}

#[test]
fn an_option_exercise_closes_the_contract_and_trades_the_shares() {
    let result = interpret(&export(&[
        "2026-03-13,16:30:00,,WK0000001CAD,My TFSA,TFSA,OptionExercise,-,Exercised 1 contract,LONG,AAPL,AAPL,Apple Inc,USD,-100,250.00,0,25000.00",
    ]));
    assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
    // A put exercised: the shares are sold at the strike.
    let shares = &result.rows[0];
    assert_eq!(shares.kind, Some(ActivityKind::Sell));
    assert_eq!(shares.quantity.as_deref(), Some("100"));
    assert_eq!(shares.unit_price.as_deref(), Some("250.00"));
    // The contract leaves with no cash, as an expiry does.
    let contract = &interpret(EDGE_CASES).rows[16];
    assert_eq!(contract.kind, Some(ActivityKind::Adjustment));
    assert_eq!(contract.subtype.as_deref(), Some("OPTION_EXPIRY"));
    assert_eq!(contract.symbol.as_deref(), Some("AAPL261218C00250000"));
    assert_eq!(contract.quantity.as_deref(), Some("1"));
}

#[test]
fn reads_a_split_ratio_from_the_units_held_before_it() {
    let result = interpret(&export(&[
        "2026-01-05,10:00:00,,WK0000001CAD,My TFSA,TFSA,Trade,BUY,Bought 3 shares,LONG,NVDA,NVDA,Nvidia,USD,3,100.00,0,-300.00",
        "2026-01-06,10:00:00,,WK0000001CAD,My TFSA,TFSA,InternalSecurityTransfer,-,Transfer in,,NVDA,NVDA,Nvidia,USD,2,,,500.00",
        // Another account's units don't count.
        "2026-01-06,10:00:00,,WK0000002CAD,My RRSP,RRSP,Trade,BUY,Bought 7 shares,LONG,NVDA,NVDA,Nvidia,USD,7,100.00,0,-700.00",
        "2026-02-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,SPLIT,Corrected quantity of shares by 45,LONG,NVDA,NVDA,Nvidia,,45,,,",
    ]));
    let split = &result.rows[3];
    assert_eq!(split.kind, Some(ActivityKind::Split));
    assert_eq!(split.amount.as_deref(), Some("10"));
    assert_eq!(split.quantity, None);
}

#[test]
fn reads_shares_replaced_on_one_day_as_a_split_or_as_nothing() {
    let result = interpret(&export(&[
        "2022-01-05,10:00:00,,WK0000001CAD,My TFSA,TFSA,Trade,BUY,Bought 30 shares,LONG,XYZ,XYZ,Xyz,CAD,30,10.00,0,-300.00",
        "2022-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Corrected quantity of shares by -30,LONG,XYZ,XYZ,Xyz,,-30,,,",
        "2022-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Corrected quantity of shares by 15,LONG,XYZ,XYZ,Xyz,,15,,,",
        "2024-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Distribution of -15 shares,LONG,XYZ,XYZ,Xyz,,-15,,,",
        "2024-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Distribution of 15 shares,LONG,XYZ,XYZ,Xyz,,15,,,",
    ]));
    assert!(
        result
            .diagnostics
            .iter()
            .all(|d| !matches!(d, Diagnostic::UnknownType { .. })),
        "{:?}",
        result.diagnostics
    );
    // Thirty shares for fifteen: a one-for-two consolidation, on one row.
    let kinds: Vec<_> = result
        .rows
        .iter()
        .map(|row| (row.source_row, row.kind.clone(), row.amount.clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            (0, Some(ActivityKind::Buy), Some("300.00".to_string())),
            (2, Some(ActivityKind::Split), Some("0.5".to_string())),
        ]
    );
    assert_eq!(
        result.diagnostics,
        [
            (1, SkipReason::CombinedIntoSplit),
            (3, SkipReason::CancelsOut),
            (4, SkipReason::CancelsOut),
        ]
        .map(|(source_row, reason)| Diagnostic::Skipped { source_row, reason })
    );
}

#[test]
fn a_split_keeps_the_units_the_broker_rounded_fractional_shares_to() {
    let result = interpret(&export(&[
        "2022-01-05,10:00:00,,WK0000001CAD,My TFSA,TFSA,Trade,BUY,Bought,LONG,XYZ,XYZ,Xyz,CAD,32.4447,10.00,0,-324.45",
        "2022-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Corrected quantity of shares by -32.4447,LONG,XYZ,XYZ,Xyz,,-32.4447,,,",
        "2022-06-01,00:00:00,,WK0000001CAD,My TFSA,TFSA,LegacyCorporateAction,NAME_CHANGE,Corrected quantity of shares by 16.2224,LONG,XYZ,XYZ,Xyz,,16.2224,,,",
    ]));
    let split = &result.rows[1];
    assert_eq!(split.kind, Some(ActivityKind::Split));
    // Not 0.5: selling all 16.2224 shares later must not go short.
    let ratio: f64 = split.amount.as_deref().unwrap().parse().unwrap();
    assert!((32.4447 * ratio - 16.2224).abs() < 1e-8, "{ratio}");
}

#[test]
fn reads_money_moved_between_the_users_accounts_as_one_transfer() {
    let result = interpret(&export(&[
        "2026-02-02,11:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,TRANSFER_TF,Money transfer out of the account,,,,,CAD,-500.00,,,-500.00",
        "2026-02-02,11:00:00,,WK0000002CAD,My RRSP,RRSP,MoneyMovement,TRANSFER_TF,Money transfer into the account,,,,,CAD,500.00,,,500.00",
        // Across currencies, at the stated rate.
        "2026-02-03,12:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,TRANSFER_TF,Money transfer out of the account FX Rate: 0.7,,,,,CAD,-100.00,,,-100.00",
        "2026-02-03,12:00:00,,WK0000002CAD,My RRSP,RRSP,MoneyMovement,TRANSFER_TF,Money transfer into the account,,,,,USD,70.00,,,70.00",
        // Not at the same second: a withdrawal and a deposit.
        "2026-02-04,09:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,EFT,Withdrawal,,,,,CAD,-50.00,,,-50.00",
        "2026-02-04,09:00:01,,WK0000002CAD,My RRSP,RRSP,MoneyMovement,EFT,Deposit,,,,,CAD,50.00,,,50.00",
        // Two moves of one amount out of one account into two others: which
        // pairs with which doesn't matter, all four are internal.
        "2026-02-06,09:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,TRANSFER,Money transfer out of the account,,,,,CAD,-30.00,,,-30.00",
        "2026-02-06,09:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,TRANSFER,Money transfer out of the account,,,,,CAD,-30.00,,,-30.00",
        "2026-02-06,09:00:00,,WK0000002CAD,My RRSP,RRSP,MoneyMovement,EFT,Deposit,,,,,CAD,30.00,,,30.00",
        "2026-02-06,09:00:00,,WK0000003CAD,My Crypto,Crypto,MoneyMovement,EFT,Deposit,,,,,CAD,30.00,,,30.00",
        // Two deposits in two accounts could be the other side: neither is
        // read as it.
        "2026-02-05,09:00:00,,WK0000001CAD,My TFSA,TFSA,MoneyMovement,TRANSFER,Money transfer out of the account,,,,,CAD,-20.00,,,-20.00",
        "2026-02-05,09:00:00,,WK0000002CAD,My RRSP,RRSP,MoneyMovement,EFT,Deposit,,,,,CAD,20.00,,,20.00",
        "2026-02-05,09:00:00,,WK0000003CAD,My Crypto,Crypto,MoneyMovement,EFT,Deposit,,,,,CAD,20.00,,,20.00",
    ]));
    let read: Vec<_> = result
        .rows
        .iter()
        .map(|row| (row.kind.clone(), row.is_external))
        .collect();
    let transfer = |kind| (Some(kind), Some(false));
    assert_eq!(
        read,
        [
            transfer(ActivityKind::TransferOut),
            transfer(ActivityKind::TransferIn),
            transfer(ActivityKind::TransferOut),
            transfer(ActivityKind::TransferIn),
            (Some(ActivityKind::Withdrawal), None),
            (Some(ActivityKind::Deposit), None),
            transfer(ActivityKind::TransferOut),
            transfer(ActivityKind::TransferOut),
            transfer(ActivityKind::TransferIn),
            transfer(ActivityKind::TransferIn),
            (Some(ActivityKind::Withdrawal), None),
            (Some(ActivityKind::Deposit), None),
            (Some(ActivityKind::Deposit), None),
        ]
    );
    assert_eq!(result.rows[3].amount.as_deref(), Some("70.00"));
}

#[test]
fn takes_a_trade_price_from_the_cash_when_the_stated_price_disagrees() {
    let result = interpret(&export(&[
        // The stated price was converted twice; the cash is what moved.
        "2021-02-10,10:00:00,,WK0000003CAD,My Crypto,Crypto,Trade,BUY,Purchase of 0.01 BTC,LONG,BTC,BTC,Bitcoin,CAD,0.01,84000.00,10.00,-670.00",
        // Within 5%: the stated price stays.
        "2021-02-10,10:00:00,,WK0000001CAD,My TFSA,TFSA,Trade,BUY,Bought 10 shares,LONG,VFV,VFV,Vanguard,CAD,10,100.00,1.00,-1001.00",
    ]));
    assert_eq!(result.rows[0].unit_price.as_deref(), Some("66000"));
    assert_eq!(result.rows[0].fee.as_deref(), Some("10.00"));
    assert_eq!(result.rows[0].amount.as_deref(), Some("670.00"));
    assert_eq!(result.rows[1].unit_price.as_deref(), Some("100.00"));
}

#[test]
fn reads_the_date_alone_when_the_time_is_missing() {
    let result = interpret(&export(&[
        "2026-03-05,,,WK0000001CAD,My TFSA,TFSA,Interest,-,Interest,,,,,CAD,1.00,,,1.00",
    ]));
    assert_eq!(result.rows[0].date, at(2026, 3, 5, 0, 0, 0));
}

#[test]
fn marks_securities_of_the_crypto_account_as_crypto() {
    let result = interpret(EDGE_CASES);
    let buy = &result.rows[21];
    assert_eq!(buy.kind, Some(ActivityKind::Buy));
    assert_eq!(buy.instrument_type.as_deref(), Some("CRYPTO"));
    // Other accounts' securities, and cash rows, get no type.
    assert_eq!(result.rows[1].instrument_type, None);
    assert_eq!(result.rows[20].instrument_type, None);
}

#[test]
fn a_row_without_an_account_leaves_it_to_review() {
    let result = interpret(EDGE_CASES);
    let fee = &result.rows[11];
    assert_eq!(fee.kind, Some(ActivityKind::Fee));
    assert_eq!(fee.account, None);
    assert_eq!(fee.amount.as_deref(), Some("2.00"));
}

#[test]
fn keeps_an_account_written_as_a_dash_for_assignment() {
    // The wizard lists the account cell as written; reading `-` as no
    // account would drop the user's assignment for it.
    let (headers, mut rows) = table(JANUARY);
    let account = headers
        .iter()
        .position(|name| name == "account_id")
        .unwrap();
    rows[0][account] = "-".to_string();
    let result = WealthsimpleImporter.interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }));
    assert_eq!(result.rows[0].account.as_deref(), Some("-"));
}

#[test]
fn a_table_without_the_signature_is_unsupported() {
    let headers = vec!["Date".to_string(), "Amount".to_string()];
    let rows = vec![vec!["2026-01-01".to_string(), "5".to_string()]];
    let result = WealthsimpleImporter.interpret(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }));
    assert!(result.rows.is_empty());
    assert_eq!(result.diagnostics, vec![Diagnostic::UnsupportedInput]);
}
