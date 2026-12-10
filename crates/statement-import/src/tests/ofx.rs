//! The OFX normalizer: typed records in, rows out.

use chrono::NaiveDate;

use crate::generic::{GenericMapper, GenericMapperConfig};
use crate::ofx::{
    inspection_table, statement_accounts, OfxAccountKind, OfxDocument, OfxImporter, OfxStatement,
    OfxTransaction, INSPECTION_HEADERS,
};
use crate::{
    ActivityKind, Diagnostic, Interpretation, StatementDate, StatementImporter, StatementInput,
};

use super::reference;

fn bank(account_id: &str, transactions: Vec<OfxTransaction>) -> OfxStatement {
    OfxStatement {
        kind: OfxAccountKind::Bank {
            bank_id: "021000021".into(),
            account_type: "CHECKING".into(),
        },
        account_id: account_id.into(),
        currency: Some("USD".into()),
        transactions,
    }
}

fn card(account_id: &str, transactions: Vec<OfxTransaction>) -> OfxStatement {
    OfxStatement {
        kind: OfxAccountKind::CreditCard,
        account_id: account_id.into(),
        currency: Some("usd".into()),
        transactions,
    }
}

fn trn(trn_type: &str, amount: &str, fitid: &str) -> OfxTransaction {
    OfxTransaction {
        trn_type: trn_type.into(),
        posted: "20260115".into(),
        amount: amount.into(),
        fitid: fitid.into(),
        ..OfxTransaction::default()
    }
}

fn interpret(statements: Vec<OfxStatement>) -> Interpretation {
    let document = OfxDocument { statements };
    OfxImporter.interpret(&StatementInput::Ofx(&document))
}

fn kinds(statement: OfxStatement) -> Vec<(ActivityKind, Option<String>, Option<String>)> {
    interpret(vec![statement])
        .rows
        .into_iter()
        .map(|row| (row.kind.expect("kind"), row.subtype, row.amount))
        .collect()
}

#[test]
fn bank_transactions_become_cash_activities_by_type_and_sign() {
    let rows = kinds(bank(
        "1001",
        vec![
            trn("CREDIT", "1500.00", "1"),
            trn("DEBIT", "-42.10", "2"),
            trn("INT", "0.37", "3"),
            trn("DIV", "1.20", "4"),
            trn("INT", "-3.00", "5"),
            trn("SRVCHG", "-5.00", "6"),
            trn("FEE", "5.00", "7"),
            trn("XFER", "-200", "8"),
            trn("XFER", "200", "9"),
            trn("CHECK", "-75.5", "10"),
            trn("POS", "-12.99", "11"),
            trn("DIRECTDEP", "2000", "12"),
            trn("OTHER", "0.00", "13"),
        ],
    ));
    use ActivityKind::*;
    let expected = [
        (Deposit, None, "1500.00"),
        (Withdrawal, None, "42.10"),
        (Interest, None, "0.37"),
        (Interest, None, "1.20"),
        (Fee, None, "3.00"),
        (Fee, None, "5.00"),
        (Credit, Some("REFUND"), "5.00"),
        (Withdrawal, None, "200"),
        (Deposit, None, "200"),
        (Withdrawal, None, "75.5"),
        (Withdrawal, None, "12.99"),
        (Deposit, None, "2000"),
        (Deposit, None, "0.00"),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (kind, subtype, amount)) in rows.into_iter().zip(expected) {
        assert_eq!(
            row,
            (kind, subtype.map(str::to_string), Some(amount.to_string()))
        );
    }
}

#[test]
fn card_transactions_use_the_card_import_types() {
    let rows = kinds(card(
        "4111111111111111",
        vec![
            trn("DEBIT", "-25.00", "1"),
            trn("PAYMENT", "500.00", "2"),
            trn("CREDIT", "19.99", "3"),
            trn("INT", "-11.02", "4"),
            trn("FEE", "-35", "5"),
            trn("CASH", "-100", "6"),
            trn("XFER", "300", "7"),
            trn("FEE", "35", "8"),
        ],
    ));
    use ActivityKind::*;
    let expected = [
        (Withdrawal, None, "25.00"),
        (TransferIn, None, "500.00"),
        // Issuers write payments as CREDIT; a refund looks the same.
        (TransferIn, None, "19.99"),
        (Interest, None, "11.02"),
        (Fee, None, "35"),
        (TransferOut, None, "100"),
        (TransferIn, None, "300"),
        (Credit, Some("REFUND"), "35"),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (kind, subtype, amount)) in rows.into_iter().zip(expected) {
        assert_eq!(
            row,
            (kind, subtype.map(str::to_string), Some(amount.to_string()))
        );
    }
}

