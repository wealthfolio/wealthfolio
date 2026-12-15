//! Fixtures in `fixtures/` use the export's real layouts with made-up values:
//! the current one with every action the public samples hold, the title and
//! total lines of 2014 and 2022, and January 2024's column order. Core's tests
//! read the same files through its CSV reader, with a byte order mark and in
//! Windows-1252.

use chrono::NaiveDate;

use super::{SchwabImporter, BANK, EQUITY_AWARDS, ID, POSITIONS, REALIZED_GAIN_LOSS};
use crate::builtin;
use crate::{
    ActivityKind, Diagnostic, Interpretation, SkipReason, StatementDate, StatementImporter,
    StatementInput, StatementRow, StatementTable,
};

const CURRENT: &str = include_str!("fixtures/history-current.csv");
const LAYOUT_2014: &str = include_str!("fixtures/history-2014.csv");
const LAYOUT_2022: &str = include_str!("fixtures/history-2022.csv");
const PRICE_FIRST: &str = include_str!("fixtures/history-2024-price-first.csv");
const OVERLAP_A: &str = include_str!("fixtures/history-overlap-a.csv");
const OVERLAP_B: &str = include_str!("fixtures/history-overlap-b.csv");
const EQUITY_AWARDS_FILE: &str = include_str!("fixtures/equity-awards.csv");
const BANK_FILE: &str = include_str!("fixtures/bank-checking.csv");
const POSITIONS_FILE: &str = include_str!("fixtures/positions.csv");
const LOT_DETAILS_FILE: &str = include_str!("fixtures/realized-lot-details.csv");
const HEADER: &str =
    r#""Date","Action","Symbol","Description","Quantity","Price","Fees & Comm","Amount""#;
const WEALTHSIMPLE: &str = include_str!("../wealthsimple/fixtures/activities-january.csv");

/// The file's non-blank records: quoted cells, no quote inside a cell.
fn records(csv: &str) -> Vec<Vec<String>> {
    csv.lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut cells = Vec::new();
            let mut cell = String::new();
            let mut quoted = false;
            for c in line.chars() {
                match c {
                    '"' => quoted = !quoted,
                    ',' if !quoted => cells.push(std::mem::take(&mut cell)),
                    c => cell.push(c),
                }
            }
            cells.push(cell);
            cells
        })
        // The reader drops blank records, such as an empty export's `""`.
        .filter(|cells| cells.iter().any(|cell| !cell.trim().is_empty()))
        .collect()
}

/// The table the reader makes: title lines dropped, then the header.
fn table(csv: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let records = records(csv);
    let skip = builtin::title_rows(&records);
    let mut records = records.into_iter().skip(skip);
    let headers = records.next().expect("header line");
    (headers, records.collect())
}

fn with_table<T>(csv: &str, run: impl FnOnce(&StatementInput<'_>) -> T) -> T {
    let (headers, rows) = table(csv);
    run(&StatementInput::Table(StatementTable {
        headers: &headers,
        rows: &rows,
    }))
}

fn interpret(csv: &str) -> Interpretation {
    with_table(csv, |input| SchwabImporter.interpret(input))
}

fn local(y: i32, m: u32, d: u32) -> Option<StatementDate> {
    NaiveDate::from_ymd_opt(y, m, d)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(StatementDate::Local)
}

fn text(value: &str) -> Option<String> {
    Some(value.to_string())
}

/// The row whose Action and Description cells are these.
fn row<'a>(
    result: &'a Interpretation,
    csv: &str,
    action: &str,
    description: &str,
) -> &'a StatementRow {
    let (headers, rows) = table(csv);
    let action_at = headers.iter().position(|h| h == "Action").expect("Action");
    let description_at = headers
        .iter()
        .position(|h| h == "Description")
        .expect("Description");
    let index = rows
        .iter()
        .position(|cells| cells[action_at] == action && cells[description_at] == description)
        .unwrap_or_else(|| panic!("no {action} row for {description}"));
    result
        .rows
        .iter()
        .find(|row| row.source_row == index)
        .expect("row interpreted")
}

#[test]
fn detects_every_layout_by_its_columns() {
    for fixture in [
        CURRENT,
        LAYOUT_2014,
        LAYOUT_2022,
        PRICE_FIRST,
        OVERLAP_A,
        OVERLAP_B,
    ] {
        assert_eq!(with_table(fixture, builtin::detect), vec![ID]);
    }
    // Header case and surrounding spaces don't matter.
    let upper = CURRENT.replacen("\"Fees & Comm\"", "\" FEES & COMM \"", 1);
    assert_eq!(with_table(&upper, builtin::detect), vec![ID]);
    // A missing column: not this export.
    let without_amount = CURRENT.replacen("\"Amount\"", "\"Total\"", 1);
    assert!(with_table(&without_amount, builtin::detect).is_empty());
    // Each importer keeps to its own export.
    assert_eq!(
        with_table(WEALTHSIMPLE, builtin::detect),
        vec!["wealthsimple"]
    );
}

#[test]
fn leaves_an_ofx_statement_alone() {
    let document = crate::ofx::OfxDocument::default();
    let input = StatementInput::Ofx(&document);
    let importer = SchwabImporter;

    assert!(!importer.detect(&input));
    assert_eq!(importer.unsupported(&input), None);
    assert_eq!(
        importer.interpret(&input),
        Interpretation {
            rows: Vec::new(),
            diagnostics: vec![Diagnostic::UnsupportedInput],
        }
    );
}

