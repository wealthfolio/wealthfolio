//! Fixtures in `fixtures/` use the export's real header with made-up values.
//! No value holds a comma or a quote, so these tests split lines on commas;
//! core's tests read the same files through its CSV reader.

use chrono::NaiveDate;

use super::{WealthsimpleImporter, ID};
use crate::builtin;
use crate::{
    ActivityKind, Diagnostic, Interpretation, StatementDate, StatementImporter, StatementInput,
    StatementRow, StatementTable,
};

const JANUARY: &str = include_str!("fixtures/activities-january.csv");
const OVERLAP: &str = include_str!("fixtures/activities-overlap.csv");
const FX: &str = include_str!("fixtures/fx-conversions.csv");
const EDGE_CASES: &str = include_str!("fixtures/edge-cases.csv");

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

fn midnight(y: i32, m: u32, d: u32) -> Option<StatementDate> {
    NaiveDate::from_ymd_opt(y, m, d)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(StatementDate::Local)
}

#[test]
fn detects_the_activities_export_by_its_header() {
    for fixture in [JANUARY, OVERLAP, FX, EDGE_CASES] {
        assert_eq!(detect(fixture), vec![ID]);
    }
    // Header case and surrounding spaces don't matter.
    let upper = JANUARY.replacen("effective_date,", " EFFECTIVE_DATE ,", 1);
    assert_eq!(detect(&upper), vec![ID]);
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
    assert_eq!(last.date, midnight(2026, 1, 31));
}

#[test]
fn reads_a_trade_with_its_effective_date_and_the_security_name_as_comment() {
    let result = interpret(JANUARY);
    let buy = &result.rows[1];
    assert_eq!(
        buy,
        &StatementRow {
            source_row: 1,
            date_text: "2026-01-05".into(),
            // The effective date, not the settlement date, and no time of day.
            date: midnight(2026, 1, 5),
            kind: Some(ActivityKind::Buy),
            symbol: Some("VFV".into()),
            name: Some("Vanguard S&P 500 Index ETF".into()),
            quantity: Some("10".into()),
            unit_price: Some("120.50".into()),
            amount: Some("1205.00".into()),
            fee: Some("0".into()),
            currency: Some("CAD".into()),
            account: Some("WK0000001CAD".into()),
            comment: Some("Vanguard S&P 500 Index ETF".into()),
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
    // Cash rows have no security, so no name and no comment.
    assert_eq!(deposit.comment, None);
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
        assert_eq!(row.date, midnight(2026, 1, 8));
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
    assert_eq!(result.rows[6].subtype.as_deref(), Some("REBATE"));
    assert_eq!(result.rows[7].kind, Some(ActivityKind::Tax));
    assert_eq!(result.rows[8].kind, Some(ActivityKind::Withdrawal));
    assert_eq!(result.rows[8].amount.as_deref(), Some("75.00"));
}

#[test]
fn an_unknown_type_is_a_review_error_not_a_skip() {
    let result = interpret(EDGE_CASES);
    // Every row comes back; the unknown ones without a kind.
    assert_eq!(result.rows.len(), 22);
    for index in [9, 10, 16, 17, 18, 19, 20] {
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
            // An exercise closes the option and moves the shares; no single
            // type states that.
            Diagnostic::UnknownType {
                source_row: 16,
                raw: "OptionExercise".into(),
            },
            Diagnostic::UnknownType {
                source_row: 17,
                raw: "LegacyCorporateAction (NAME_CHANGE)".into(),
            },
            Diagnostic::UnknownType {
                source_row: 18,
                raw: "LegacyCorporateAction (NAME_CHANGE)".into(),
            },
            Diagnostic::UnknownType {
                source_row: 19,
                raw: "Correction (ANOMALY)".into(),
            },
            Diagnostic::UnknownType {
                source_row: 20,
                raw: "Correction (WRITE_OFF)".into(),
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
fn leaves_corrections_to_review() {
    let result = interpret(EDGE_CASES);
    // Units are corrected up and down in pairs; without a direction the two
    // rows of a pair would read as duplicates.
    let units = &result.rows[19];
    assert_eq!(units.kind, None);
    assert_eq!(units.symbol.as_deref(), Some("ETH"));
    assert_eq!(units.quantity.as_deref(), Some("0.0003"));
    // An adjustment without a subtype would book no cash, so a write-off
    // waits for the user to pick its type.
    let write_off = &result.rows[20];
    assert_eq!(write_off.kind, None);
    assert_eq!(write_off.symbol, None);
    assert_eq!(write_off.amount.as_deref(), Some("0.07"));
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