#[test]
fn amounts_read_signs_commas_and_spaces() {
    let amounts = [
        "+12.50",
        "-12,50",
        " - 1,234.56 ",
        "1.234,56",
        "abc",
        "",
        "-0.00",
    ];
    let rows = interpret(vec![bank(
        "1",
        amounts.iter().map(|a| trn("OTHER", a, "x")).collect(),
    )])
    .rows;
    let read: Vec<(Option<ActivityKind>, Option<String>)> =
        rows.into_iter().map(|r| (r.kind, r.amount)).collect();
    use ActivityKind::*;
    assert_eq!(
        read,
        vec![
            (Some(Deposit), Some("12.50".into())),
            (Some(Withdrawal), Some("12.50".into())),
            (Some(Withdrawal), Some("1234.56".into())),
            (Some(Deposit), Some("1234.56".into())),
            (Some(Deposit), None),
            (Some(Deposit), None),
            (Some(Deposit), Some("0.00".into())),
        ]
    );
}

#[test]
fn posted_dates_are_the_day_the_file_writes() {
    let posted = [
        "20260115",
        "20260115120000",
        "20260115000000.000[0:GMT]",
        "20260115235959[-5:EST]",
        "2026-01-15",
        "",
    ];
    let rows = interpret(vec![bank(
        "1",
        posted
            .iter()
            .map(|p| OfxTransaction {
                posted: p.to_string(),
                ..trn("DEBIT", "-1", "x")
            })
            .collect(),
    )])
    .rows;
    let day = Some(StatementDate::Local(
        NaiveDate::from_ymd_opt(2026, 1, 15)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap(),
    ));
    let dates: Vec<_> = rows.iter().map(|r| r.date).collect();
    assert_eq!(dates, vec![day, day, day, day, None, None]);
    assert_eq!(rows[4].date_text, "2026-01-15");
}

#[test]
fn transaction_ids_are_scoped_by_institution_and_account() {
    let result = interpret(vec![
        bank(
            "1001",
            vec![trn("DEBIT", "-1", "T1"), trn("DEBIT", "-1", " ")],
        ),
        bank("1002", vec![trn("DEBIT", "-1", "T1")]),
        card("4111", vec![trn("DEBIT", "-1", "T1")]),
    ]);
    let ids: Vec<Option<String>> = result
        .rows
        .into_iter()
        .map(|r| r.source_record_id)
        .collect();
    assert_eq!(
        ids,
        vec![
            Some("ofx:bank:021000021:1001:T1".into()),
            // No id: core keys the row by its values.
            None,
            Some("ofx:bank:021000021:1002:T1".into()),
            Some("ofx:cc:4111:T1".into()),
        ]
    );
}

#[test]
fn the_same_fitid_at_another_bank_is_another_transaction() {
    let mut other_bank = bank("1001", vec![trn("DEBIT", "-1", "T1")]);
    other_bank.kind = OfxAccountKind::Bank {
        bank_id: "111000025".into(),
        account_type: "CHECKING".into(),
    };
    let result = interpret(vec![
        bank("1001", vec![trn("DEBIT", "-1", "T1")]),
        other_bank,
    ]);
    assert_ne!(
        result.rows[0].source_record_id,
        result.rows[1].source_record_id
    );
}

#[test]
fn corrections_are_returned_with_a_diagnostic_not_applied() {
    let correction = OfxTransaction {
        correct_fitid: Some("T1".into()),
        correct_action: Some("replace".into()),
        ..trn("DEBIT", "-12.00", "T2")
    };
    let result = interpret(vec![bank(
        "1001",
        vec![trn("DEBIT", "-10.00", "T1"), correction],
    )]);
    assert_eq!(result.rows.len(), 2);
    assert_eq!(result.rows[1].amount.as_deref(), Some("12.00"));
    assert_eq!(
        result.diagnostics,
        vec![Diagnostic::Correction {
            source_row: 1,
            action: "REPLACE".into(),
            corrected_id: "T1".into(),
        }]
    );
}