#[test]
fn names_the_title_line_above_the_header() {
    assert_eq!(builtin::title_rows(&records(LAYOUT_2014)), 1);
    assert_eq!(builtin::title_rows(&records(LAYOUT_2022)), 1);
    assert_eq!(builtin::title_rows(&records(CURRENT)), 0);
    // A title above another header isn't this export's.
    assert_eq!(builtin::title_rows(&records(POSITIONS_FILE)), 0);
    assert_eq!(builtin::title_rows(&records(LOT_DETAILS_FILE)), 0);
    // Nor is a header of the export's columns under any other first line.
    let other = format!("\"Account summary\"\n{CURRENT}");
    assert_eq!(builtin::title_rows(&records(&other)), 0);
}

#[test]
fn names_schwabs_other_exports_and_reads_none_of_them() {
    for (file, kind) in [
        (EQUITY_AWARDS_FILE, EQUITY_AWARDS),
        (BANK_FILE, BANK),
        (POSITIONS_FILE, POSITIONS),
        (LOT_DETAILS_FILE, REALIZED_GAIN_LOSS),
    ] {
        assert_eq!(with_table(file, builtin::unsupported), Some((ID, kind)));
        assert!(with_table(file, builtin::detect).is_empty());
    }
    for file in [CURRENT, LAYOUT_2014, WEALTHSIMPLE] {
        assert_eq!(with_table(file, builtin::unsupported), None);
    }
}

#[test]
fn an_unrecognized_table_reads_nothing() {
    let result = interpret(EQUITY_AWARDS_FILE);
    assert!(result.rows.is_empty());
    assert_eq!(result.diagnostics, vec![Diagnostic::UnsupportedInput]);
}

