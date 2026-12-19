//! Ports of `numeric-format.test.ts` and of the parseNumericValue /
//! parseSignedNumericValue tests in `review-draft-utils.test.ts`.
//!
//! `analyze_numeric_column` reports only the resolved separator: the
//! TypeScript `issue` ("ambiguous" / "conflicting") is review-screen wording
//! and has no counterpart, so an unresolved column is asserted as `"auto"`.
//! The holdings parser (`parseHoldingsNumericValue`, `parseHoldingsSnapshots`)
//! stays in TypeScript; its assertions are left out.

use super::interpret;
use crate::numbers::{analyze_numeric_column, parse_signed, parse_unsigned};
use crate::ActivityKind;

/// `parseSignedNumericValue(value, decimal, thousands)`.
fn signed(value: &str, decimal: &str, thousands: &str) -> Option<String> {
    parse_signed(Some(value), decimal, thousands)
}

/// `parseNumericValue(value, decimal, thousands)`.
fn unsigned(value: &str, decimal: &str, thousands: &str) -> Option<String> {
    parse_unsigned(Some(value), decimal, thousands)
}

/// `analyzeNumericColumn(values, decimal, thousands).decimalSeparator`.
fn column(values: &[&str], decimal: &str, thousands: &str) -> String {
    analyze_numeric_column(values.iter().map(|v| Some(*v)), decimal, thousands).decimal_separator
}