#[test]
fn rows_carry_account_currency_and_description() {
    let result = interpret(vec![
        bank(
            "1001",
            vec![
                OfxTransaction {
                    name: Some("ACME PAYROLL".into()),
                    memo: Some("Salary".into()),
                    ..trn("DIRECTDEP", "100", "1")
                },
                OfxTransaction {
                    name: Some("Coffee".into()),
                    memo: Some("coffee".into()),
                    currency: Some("eur".into()),
                    ..trn("POS", "-3", "2")
                },
                OfxTransaction {
                    memo: Some("Memo only".into()),
                    ..trn("POS", "-3", "3")
                },
            ],
        ),
        card("4111", vec![trn("DEBIT", "-1", "4")]),
    ]);
    let rows = &result.rows;
    assert_eq!(
        rows[0].description.as_deref(),
        Some("ACME PAYROLL - Salary")
    );
    assert_eq!(rows[1].description.as_deref(), Some("Coffee"));
    assert_eq!(rows[2].description.as_deref(), Some("Memo only"));
    assert_eq!(rows[0].currency.as_deref(), Some("USD"));
    assert_eq!(rows[1].currency.as_deref(), Some("EUR"));
    assert_eq!(rows[3].currency.as_deref(), Some("USD"));
    assert_eq!(rows[0].account.as_deref(), Some("1001"));
    assert_eq!(rows[3].account.as_deref(), Some("4111"));
    let source_rows: Vec<usize> = rows.iter().map(|r| r.source_row).collect();
    assert_eq!(source_rows, vec![0, 1, 2, 3]);
}

#[test]
fn statement_accounts_count_each_account_once_in_file_order() {
    let document = OfxDocument {
        statements: vec![
            bank("1001", vec![trn("DEBIT", "-1", "A")]),
            card(
                " 4111 ",
                vec![trn("DEBIT", "-2", "B"), trn("DEBIT", "-3", "C")],
            ),
            bank("   ", vec![trn("DEBIT", "-4", "D")]),
            bank("2002", Vec::new()),
            bank(
                "1001",
                vec![trn("CREDIT", "5", "E"), trn("CREDIT", "6", "F")],
            ),
        ],
    };
    assert_eq!(
        statement_accounts(&document),
        vec![("1001".to_string(), 3), ("4111".to_string(), 2)]
    );
}

#[test]
fn the_inspection_table_has_one_row_per_source_row() {
    let document = OfxDocument {
        statements: vec![
            bank(
                "1001",
                vec![trn("DEBIT", "-1", "A"), trn("CREDIT", "2", "B")],
            ),
            card("4111", vec![trn("DEBIT", "-3", "C")]),
        ],
    };
    let (headers, rows) = inspection_table(&document);
    assert_eq!(headers, INSPECTION_HEADERS.map(str::to_string).to_vec());
    let fitids: Vec<&str> = rows.iter().map(|r| r[7].as_str()).collect();
    assert_eq!(fitids, vec!["A", "B", "C"]);
    let interpreted = OfxImporter.interpret(&StatementInput::Ofx(&document));
    for row in interpreted.rows {
        assert_eq!(rows[row.source_row][0], row.account.unwrap());
    }
}

#[test]
fn importers_refuse_the_other_input() {
    let document = OfxDocument::default();
    let mapper = GenericMapper::new(GenericMapperConfig::default(), reference());
    assert_eq!(
        mapper
            .interpret(&StatementInput::Ofx(&document))
            .diagnostics,
        vec![Diagnostic::UnsupportedInput]
    );
    assert!(OfxImporter.detect(&StatementInput::Ofx(&document)));
    let table = crate::StatementTable {
        headers: &[],
        rows: &[],
    };
    assert!(!OfxImporter.detect(&StatementInput::Table(table)));
    assert_eq!(
        OfxImporter
            .interpret(&StatementInput::Table(table))
            .diagnostics,
        vec![Diagnostic::UnsupportedInput]
    );
}