/// Every action of the current layout: its kind and subtype, or review
/// (`None`) with the action as written.
#[test]
fn reads_every_action() {
    use ActivityKind::*;
    let expected: &[(&str, Option<ActivityKind>, Option<&str>)] = &[
        ("Buy", Some(Buy), None),
        ("Sell", Some(Sell), None),
        ("Sell Short", Some(Sell), Some("POSITION_OPEN")),
        ("Buy to Cover", Some(Buy), Some("POSITION_CLOSE")),
        ("Buy to Open", Some(Buy), Some("POSITION_OPEN")),
        ("Sell to Close", Some(Sell), Some("POSITION_CLOSE")),
        ("Sell to Open", Some(Sell), Some("POSITION_OPEN")),
        ("Buy to Close", Some(Buy), Some("POSITION_CLOSE")),
        ("Expired", Some(Adjustment), Some("OPTION_EXPIRY")),
        ("Assigned", Some(Adjustment), Some("OPTION_EXPIRY")),
        ("Exercised", Some(Adjustment), Some("OPTION_EXPIRY")),
        (
            "Exchange or Exercise",
            Some(Adjustment),
            Some("OPTION_EXPIRY"),
        ),
        ("Options Frwd Split", None, None),
        ("Stock Split", Some(Split), None),
        ("Reverse Split", None, None),
        ("Stock Merger", None, None),
        ("Name Change", None, None),
        ("Cash Merger", None, None),
        ("Cash Merger Adj", None, None),
        ("Conversion", None, None),
        ("Spin-off", None, None),
        ("Cash In Lieu", None, None),
        ("Stock Div Dist", None, None),
        ("Full Redemption Adj", None, None),
        ("Full Redemption", None, None),
        ("Bond Interest", Some(Interest), None),
        ("Journaled Shares", None, None),  // by sign, below
        ("Journal", None, None),           // by sign, below
        ("Security Transfer", None, None), // by sign, below
        ("Stock Plan Activity", Some(TransferIn), None),
        ("Received", None, None),
        ("Cancel Buy", None, None),
        ("Cancel Sell", None, None),
        ("MoneyLink Transfer", Some(Deposit), None),
        ("MoneyLink Deposit", Some(Deposit), None),
        ("MoneyLink Adj", Some(Withdrawal), None),
        ("MoneyLink Withdrawal", Some(Withdrawal), None),
        ("Funds Disbursed", Some(Withdrawal), None),
        ("Futures MM Sweep", None, None), // by sign, below
        ("Wire Sent", Some(Withdrawal), None),
        ("Wire Fee", Some(Fee), None),
        ("Misc Cash Entry", Some(Credit), None),
        ("Wire Funds", Some(Withdrawal), None),
        ("Wire Received", Some(Deposit), None),
        ("Wire Funds Received", Some(Deposit), None),
        ("Wire Transfer", Some(Deposit), None),
        ("Wire Funds Adj", Some(Withdrawal), None),
        ("Bank Transfer", Some(TransferOut), None),
        ("Internal Transfer", Some(TransferIn), None),
        ("Funds Received", Some(Deposit), None),
        ("Funds Paid", Some(Withdrawal), None),
        ("Returned Check", Some(Withdrawal), None),
        ("Auto S1 Debit", Some(Withdrawal), None),
        ("Auto S1 Credit", Some(Deposit), None),
        ("Auto S1 Fee", Some(Fee), None),
        ("Visa Purchase", Some(Withdrawal), None),
        ("Margin Interest", Some(Fee), None),
        ("Service Fee", None, None), // by sign, below
        ("Advisor Fee", Some(Fee), None),
        ("ADR Mgmt Fee", Some(Fee), None),
        ("Misc Credits", Some(Credit), None),
        ("Adjustment", None, None),
        ("Promotional Award", Some(Credit), Some("BONUS")),
        ("Reinvest Shares", Some(Buy), None),
        ("Reinvest Dividend", Some(Dividend), None),
        ("Qualified Dividend", Some(Dividend), None),
        ("NRA Withholding", Some(Tax), None),
        ("NRA Tax Adj", None, None), // by sign, below
        ("Cash Dividend", Some(Dividend), None),
        ("Dividend", Some(Dividend), None),
        ("Non-Qualified Div", Some(Dividend), None),
        ("Special Dividend", Some(Dividend), None),
        ("Special Qual Div", Some(Dividend), None),
        ("Special Non Qual Div", Some(Dividend), None),
        ("Qual Div Reinvest", Some(Dividend), None),
        ("Qual Div Reinvest Adj", None, None),
        ("Reinvestment Adj", None, None),
        ("Long Term Cap Gain", Some(Dividend), None),
        ("Short Term Cap Gain", Some(Dividend), None),
        ("Long Term Cap Gain Reinvest", Some(Dividend), None),
        ("Short Term Cap Gain Reinvest", Some(Dividend), None),
        ("Div Adjustment", None, None), // by sign, below
        (
            "Return Of Capital",
            Some(Dividend),
            Some("RETURN_OF_CAPITAL"),
        ),
        ("Schwab Sub Inc Cr", None, None),
        ("Credit Interest", Some(Interest), None),
        ("Bank Interest", Some(Interest), None),
        ("Interest Adj", None, None), // by sign, below
        ("Pr Yr Cash Div", Some(Dividend), None),
        ("Pr Yr Special Div", Some(Dividend), None),
        ("Pr Yr Non-Qual Div", Some(Dividend), None),
        ("Pr Yr Non Qual Div", Some(Dividend), None),
        ("Pr Yr Div Reinvest", Some(Dividend), None),
        ("Pr Yr NRA Tax", Some(Tax), None),
        ("NRA Withhold", Some(Tax), None),
        ("Foreign Tax Paid", Some(Tax), None),
        ("Foreign Tax Reclaim", Some(Credit), Some("REFUND")),
        ("IRS Withhold Adj", Some(Credit), Some("REFUND")),
        ("Frobnicate", None, None),
    ];
    let by_sign = [
        "Journaled Shares",
        "Journal",
        "Security Transfer",
        "Futures MM Sweep",
        "Service Fee",
        "NRA Tax Adj",
        "Div Adjustment",
        "Interest Adj",
    ];

    let result = interpret(CURRENT);
    let (headers, rows) = table(CURRENT);
    let action_at = headers.iter().position(|h| h == "Action").expect("Action");
    assert_eq!(result.rows.len(), rows.len(), "every row is returned");
    // The trades the file cancels wait in review with their cancellations.
    let date_at = headers.iter().position(|h| h == "Date").expect("Date");
    let cancelled = |row: &StatementRow| {
        let cells = &rows[row.source_row];
        matches!(
            (cells[date_at].as_str(), cells[action_at].as_str()),
            ("07/10/2026", "Buy") | ("07/08/2026", "Sell")
        )
    };
    let mut seen = std::collections::BTreeSet::new();
    for statement_row in &result.rows {
        let action = rows[statement_row.source_row][action_at].as_str();
        seen.insert(action);
        if cancelled(statement_row) {
            continue;
        }
        let (_, kind, subtype) = expected
            .iter()
            .find(|(name, _, _)| *name == action)
            .unwrap_or_else(|| panic!("no expectation for {action}"));
        if by_sign.contains(&action) {
            continue;
        }
        assert_eq!(&statement_row.kind, kind, "{action}");
        assert_eq!(statement_row.subtype.as_deref(), *subtype, "{action}");
        // A row with no kind is reported with its action as written.
        let reported = result.diagnostics.contains(&Diagnostic::UnknownType {
            source_row: statement_row.source_row,
            raw: action.to_string(),
        });
        assert_eq!(reported, kind.is_none(), "{action}");
    }
    let listed: std::collections::BTreeSet<&str> =
        expected.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(seen, listed, "the fixture holds every listed action");
}