/// JavaScript's `Number(text)` for the parsed text.
fn number(text: Option<String>) -> f64 {
    text.unwrap().parse().unwrap()
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: numbers with currency labels and lakh grouping
// ---------------------------------------------------------------------------

// from numeric-format.test.ts: "reads %s with a point decimal"
#[test]
fn reads_with_a_point_decimal() {
    for (value, expected) in [
        ("US$1,500", "1500"),
        ("C$1,500", "1500"),
        ("Rs. 1,500", "1500"),
        ("1,500 usd", "1500"),
        ("-US$2,000.50", "2000.50"),
    ] {
        assert_eq!(
            unsigned(value, ".", "auto").as_deref(),
            Some(expected),
            "{value}"
        );
    }
}

// from numeric-format.test.ts: "keeps the decimal point after a label in %s"
#[test]
fn keeps_the_decimal_point_after_a_label() {
    for (value, expected) in [("USD.50", ".50"), ("EUR.99", ".99"), ("Rs.1,500", "1500")] {
        assert_eq!(
            unsigned(value, ".", "auto").as_deref(),
            Some(expected),
            "{value}"
        );
    }
}

// from numeric-format.test.ts: "reads the dot in %s as part of the abbreviation"
#[test]
fn reads_the_dot_as_part_of_the_abbreviation() {
    for (value, expected) in [
        ("Rs.100", "100"),
        ("Rs.1500", "1500"),
        ("RS.100", "100"),
        ("kr.100", "100"),
        ("Fr.100", "100"),
        ("-Rs.100", "100"),
    ] {
        assert_eq!(
            unsigned(value, "auto", "auto").as_deref(),
            Some(expected),
            "{value}"
        );
    }
}

// from numeric-format.test.ts: "still asks about a column whose only separators are ambiguous after Rs.100"
#[test]
fn still_asks_about_a_column_whose_only_separators_are_ambiguous_after_rs_100() {
    assert_eq!(column(&["Rs.100", "1,000"], "auto", "auto"), "auto");
}

// from numeric-format.test.ts: "resolves the column from labelled values %j"
#[test]
fn resolves_the_column_from_labelled_values() {
    let cases: [(&[&str], &str); 5] = [
        (&["US$1,500", "C$2,000.50"], "."),
        (&["Rs. 1,500", "2,000.50 usd"], "."),
        (&["R$ 1.500,25", "R$ 2.000,00"], ","),
        (&["kr. 100", "12,50", "1.000"], ","),
        (&["$USD 12,50", "1.000"], ","),
    ];
    for (values, expected) in cases {
        assert_eq!(column(values, "auto", "auto"), expected, "{values:?}");
    }
}

// from numeric-format.test.ts: "reports %s alone as ambiguous instead of guessing a decimal comma"
#[test]
fn reports_alone_as_ambiguous_instead_of_guessing_a_decimal_comma() {
    for value in ["US$1,500", "C$1,500", "Rs. 1,500", "1,500 usd"] {
        assert_eq!(column(&[value], "auto", "auto"), "auto", "{value}");
    }
}

// from numeric-format.test.ts: "reads lakh grouping in %s"
#[test]
fn reads_lakh_grouping() {
    for (value, expected) in [
        ("1,23,456", "123456"),
        ("12,34,567.50", "1234567.50"),
        ("1,00,00,000", "10000000"),
    ] {
        assert_eq!(
            unsigned(value, "auto", "auto").as_deref(),
            Some(expected),
            "{value}"
        );
    }
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: numeric column detection
// ---------------------------------------------------------------------------

// from numeric-format.test.ts: "uses consistent evidence from %j"
#[test]
fn uses_consistent_evidence_from() {
    let cases: [(&[&str], &str); 14] = [
        (&["1,000", "$25.50"], "."),
        (&["1,000", "1,5"], ","),
        (&["1.000", "1,5"], ","),
        (&["1,234,567", "2,000"], "."),
        (&["1.234.567", "2.000"], ","),
        (&["-$1,500", "($2,500.25)"], "."),
        (&["1,000e-2", "1,5e2"], ","),
        (&["1234,567"], ","),
        (&[".125"], "."),
        (&["0.125", "1,000"], "."),
        (&["0,125", "1.000"], ","),
        (&["EUR 12,50", "1,000"], ","),
        (&["-SEK 1,5", "1.000"], ","),
        (&["12.50 USD", "1,000"], "."),
    ];
    for (values, expected) in cases {
        assert_eq!(column(values, "auto", "auto"), expected, "{values:?}");
        let reversed: Vec<&str> = values.iter().rev().copied().collect();
        assert_eq!(column(&reversed, "auto", "auto"), expected, "{reversed:?}");
    }
}

// from numeric-format.test.ts: "leaves all-ambiguous columns unresolved"
#[test]
fn leaves_all_ambiguous_columns_unresolved() {
    assert_eq!(column(&["1,000", "2,000"], "auto", "auto"), "auto");
    assert_eq!(column(&["1.000", "2.000"], "auto", "auto"), "auto");
}

// from numeric-format.test.ts: "does not choose whichever conflicting convention appears first"
#[test]
fn does_not_choose_whichever_conflicting_convention_appears_first() {
    for values in [["25.50", "1,5"], ["1,5", "25.50"]] {
        assert_eq!(column(&values, "auto", "auto"), "auto", "{values:?}");
    }
}

// from numeric-format.test.ts: "ignores empty, integer, label and malformed cells as evidence"
#[test]
fn ignores_empty_integer_label_and_malformed_cells_as_evidence() {
    let analysis = analyze_numeric_column(
        [
            None,
            Some(""),
            Some("500"),
            Some("Total 25.50"),
            Some("1,23,45"),
        ],
        "auto",
        "auto",
    );
    assert_eq!(analysis.decimal_separator, "auto");
}

// from numeric-format.test.ts: "respects explicit decimal and grouping settings"
#[test]
fn respects_explicit_decimal_and_grouping_settings() {
    assert_eq!(column(&["25.50"], ",", "auto"), ",");
    assert_eq!(column(&["1,5"], ".", "auto"), ".");
    assert_eq!(column(&["1,000"], "auto", ","), ".");
    assert_eq!(column(&["1.000"], "auto", "."), ",");
}

// from numeric-format.test.ts: "does not infer punctuation grouping with thousands %j"
#[test]
fn does_not_infer_punctuation_grouping_with_thousands() {
    for grouping in ["none", " "] {
        assert_eq!(
            column(&["1,000", "25.50"], "auto", grouping),
            "auto",
            "{grouping:?}"
        );
        assert_eq!(
            signed("1,000", "auto", grouping).as_deref(),
            Some("1.000"),
            "{grouping:?}"
        );
    }
}

// from numeric-format.test.ts: "uses the same effective fallback columns as activity parsing"
// (analyzeMappedNumericColumns is inline in the mapper here, so the resolved
// separators are checked through the values the mapper reads)
#[test]
fn uses_the_same_effective_fallback_columns_as_activity_parsing() {
    let result = interpret(
        &["Amount", "Net", "Price", "Comment"],
        &[
            &["1,000", "1,5", "1,5", "25.50"],
            &["", "25.50", "2,000", ""],
        ],
        r#"{
            "fieldMappings": {
                "amount": ["Amount", "Net"],
                "unitPrice": "Price",
                "comment": "Comment"
            }
        }"#,
    );
    // amount resolves to "." (from "25.50" in Net); unitPrice to "," (from "1,5").
    assert_eq!(result.rows[0].amount.as_deref(), Some("1000"));
    assert_eq!(result.rows[1].amount.as_deref(), Some("25.50"));
    assert_eq!(result.rows[0].unit_price.as_deref(), Some("1.5"));
    assert_eq!(result.rows[1].unit_price.as_deref(), Some("2.000"));
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: numeric parsing regression
// ---------------------------------------------------------------------------

// from numeric-format.test.ts: "recognizes repeated grouping in %s"
#[test]
fn recognizes_repeated_grouping() {
    for (input, expected) in [
        ("1,234,567", "1234567"),
        ("1.234.567", "1234567"),
        ("-$2,000,000", "-2000000"),
        ("($1,234,567)", "-1234567"),
        ("1,234,567e-2", "1234567e-2"),
        ("1.5e2 USD", "1.5e2"),
        ("-1.5E-2", "-1.5e-2"),
    ] {
        assert_eq!(
            signed(input, "auto", "auto").as_deref(),
            Some(expected),
            "{input}"
        );
    }
}

// from numeric-format.test.ts: "retains the legacy interpretation when no column convention can be inferred"
#[test]
fn retains_the_legacy_interpretation_when_no_column_convention_can_be_inferred() {
    assert_eq!(signed("1,000", "auto", "auto").as_deref(), Some("1.000"));
    assert_eq!(signed("1.000", "auto", "auto").as_deref(), Some("1.000"));
    assert_eq!(unsigned("-$1,500", ".", "auto").as_deref(), Some("1500"));
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: activity column parsing
// ---------------------------------------------------------------------------

const HEADERS: [&str; 8] = [
    "Date", "Type", "Amount", "Quantity", "Price", "Fee", "Tax", "FX",
];

const MAPPING: &str = r#"{
    "fieldMappings": {
        "date": "Date",
        "activityType": "Type",
        "amount": "Amount",
        "quantity": "Quantity",
        "unitPrice": "Price",
        "fee": "Fee",
        "tax": "Tax",
        "fxRate": "FX"
    },
    "activityMappings": { "BUY": ["BUY"], "DEPOSIT": ["DEPOSIT"], "_SKIP_": ["IGNORE"] }
}"#;

fn amounts(result: &crate::Interpretation) -> Vec<Option<&str>> {
    result
        .rows
        .iter()
        .map(|row| row.amount.as_deref())
        .collect()
}

// from numeric-format.test.ts: "preserves trailing-decimal exponents through draft validation and import conversion"
#[test]
fn preserves_trailing_decimal_exponents_through_draft_validation_and_import_conversion() {
    let result = interpret(
        &HEADERS,
        &[
            &["2026-01-15", "DEPOSIT", "1.e3"],
            &["2026-01-16", "DEPOSIT", "1.e+3"],
        ],
        MAPPING,
    );
    assert_eq!(amounts(&result), [Some("1.e3"), Some("1.e+3")]);
}

// from numeric-format.test.ts: "parses currency-prefixed cells that supply decimal evidence"
#[test]
fn parses_currency_prefixed_cells_that_supply_decimal_evidence() {
    let result = interpret(
        &HEADERS,
        &[
            &["2026-01-15", "DEPOSIT", "1,000"],
            &["2026-01-16", "DEPOSIT", "EUR 12,50"],
            &["2026-01-17", "DEPOSIT", "-SEK 1,5"],
        ],
        MAPPING,
    );
    assert_eq!(
        amounts(&result),
        [Some("1.000"), Some("12.50"), Some("1.5")]
    );
}

// from numeric-format.test.ts: "resolves each numeric field independently and preserves the import payload"
#[test]
fn resolves_each_numeric_field_independently_and_preserves_the_import_payload() {
    let result = interpret(
        &HEADERS,
        &[
            &[
                "2026-01-15",
                "BUY",
                "$1,500",
                "1,000",
                "1.000",
                "1,000",
                "1,000",
                "1,000",
            ],
            &[
                "2026-01-16",
                "BUY",
                "$25.50",
                "25.50",
                "1,5",
                "2.50",
                "2,5",
                "1,5",
            ],
        ],
        MAPPING,
    );
    let row = &result.rows[0];
    assert_eq!(row.amount.as_deref(), Some("1500"));
    assert_eq!(row.quantity.as_deref(), Some("1000"));
    assert_eq!(row.unit_price.as_deref(), Some("1000"));
    assert_eq!(row.fee.as_deref(), Some("1000"));
    assert_eq!(row.tax.as_deref(), Some("1.000"));
    assert_eq!(row.fx_rate.as_deref(), Some("1.000"));
}

// from numeric-format.test.ts: "excludes skipped rows from the evidence"
#[test]
fn excludes_skipped_rows_from_the_evidence() {
    let config = MAPPING.replacen('{', r#"{ "skippedRowIndexes": [3],"#, 1);
    let result = interpret(
        &HEADERS,
        &[
            &["2026-01-15", "DEPOSIT", "1,000"],
            &["2026-01-16", "DEPOSIT", "25.50"],
            &["2026-01-17", "IGNORE", "1,5"],
            &["2026-01-18", "DEPOSIT", "1,5"],
        ],
        &config,
    );
    assert_eq!(result.rows.len(), 2);
    assert_eq!(result.rows[0].amount.as_deref(), Some("1000"));
}

// from numeric-format.test.ts: "keeps explicit settings authoritative"
#[test]
fn keeps_explicit_settings_authoritative() {
    let config = MAPPING.replacen('{', r#"{ "parseConfig": { "decimalSeparator": "," },"#, 1);
    let result = interpret(
        &HEADERS,
        &[
            &["2026-01-15", "DEPOSIT", "1,000"],
            &["2026-01-16", "DEPOSIT", "25.50"],
        ],
        &config,
    );
    assert_eq!(result.rows[0].amount.as_deref(), Some("1.000"));
}

// from numeric-format.test.ts: "preserves direction inference and fallback mappings"
#[test]
fn preserves_direction_inference_and_fallback_mappings() {
    let result = interpret(
        &["Date", "Type", "Amount", "Net"],
        &[
            &["2026-01-15", "TRANSFER", "", "-$2,000"],
            &["2026-01-16", "TRANSFER", "25.50", ""],
        ],
        r#"{
            "fieldMappings": { "date": "Date", "activityType": "Type", "amount": ["Amount", "Net"] },
            "activityMappings": { "DEPOSIT": ["TRANSFER"] }
        }"#,
    );
    assert_eq!(result.rows[0].kind, Some(ActivityKind::Withdrawal));
    assert_eq!(result.rows[0].amount.as_deref(), Some("2000"));
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: exponents followed by a sign
// ---------------------------------------------------------------------------

// from numeric-format.test.ts: "does not read %s"
#[test]
fn does_not_read_exponent_followed_by_a_sign() {
    for value in ["1.5E3-", "1E3-", "1.5E3+", "1E3 -"] {
        assert_eq!(signed(value, "auto", "auto"), None, "{value}");
        assert_eq!(unsigned(value, "auto", "auto"), None, "{value}");
    }
}

// from numeric-format.test.ts: "still reads an exponent followed by a word"
#[test]
fn still_reads_an_exponent_followed_by_a_word() {
    assert_eq!(number(signed("1E3 each", "auto", "auto")), 1000.0);
}

// from numeric-format.test.ts: "does not import a trailing minus as a deposit"
// (the amount half; the error is validateDraft's)
#[test]
fn does_not_import_a_trailing_minus_as_a_deposit() {
    let result = interpret(
        &["Date", "Type", "Amount"],
        &[&["2026-01-15", "TRANSFER", "1.5E3-"]],
        r#"{
            "fieldMappings": { "date": "Date", "activityType": "Type", "amount": "Amount" },
            "activityMappings": { "DEPOSIT": ["TRANSFER"] }
        }"#,
    );
    assert_eq!(result.rows[0].amount, None);
}

// ---------------------------------------------------------------------------
// numeric-format.test.ts: the Unicode minus sign
// ---------------------------------------------------------------------------

// from numeric-format.test.ts: "reads %s like the same value with a hyphen"
#[test]
fn reads_like_the_same_value_with_a_hyphen() {
    for (value, expected) in [
        ("\u{2212}1500", -1500.0),
        ("\u{2212}1,500.50", -1500.5),
        ("\u{2212}$1,500.50", -1500.5),
        ("(\u{2212}1500)", -1500.0),
        ("\u{2212}1.5E3", -1500.0),
        ("1.5E\u{2212}3", 0.0015),
        ("\u{2212}1.5E\u{2212}3", -0.0015),
    ] {
        assert_eq!(
            signed(value, "auto", "auto"),
            signed(&value.replace('\u{2212}', "-"), "auto", "auto"),
            "{value}"
        );
        assert_eq!(number(signed(value, "auto", "auto")), expected, "{value}");
        assert_eq!(
            number(unsigned(value, "auto", "auto")),
            f64::abs(expected),
            "{value}"
        );
    }
}

// from numeric-format.test.ts: "does not read a trailing minus in %s"
#[test]
fn does_not_read_a_trailing_minus() {
    for value in ["1500\u{2212}", "1.5E3\u{2212}"] {
        assert_eq!(signed(value, "auto", "auto"), None, "{value}");
    }
}

// from numeric-format.test.ts: "uses a negative value as evidence for the column's decimal separator"
#[test]
fn uses_a_negative_value_as_evidence_for_the_columns_decimal_separator() {
    assert_eq!(column(&["\u{2212}1,50"], "auto", "auto"), ",");
}

// from numeric-format.test.ts: "takes the direction of a %s row from the sign"
#[test]
fn takes_the_direction_of_a_row_from_the_sign() {
    for (activity_type, amount, quantity, expected) in [
        ("TRANSFER", "\u{2212}1500", "", ActivityKind::Withdrawal),
        ("TRADE", "", "\u{2212}10", ActivityKind::Sell),
    ] {
        let result = interpret(
            &["Date", "Type", "Amount", "Quantity"],
            &[&["2026-01-15", activity_type, amount, quantity]],
            r#"{
                "fieldMappings": {
                    "date": "Date",
                    "activityType": "Type",
                    "amount": "Amount",
                    "quantity": "Quantity"
                },
                "activityMappings": { "DEPOSIT": ["TRANSFER"], "BUY": ["TRADE"] }
            }"#,
        );
        assert_eq!(result.rows[0].kind, Some(expected), "{activity_type}");
    }
}

// ---------------------------------------------------------------------------
// review-draft-utils.test.ts: parseNumericValue
// ---------------------------------------------------------------------------

const AUTO: &str = "auto";
const NONE: &str = "none";

// from review-draft-utils.test.ts: "should preserve signs when requested"
#[test]
fn should_preserve_signs_when_requested() {
    assert_eq!(signed("-58.22", AUTO, NONE).as_deref(), Some("-58.22"));
    assert_eq!(
        signed("-$1,234.56", AUTO, NONE).as_deref(),
        Some("-1234.56")
    );
    assert_eq!(signed("(100.50)", AUTO, NONE).as_deref(), Some("-100.50"));
    assert_eq!(signed("58.22", AUTO, NONE).as_deref(), Some("58.22"));
}

// from review-draft-utils.test.ts: "should return absolute value for negative numbers"
#[test]
fn should_return_absolute_value_for_negative_numbers() {
    assert_eq!(unsigned("-58.22", AUTO, NONE).as_deref(), Some("58.22"));
    assert_eq!(unsigned("-1000", AUTO, NONE).as_deref(), Some("1000"));
    assert_eq!(unsigned("-0.5", AUTO, NONE).as_deref(), Some("0.5"));
}

// from review-draft-utils.test.ts: "should return absolute value for negative currency amounts"
#[test]
fn should_return_absolute_value_for_negative_currency_amounts() {
    assert_eq!(unsigned("-$58.22", AUTO, NONE).as_deref(), Some("58.22"));
    assert_eq!(
        unsigned("-$1,234.56", AUTO, NONE).as_deref(),
        Some("1234.56")
    );
}

// from review-draft-utils.test.ts: "should return absolute value for parenthesized negatives"
#[test]
fn should_return_absolute_value_for_parenthesized_negatives() {
    assert_eq!(unsigned("(100.50)", AUTO, NONE).as_deref(), Some("100.50"));
    assert_eq!(
        unsigned("($1,234.56)", AUTO, NONE).as_deref(),
        Some("1234.56")
    );
}

// from review-draft-utils.test.ts: "should keep positive values unchanged"
#[test]
fn should_keep_positive_values_unchanged() {
    assert_eq!(unsigned("58.22", AUTO, NONE).as_deref(), Some("58.22"));
    assert_eq!(unsigned("$190.00", AUTO, NONE).as_deref(), Some("190.00"));
    assert_eq!(unsigned("1,234.56", AUTO, NONE).as_deref(), Some("1234.56"));
}

// from review-draft-utils.test.ts: "should handle zero"
#[test]
fn should_handle_zero() {
    assert_eq!(unsigned("0", AUTO, NONE).as_deref(), Some("0"));
    assert_eq!(unsigned("0.00", AUTO, NONE).as_deref(), Some("0.00"));
}

// from review-draft-utils.test.ts: "should handle comma as decimal separator"
#[test]
fn should_handle_comma_as_decimal_separator() {
    assert_eq!(unsigned("1.234,56", ",", ".").as_deref(), Some("1234.56"));
    assert_eq!(unsigned("-1.234,56", ",", ".").as_deref(), Some("1234.56"));
}

// from review-draft-utils.test.ts: "should handle dot as decimal separator"
#[test]
fn should_handle_dot_as_decimal_separator() {
    assert_eq!(unsigned("1,234.56", ".", ",").as_deref(), Some("1234.56"));
}

// from review-draft-utils.test.ts: "should auto-detect decimal separator"
#[test]
fn should_auto_detect_decimal_separator() {
    assert_eq!(unsigned("1.234,56", AUTO, AUTO).as_deref(), Some("1234.56"));
    assert_eq!(unsigned("1,234.56", AUTO, AUTO).as_deref(), Some("1234.56"));
}

// from review-draft-utils.test.ts: "should return undefined for empty/invalid values"
#[test]
fn should_return_undefined_for_empty_invalid_values() {
    assert_eq!(unsigned("", AUTO, NONE), None);
    assert_eq!(unsigned("   ", AUTO, NONE), None);
    assert_eq!(parse_unsigned(None, AUTO, NONE), None);
    assert_eq!(unsigned("-", AUTO, NONE), None);
    assert_eq!(unsigned("+", AUTO, NONE), None);
}

// from review-draft-utils.test.ts: "should handle scientific notation"
#[test]
fn should_handle_scientific_notation() {
    assert_eq!(unsigned("1.5e3", AUTO, NONE).as_deref(), Some("1.5e3"));
    assert_eq!(unsigned("-1.5e3", AUTO, NONE).as_deref(), Some("1.5e3"));
}

// from review-draft-utils.test.ts: "preserves the exponent and value of %s"
// (inside describe.each "trailing decimal exponents with decimal %s")
#[test]
fn preserves_the_exponent_and_value_of() {
    for decimal in ["auto", ".", ","] {
        for (input, expected) in [
            ("1.e3", 1000.0),
            ("1.e+3", 1000.0),
            ("1,e3", 1000.0),
            ("1,e+3", 1000.0),
            ("-1.e3", -1000.0),
            ("(1,e+3)", -1000.0),
            ("1.E-3", 0.001),
            ("1,E-3", 0.001),
        ] {
            let parsed = signed(input, decimal, "auto");
            let text = parsed.clone().unwrap_or_default();
            let exponent = text
                .rfind(['e', 'E'])
                .map(|at| text[at + 1..].trim_start_matches(['+', '-']));
            assert!(
                exponent.is_some_and(
                    |digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
                ),
                "{input} with decimal {decimal}: {text}"
            );
            assert_eq!(number(parsed), expected, "{input} with decimal {decimal}");
            assert_eq!(
                number(unsigned(input, decimal, "auto")),
                f64::abs(expected),
                "{input} with decimal {decimal}"
            );
        }
    }
}

// from review-draft-utils.test.ts: "rejects %s without a numeric mantissa"
// (inside describe.each "trailing decimal exponents with decimal %s")
#[test]
fn rejects_without_a_numeric_mantissa() {
    for decimal in ["auto", ".", ","] {
        for input in [".e3", ",e3", "EUR.e3"] {
            assert_eq!(
                signed(input, decimal, "auto"),
                None,
                "{input} with decimal {decimal}"
            );
        }
    }
}