#[test]
fn reads_direction_from_the_sign() {
    let result = interpret(CURRENT);
    let kind =
        |action: &str, description: &str| row(&result, CURRENT, action, description).kind.clone();
    use ActivityKind::*;
    // Shares by their quantity, cash by its amount.
    assert_eq!(kind("Journaled Shares", "EXAMPLE INC"), Some(TransferIn));
    assert_eq!(kind("Journaled Shares", "SAMPLE CORP"), Some(TransferOut));
    assert_eq!(kind("Journal", "JOURNAL FROM ...789"), Some(TransferIn));
    assert_eq!(kind("Journal", "SAMPLE MONEY FUND"), Some(TransferIn));
    assert_eq!(kind("Security Transfer", "TOA ACAT 0456"), Some(TransferIn));
    assert_eq!(
        kind("Security Transfer", "SAMPLE INDEX FUND"),
        Some(TransferIn)
    );
    assert_eq!(
        kind("Futures MM Sweep", "Sweep to Futures"),
        Some(TransferOut)
    );
    assert_eq!(
        kind("Futures MM Sweep", "Sweep from Futures"),
        Some(TransferIn)
    );
    // A charge, or a charge given back.
    assert_eq!(kind("Service Fee", "ACCOUNT SERVICE FEE"), Some(Fee));
    assert_eq!(kind("Service Fee", "SERVICE FEE REVERSAL"), Some(Credit));
    assert_eq!(
        row(&result, CURRENT, "Service Fee", "SERVICE FEE REVERSAL")
            .subtype
            .as_deref(),
        Some("REFUND")
    );
    // Tax withheld, or withheld tax given back.
    assert_eq!(kind("NRA Tax Adj", "SAMPLE CORP"), Some(Credit));
    assert_eq!(kind("NRA Tax Adj", "SCHWAB1 INT 03/31-04/29"), Some(Tax));
    // More income, or income taken back, which stays in review.
    assert_eq!(kind("Div Adjustment", "SAMPLE CORP"), Some(Dividend));
    assert_eq!(kind("Div Adjustment", "EXAMPLE INC"), None);
    let interest = |amount: &str| {
        result
            .rows
            .iter()
            .find(|row| {
                row.description.as_deref() == Some("BANK INT ADJ")
                    && row.amount.as_deref() == Some(amount)
            })
            .and_then(|row| row.kind.clone())
    };
    assert_eq!(interest("0.03"), Some(Interest));
    assert_eq!(interest("0.01"), None);
}

#[test]
fn marks_transfers_from_another_firm_or_a_plan_external() {
    let result = interpret(CURRENT);
    let external =
        |action: &str, description: &str| row(&result, CURRENT, action, description).is_external;
    assert_eq!(external("Security Transfer", "TOA ACAT 0456"), Some(true));
    assert_eq!(
        external("Security Transfer", "SAMPLE INDEX FUND"),
        Some(true)
    );
    assert_eq!(
        external("Stock Plan Activity", "EMPLOYERCO INC"),
        Some(true)
    );
    // Between Schwab accounts, the user's own: the file doesn't say whose, so
    // nothing is stated and core keeps them within the user's accounts.
    assert_eq!(external("Journal", "JOURNAL FROM ...789"), None);
    assert_eq!(external("Journaled Shares", "EXAMPLE INC"), None);
    assert_eq!(external("Futures MM Sweep", "Sweep to Futures"), None);
    assert_eq!(
        external("Bank Transfer", "JOURNAL FUNDS TO INVESTOR CHECKING"),
        None
    );
}

#[test]
fn reads_a_trade_row() {
    let result = interpret(CURRENT);
    let sale = row(&result, CURRENT, "Sell", "SAMPLE CORP");
    assert_eq!(
        sale,
        &StatementRow {
            source_row: sale.source_row,
            date_text: "11/25/2026".to_string(),
            date: local(2026, 11, 25),
            kind: Some(ActivityKind::Sell),
            symbol: text("SMPL"),
            name: text("SAMPLE CORP"),
            quantity: text("10"),
            unit_price: text("41.00"),
            amount: text("409.97"),
            fee: text("0.03"),
            currency: text("USD"),
            description: text("SAMPLE CORP"),
            ..StatementRow::default()
        }
    );
    // Thousands separators and a negative amount.
    let buy = row(&result, CURRENT, "Buy", "US TREASURY BILL 12/01/26");
    assert_eq!(buy.quantity.as_deref(), Some("5000"));
    assert_eq!(buy.amount.as_deref(), Some("4940.00"));
}

#[test]
fn reads_cash_rows_without_a_security() {
    let result = interpret(CURRENT);
    let deposit = row(
        &result,
        CURRENT,
        "MoneyLink Transfer",
        "Tfr SAMPLE BANK, ACCOUNT HOLDER",
    );
    assert_eq!(deposit.kind, Some(ActivityKind::Deposit));
    assert_eq!(deposit.symbol, None);
    assert_eq!(deposit.name, None);
    assert_eq!(deposit.amount.as_deref(), Some("3000.00"));
    assert_eq!(
        deposit.description.as_deref(),
        Some("Tfr SAMPLE BANK, ACCOUNT HOLDER")
    );
    assert!(result
        .rows
        .iter()
        .all(|row| row.currency.as_deref() == Some("USD")));
    assert!(result.rows.iter().all(|row| row.account.is_none()));
}

#[test]
fn dates_a_row_on_the_day_schwab_posted_it() {
    let result = interpret(CURRENT);
    let interest = row(
        &result,
        CURRENT,
        "Bank Interest",
        "BANK INT 031626-041526 SCHWAB BANK",
    );
    assert_eq!(interest.date_text, "04/17/2026 as of 04/15/2026");
    assert_eq!(interest.date, local(2026, 4, 17));
    // A date no format reads stays as written, for review.
    let broken = CURRENT.replacen("\"11/25/2026\"", "\"25.11.2026\"", 1);
    let result = interpret(&broken);
    let sale = row(&result, &broken, "Sell", "SAMPLE CORP");
    assert_eq!((sale.date_text.as_str(), sale.date), ("25.11.2026", None));
}

#[test]
fn states_both_option_notations_as_one_occ_symbol() {
    let result = interpret(CURRENT);
    let open = row(
        &result,
        CURRENT,
        "Buy to Open",
        "CALL SAMPLE CORP $45 EXP 12/18/26",
    );
    assert_eq!(open.symbol.as_deref(), Some("SMPL261218C00045000"));
    assert_eq!(open.instrument_type.as_deref(), Some("OPTION"));
    assert_eq!(
        open.name.as_deref(),
        Some("CALL SAMPLE CORP $45 EXP 12/18/26")
    );
    assert_eq!(
        (
            open.quantity.as_deref(),
            open.unit_price.as_deref(),
            open.fee.as_deref()
        ),
        (Some("2"), Some("1.10"), Some("1.32"))
    );
    let padded = row(
        &result,
        CURRENT,
        "Sell to Open",
        "PUT EXAMPLE INC $12.5 EXP 12/18/26",
    );
    assert_eq!(padded.symbol.as_deref(), Some("EXMP261218P00012500"));
    assert_eq!(padded.instrument_type.as_deref(), Some("OPTION"));
    // A debit in parentheses.
    let close = row(
        &result,
        CURRENT,
        "Buy to Close",
        "PUT EXAMPLE INC $12.5 EXP 12/18/26",
    );
    assert_eq!(close.amount.as_deref(), Some("20.66"));
}

#[test]
fn closes_expired_and_assigned_contracts() {
    let result = interpret(CURRENT);
    let expired = row(
        &result,
        CURRENT,
        "Expired",
        "CALL SAMPLE CORP $50 EXP 11/13/26",
    );
    assert_eq!(expired.symbol.as_deref(), Some("SMPL261113C00050000"));
    assert_eq!(expired.quantity.as_deref(), Some("1"));
    assert_eq!(
        (expired.amount.as_deref(), expired.unit_price.as_deref()),
        (None, None)
    );
    // An assigned contract leaves with no cash, as an expired one does. Its
    // shares come on their own row, which imports as a trade.
    let assigned = row(
        &result,
        CURRENT,
        "Assigned",
        "PUT EXAMPLE INC $14 EXP 11/13/26",
    );
    assert_eq!(
        (assigned.kind.clone(), assigned.subtype.as_deref()),
        (Some(ActivityKind::Adjustment), Some("OPTION_EXPIRY"))
    );
    assert_eq!(assigned.symbol.as_deref(), Some("EXMP261113P00014000"));
    assert_eq!(assigned.quantity.as_deref(), Some("1"));
    assert_eq!(assigned.amount, None);
    let shares = row(&result, CURRENT, "Buy", "EXAMPLE INC");
    assert_eq!(shares.kind, Some(ActivityKind::Buy));
    assert_eq!(shares.date, local(2026, 11, 16));
    // An adjusted contract's root carries a digit: it doesn't cover 100
    // shares, so even a trade in it stays in review.
    let adjusted = CURRENT.replace("SMPL 12/18/2026 45.00 C", "SMPL1 12/18/2026 45.00 C");
    let result = interpret(&adjusted);
    let open = row(
        &result,
        &adjusted,
        "Buy to Open",
        "CALL SAMPLE CORP $45 EXP 12/18/26",
    );
    assert_eq!(open.kind, None);
    assert_eq!(open.symbol.as_deref(), Some("SMPL1261218C00045000"));
}

/// A contract row closes the contract only when it moves no cash and states
/// its units. Cash or a fee would settle the contract itself (an index
/// option, say), which the adjustment doesn't book; a row without units
/// closes nothing. Such a row waits in review with its action.
#[test]
fn a_contract_row_with_cash_or_no_units_stays_in_review() {
    const EXERCISED: &str = "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"-1\",\"\",\"\",\"\"";
    const EXPIRED: &str = "\"CALL SAMPLE CORP $50 EXP 11/13/26\",\"-1\",\"\",\"\",\"\"";
    let cases = [
        // (action, row as written, row as changed, closes the contract)
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"-1\",\"\",\"\",\"$500.00\"",
            false,
        ),
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"-1\",\"\",\"$0.65\",\"\"",
            false,
        ),
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"-1\",\"\",\"\",\"n/a\"",
            false,
        ),
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"\",\"\",\"\",\"\"",
            false,
        ),
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"0\",\"\",\"\",\"\"",
            false,
        ),
        (
            "Exercised",
            EXERCISED,
            "\"CALL SAMPLE CORP $35 EXP 12/18/26\",\"-1\",\"\",\"\",\"$0.00\"",
            true,
        ),
        (
            "Expired",
            EXPIRED,
            "\"CALL SAMPLE CORP $50 EXP 11/13/26\",\"-1\",\"\",\"$0.65\",\"\"",
            false,
        ),
        (
            "Expired",
            EXPIRED,
            "\"CALL SAMPLE CORP $50 EXP 11/13/26\",\"\",\"\",\"\",\"\"",
            false,
        ),
    ];
    for (action, written, changed, closes) in cases {
        let file = CURRENT.replace(written, changed);
        assert_ne!(file, CURRENT, "{changed}");
        let description = changed
            .split("\",\"")
            .next()
            .expect("description")
            .trim_start_matches('"');
        let result = interpret(&file);
        let contract = row(&result, &file, action, description);
        if closes {
            assert_eq!(
                (contract.kind.clone(), contract.subtype.as_deref()),
                (Some(ActivityKind::Adjustment), Some("OPTION_EXPIRY")),
                "{changed}"
            );
        } else {
            assert_eq!(contract.kind, None, "{changed}");
            assert!(
                result.diagnostics.contains(&Diagnostic::UnknownType {
                    source_row: contract.source_row,
                    raw: action.to_string(),
                }),
                "{changed}"
            );
        }
    }
}

#[test]
fn an_expiry_that_names_no_contract_stays_in_review() {
    let plain = CURRENT.replace(
        "\"Expired\",\"SMPL 11/13/2026 50.00 C\"",
        "\"Expired\",\"SMPL\"",
    );
    let result = interpret(&plain);
    let expired = row(
        &result,
        &plain,
        "Expired",
        "CALL SAMPLE CORP $50 EXP 11/13/26",
    );
    assert_eq!(expired.kind, None);
}

#[test]
fn prices_a_bond_per_dollar_of_face_value() {
    let result = interpret(CURRENT);
    let bill = row(&result, CURRENT, "Buy", "US TREASURY BILL 12/01/26");
    assert_eq!(bill.symbol.as_deref(), Some("912797QQ3"));
    assert_eq!(bill.instrument_type.as_deref(), Some("BOND"));
    // 5,000 face at $98.80 per $100 is $4,940.
    assert_eq!(bill.unit_price.as_deref(), Some("0.988"));
    let coupon = row(&result, CURRENT, "Bond Interest", "SAMPLE CO 5% 08/15/31");
    assert_eq!(coupon.instrument_type.as_deref(), Some("BOND"));
    // A price the amount already matches per unit stays as written.
    let per_unit = CURRENT.replace(
        "\"$98.80\",\"\",\"-$4,940.00\"",
        "\"$0.988\",\"\",\"-$4,940.00\"",
    );
    let result = interpret(&per_unit);
    let bill = row(&result, &per_unit, "Buy", "US TREASURY BILL 12/01/26");
    assert_eq!(bill.unit_price.as_deref(), Some("0.988"));
    // Priced per unit, a CUSIP could be a stock: the type is left to review.
    assert_eq!(bill.instrument_type, None);

    // Neither unit gives the amount, as with accrued interest: no price.
    let accrued = CURRENT.replace(
        "\"$98.80\",\"\",\"-$4,940.00\"",
        "\"$98.80\",\"\",\"-$5,040.00\"",
    );
    let result = interpret(&accrued);
    let bill = row(&result, &accrued, "Buy", "US TREASURY BILL 12/01/26");
    assert_eq!(bill.kind, Some(ActivityKind::Buy));
    assert_eq!(bill.unit_price, None);
}

#[test]
fn a_cusip_alone_does_not_make_a_bond() {
    // A stock without a ticker, named by its CUSIP, moved in from elsewhere.
    let csv = [
        HEADER,
        r#""03/05/2026","Security Transfer","000000AA7","TINYCO INC","50","","","""#,
    ]
    .join("\n");
    let result = interpret(&csv);
    assert_eq!(result.rows[0].kind, Some(ActivityKind::TransferIn));
    assert_eq!(result.rows[0].symbol.as_deref(), Some("000000AA7"));
    assert_eq!(result.rows[0].instrument_type, None);
}

#[test]
fn a_split_states_shares_added_and_waits_for_its_ratio() {
    let result = interpret(CURRENT);
    let split = row(&result, CURRENT, "Stock Split", "SAMPLE CORP");
    assert_eq!(split.kind, Some(ActivityKind::Split));
    assert_eq!(split.quantity.as_deref(), Some("30"));
    // No ratio: review asks for it.
    assert_eq!(split.amount, None);
    assert_eq!(split.date, local(2026, 10, 26));
    // A consolidation written as a negative split stays in review.
    let negative = CURRENT.replace(
        "\"Stock Split\",\"SMPL\",\"SAMPLE CORP\",\"30\"",
        "\"Stock Split\",\"SMPL\",\"SAMPLE CORP\",\"-30\"",
    );
    let result = interpret(&negative);
    assert_eq!(
        row(&result, &negative, "Stock Split", "SAMPLE CORP").kind,
        None
    );
}

#[test]
fn reads_the_2014_layout() {
    let result = interpret(LAYOUT_2014);
    // The action padded to 20 characters, the trailing comma's empty column,
    // and the total line skipped with its reason.
    assert_eq!(result.rows.len(), 3);
    assert_eq!(result.rows[0].kind, Some(ActivityKind::Buy));
    assert_eq!(result.rows[0].fee.as_deref(), Some("8.95"));
    assert_eq!(result.rows[0].date, local(2014, 12, 18));
    assert_eq!(result.rows[1].kind, Some(ActivityKind::Interest));
    assert_eq!(result.rows[1].date, local(2014, 12, 16));
    assert_eq!(result.rows[2].kind, Some(ActivityKind::Dividend));
    assert_eq!(
        result.diagnostics,
        vec![Diagnostic::Skipped {
            source_row: 3,
            reason: SkipReason::SummaryRow
        }]
    );
}

#[test]
fn reads_the_2022_layout() {
    let result = interpret(LAYOUT_2022);
    let kinds: Vec<_> = result.rows.iter().map(|row| row.kind.clone()).collect();
    assert_eq!(
        kinds,
        vec![
            Some(ActivityKind::Buy),
            Some(ActivityKind::Dividend),
            Some(ActivityKind::Interest)
        ]
    );
    assert_eq!(result.rows[0].amount.as_deref(), Some("1500.00"));
    assert_eq!(
        result.diagnostics,
        vec![Diagnostic::Skipped {
            source_row: 3,
            reason: SkipReason::SummaryRow
        }]
    );
}

#[test]
fn reads_columns_by_name_when_price_comes_first() {
    let result = interpret(PRICE_FIRST);
    let buy = &result.rows[0];
    assert_eq!(
        (
            buy.quantity.as_deref(),
            buy.unit_price.as_deref(),
            buy.amount.as_deref()
        ),
        (Some("5"), Some("22.40"), Some("112.00"))
    );
    let sale = &result.rows[1];
    assert_eq!(
        (
            sale.quantity.as_deref(),
            sale.unit_price.as_deref(),
            sale.fee.as_deref()
        ),
        (Some("3"), Some("31.10"), Some("0.02"))
    );
    assert!(result.diagnostics.is_empty());
}

#[test]
fn reports_an_unknown_action_with_the_row() {
    let result = interpret(CURRENT);
    let unknown = row(&result, CURRENT, "Frobnicate", "SOMETHING NEW");
    assert_eq!(unknown.kind, None);
    assert_eq!(unknown.amount.as_deref(), Some("1.00"));
    assert!(result.diagnostics.contains(&Diagnostic::UnknownType {
        source_row: unknown.source_row,
        raw: "Frobnicate".to_string(),
    }));
}

#[test]
fn holds_a_cancelled_trade_in_review_with_its_cancellation() {
    let result = interpret(CURRENT);
    // Neither the cancellation nor the trade it reverses imports on its
    // own: both wait in review, with the action as written.
    let cancel = row(&result, CURRENT, "Cancel Buy", "SAMPLE CORP");
    assert_eq!(cancel.kind, None);
    assert_eq!(cancel.date, local(2026, 7, 13));
    assert_eq!(
        (
            cancel.quantity.as_deref(),
            cancel.unit_price.as_deref(),
            cancel.amount.as_deref()
        ),
        (Some("4"), Some("39.00"), Some("156.00"))
    );
    // Each waits under its cancellation's action, which review shows.
    for (date, raw) in [
        (local(2026, 7, 10), "Cancel Buy"),
        (local(2026, 7, 8), "Cancel Sell"),
    ] {
        let cancelled = result
            .rows
            .iter()
            .find(|row| row.date == date && row.description.is_some())
            .expect("the cancelled trade");
        assert_eq!(cancelled.kind, None, "{raw}");
        assert!(result.diagnostics.contains(&Diagnostic::UnknownType {
            source_row: cancelled.source_row,
            raw: raw.to_string(),
        }));
    }
}

#[test]
fn a_cancellation_holds_one_matching_trade_and_no_other() {
    let csv = [
        HEADER,
        r#""03/05/2026","Cancel Buy","SMPL","SAMPLE CORP","5","$20.00","","$100.00""#,
        r#""03/03/2026","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
        r#""03/02/2026","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
        r#""03/02/2026","Buy","SMPL","SAMPLE CORP","6","$20.00","","-$120.00""#,
        r#""03/02/2026","Buy","EXMP","EXAMPLE INC","5","$20.00","","-$100.00""#,
    ]
    .join("\n");
    let kinds: Vec<_> = interpret(&csv)
        .rows
        .into_iter()
        .map(|row| row.kind)
        .collect();
    use ActivityKind::Buy;
    // The nearest identical buy waits; the earlier one, another quantity and
    // another security import.
    assert_eq!(kinds, [None, None, Some(Buy), Some(Buy), Some(Buy)]);

    // A later identical buy isn't the one cancelled, however near; nor does
    // $20 differ from $20.00.
    let later = [
        HEADER,
        r#""10/04/2026","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
        r#""10/03/2026","Cancel Buy","SMPL","SAMPLE CORP","5","$20","","$100""#,
        r#""10/01/2026","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
    ]
    .join("\n");
    let kinds: Vec<_> = interpret(&later)
        .rows
        .into_iter()
        .map(|row| row.kind)
        .collect();
    assert_eq!(kinds, [Some(Buy), None, None]);

    // A cancellation that repeats no trade in the file holds nothing else.
    let alone = [
        HEADER,
        r#""03/05/2026","Cancel Sell","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
        r#""03/03/2026","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
    ]
    .join("\n");
    let kinds: Vec<_> = interpret(&alone)
        .rows
        .into_iter()
        .map(|row| row.kind)
        .collect();
    assert_eq!(kinds, [None, Some(Buy)]);
}

#[test]
fn a_cancelled_bond_trade_waits_with_its_cancellation() {
    // The trade's price is converted per $1 of face; the cancellation's isn't.
    let csv = [
        HEADER,
        r#""09/03/2026","Cancel Buy","912797QQ3","US TREASURY BILL 12/01/26","5,000","$98.80","","$4,940.00""#,
        r#""09/01/2026","Buy","912797QQ3","US TREASURY BILL 12/01/26","5,000","$98.80","","-$4,940.00""#,
    ]
    .join("\n");
    let kinds: Vec<_> = interpret(&csv)
        .rows
        .into_iter()
        .map(|row| row.kind)
        .collect();
    assert_eq!(kinds, [None, None]);
}

#[test]
fn negative_income_waits_in_review() {
    let csv = [
        HEADER,
        r#""03/05/2026","Cash Dividend","SMPL","SAMPLE CORP","","","","-$4.00""#,
        r#""03/05/2026","Bank Interest","","BANK INT REVERSAL","","","","-$0.10""#,
        r#""03/04/2026","Cash Dividend","SMPL","SAMPLE CORP","","","","$4.00""#,
    ]
    .join("\n");
    let kinds: Vec<_> = interpret(&csv)
        .rows
        .into_iter()
        .map(|row| row.kind)
        .collect();
    assert_eq!(kinds, [None, None, Some(ActivityKind::Dividend)]);
}

#[test]
fn a_split_never_takes_its_cash_column_as_the_ratio() {
    let csv = [
        HEADER,
        r#""03/05/2026","Stock Split","SMPL","SAMPLE CORP","30","","","$12.50""#,
    ]
    .join("\n");
    let result = interpret(&csv);
    assert_eq!(result.rows[0].kind, Some(ActivityKind::Split));
    assert_eq!(result.rows[0].amount, None);
}

#[test]
fn reads_a_workbook_date_cell() {
    // The reader writes a typed date cell as YYYY-MM-DD.
    let csv = [
        HEADER,
        r#""2026-04-01","Buy","SMPL","SAMPLE CORP","5","$20.00","","-$100.00""#,
    ]
    .join("\n");
    assert_eq!(interpret(&csv).rows[0].date, local(2026, 4, 1));
    // A date cell stored as ISO text keeps its time.
    let iso = csv.replace("2026-04-01", "2026-04-01T00:00:00");
    assert_eq!(interpret(&iso).rows[0].date, local(2026, 4, 1));
}

#[test]
fn a_lot_report_from_elsewhere_is_not_named_as_schwabs() {
    let report =
        "Symbol,Name,Closed Date,Opened Date,Quantity\nAAA,AAA CORP,01/02/2026,01/01/2025,1\n";
    assert_eq!(with_table(report, builtin::unsupported), None);
    // A plain title is anyone's; Schwab's names the account and the time.
    let titled = format!("Realized Gain/Loss\n{report}");
    assert_eq!(with_table(&titled, builtin::unsupported), None);
}

/// Every CSV under `SCHWAB_SAMPLES`, such as the public samples gathered for
/// this importer: each brokerage history is detected, every row is returned
/// or skipped with a reason, and every returned row has a date. Skipped when the variable is unset.
#[test]
fn reads_the_public_samples() {
    let Ok(root) = std::env::var("SCHWAB_SAMPLES") else {
        return;
    };
    // The CSVs in the folder and in its subfolders.
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(&root).expect("samples directory") {
        let path = entry.expect("entry").path();
        match std::fs::read_dir(&path) {
            Ok(files) => paths.extend(files.map(|file| file.expect("entry").path())),
            Err(_) => paths.push(path),
        }
    }
    let mut histories = 0;
    for path in paths {
        if path.extension().and_then(|e| e.to_str()) != Some("csv") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("sample");
        let content: String = match String::from_utf8(bytes.clone()) {
            Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
            // Windows-1252: these samples hold only Latin-1 letters and
            // the ellipsis, which the test reads as a space.
            Err(_) => bytes
                .iter()
                .map(|&b| if b == 0x85 { ' ' } else { char::from(b) })
                .collect(),
        };
        if content.trim().is_empty() {
            continue;
        }
        let (headers, rows) = table(&content);
        let input = StatementInput::Table(StatementTable {
            headers: &headers,
            rows: &rows,
        });
        if !SchwabImporter.detect(&input) {
            continue;
        }
        histories += 1;
        let result = SchwabImporter.interpret(&input);
        let skipped = result
            .diagnostics
            .iter()
            .filter(|d| matches!(d, Diagnostic::Skipped { .. }))
            .count();
        assert_eq!(
            result.rows.len() + skipped,
            rows.len(),
            "{}",
            path.display()
        );
        let review = result.rows.iter().filter(|row| row.kind.is_none()).count();
        let actions: std::collections::BTreeSet<&str> = result
            .diagnostics
            .iter()
            .filter_map(|d| match d {
                Diagnostic::UnknownType { raw, .. } => Some(raw.as_str()),
                _ => None,
            })
            .collect();
        let undated = result.rows.iter().filter(|row| row.date.is_none()).count();
        println!(
            "{}: {} rows, {} in review {:?}, {} skipped, {} undated",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default(),
            result.rows.len(),
            review,
            actions,
            skipped,
            undated
        );
        assert_eq!(undated, 0, "{}", path.display());
    }
    assert!(histories > 0, "no brokerage history under {root}");
}
