//! Ports of `date-order.test.ts` and `parse-date-value.test.ts`.
//!
//! `tryParseDate` has no crate-visible counterpart; it is reached through
//! `parse_date_value` with the `auto` format, which only trims the value and
//! drops an "as of" suffix before calling it.

use super::{instant, local, reference};
use crate::dates::{detect_date_order, parse_date_value, DateOrder};
use crate::StatementDate;

/// `tryParseDate(value, order)`.
fn try_parse_date(value: &str, order: Option<DateOrder>) -> Option<StatementDate> {
    parse_date_value(Some(value), "auto", order, reference()).date
}

/// `parseDateValue(value, dateFormat, order)`, the date it reads.
fn parse(value: &str, date_format: &str, order: Option<DateOrder>) -> Option<StatementDate> {
    parse_date_value(Some(value), date_format, order, reference()).date
}

fn ymd(y: i32, m: u32, d: u32) -> Option<StatementDate> {
    chrono::NaiveDate::from_ymd_opt(y, m, d).map(StatementDate::Day)
}

// ---------------------------------------------------------------------------
// date-order.test.ts: detectDateOrder
// ---------------------------------------------------------------------------

// from date-order.test.ts: "reads a column as day-first when a day exceeds 12"
#[test]
fn reads_a_column_as_day_first_when_a_day_exceeds_12() {
    assert_eq!(
        detect_date_order(["03/08/2026", "26/06/2026"]),
        Some(DateOrder::Dmy)
    );
}

// from date-order.test.ts: "reads a column as month-first when the second field exceeds 12"
#[test]
fn reads_a_column_as_month_first_when_the_second_field_exceeds_12() {
    assert_eq!(
        detect_date_order(["03/08/2026", "06/26/2026"]),
        Some(DateOrder::Mdy)
    );
}

// from date-order.test.ts: "returns null when every value could be read either way"
#[test]
fn returns_null_when_every_value_could_be_read_either_way() {
    assert_eq!(detect_date_order(["03/08/2026", "10/06/2026"]), None);
}

// from date-order.test.ts: "returns null when the column contradicts itself"
#[test]
fn returns_null_when_the_column_contradicts_itself() {
    assert_eq!(detect_date_order(["26/06/2026", "06/26/2026"]), None);
}

// from date-order.test.ts: "ignores values that are not numeric dates"
#[test]
fn ignores_values_that_are_not_numeric_dates() {
    assert_eq!(detect_date_order(["2026-08-03", "", "not a date"]), None);
}

// from date-order.test.ts: "handles dot and dash separators"
#[test]
fn handles_dot_and_dash_separators() {
    assert_eq!(detect_date_order(["13.08.2026"]), Some(DateOrder::Dmy));
    assert_eq!(detect_date_order(["08-13-2026"]), Some(DateOrder::Mdy));
}

// from date-order.test.ts: "does not mix separators within one value"
#[test]
fn does_not_mix_separators_within_one_value() {
    assert_eq!(detect_date_order(["13/08-2026"]), None);
}

// from date-order.test.ts: "detects the order of two-digit-year dates"
#[test]
fn detects_the_order_of_two_digit_year_dates() {
    assert_eq!(detect_date_order(["13/08/26"]), Some(DateOrder::Dmy));
    assert_eq!(detect_date_order(["08/13/26"]), Some(DateOrder::Mdy));
}

// from date-order.test.ts: "still reads a four-digit year followed by a time"
#[test]
fn still_reads_a_four_digit_year_followed_by_a_time() {
    assert_eq!(
        detect_date_order(["13/08/2026 14:30"]),
        Some(DateOrder::Dmy)
    );
}

// ---------------------------------------------------------------------------
// date-order.test.ts: numeric format coverage (the tryParseDate halves; the
// parseDateToYMD halves belong to the holdings importer, which stays in
// TypeScript)
// ---------------------------------------------------------------------------

const SEPARATOR_CASES: [(&str, &str, &str); 3] = [
    ("/", "08/13/2026", "13/08/2026"),
    (".", "08.13.2026", "13.08.2026"),
    ("-", "08-13-2026", "13-08-2026"),
];

// from date-order.test.ts: "resolves and parses month-first %s dates"
#[test]
fn resolves_and_parses_month_first_dates() {
    for (separator, month_first, _) in SEPARATOR_CASES {
        let order = detect_date_order([month_first]);
        assert_eq!(order, Some(DateOrder::Mdy), "separator {separator}");
        assert_eq!(
            try_parse_date(month_first, order),
            ymd(2026, 8, 13),
            "separator {separator}"
        );
    }
}

// from date-order.test.ts: "resolves and parses day-first %s dates"
#[test]
fn resolves_and_parses_day_first_dates() {
    for (separator, _, day_first) in SEPARATOR_CASES {
        let order = detect_date_order([day_first]);
        assert_eq!(order, Some(DateOrder::Dmy), "separator {separator}");
        assert_eq!(
            try_parse_date(day_first, order),
            ymd(2026, 8, 13),
            "separator {separator}"
        );
    }
}

// from date-order.test.ts: "applies a resolved order to single-digit dates too"
#[test]
fn applies_a_resolved_order_to_single_digit_dates_too() {
    assert_eq!(
        try_parse_date("3/8/2026", Some(DateOrder::Dmy)),
        ymd(2026, 8, 3)
    );
}

// from date-order.test.ts: "applies the order detected from a two-digit-year row to the whole column"
#[test]
fn applies_the_order_detected_from_a_two_digit_year_row_to_the_whole_column() {
    let order = detect_date_order(["03/08/26", "26/06/26"]);
    assert_eq!(order, Some(DateOrder::Dmy));
    assert_eq!(try_parse_date("03/08/26", order), ymd(2026, 8, 3));
}

// ---------------------------------------------------------------------------
// date-order.test.ts: tryParseDate
// ---------------------------------------------------------------------------

// from date-order.test.ts: "honours a resolved day-first order" (tryParseDate)
#[test]
fn try_parse_date_honours_a_resolved_day_first_order() {
    assert_eq!(
        try_parse_date("03/08/2026", Some(DateOrder::Dmy)),
        ymd(2026, 8, 3)
    );
}

// from date-order.test.ts: "is unchanged without an order"
#[test]
fn is_unchanged_without_an_order() {
    assert_eq!(try_parse_date("03/08/2026", None), ymd(2026, 3, 8));
}

// from date-order.test.ts: "reads dot dates month-first once the column resolved that order"
#[test]
fn reads_dot_dates_month_first_once_the_column_resolved_that_order() {
    assert_eq!(
        try_parse_date("01.05.2024", Some(DateOrder::Mdy)),
        ymd(2024, 1, 5)
    );
}

// from date-order.test.ts: "leaves dot dates day-first when no order was resolved"
#[test]
fn leaves_dot_dates_day_first_when_no_order_was_resolved() {
    assert_eq!(try_parse_date("01.05.2024", None), ymd(2024, 5, 1));
}

// ---------------------------------------------------------------------------
// parse-date-value.test.ts
// ---------------------------------------------------------------------------

// from parse-date-value.test.ts: "auto-detects the Questrade format without explicit config"
#[test]
fn auto_detects_the_questrade_format_without_explicit_config() {
    assert_eq!(
        parse("2026-05-04 12:00:00 AM", "auto", None),
        local(2026, 5, 4, 0, 0, 0)
    );
}

// from parse-date-value.test.ts: "auto-detects PM correctly (noon, not midnight)"
#[test]
fn auto_detects_pm_correctly_noon_not_midnight() {
    assert_eq!(
        parse("2026-05-04 12:00:00 PM", "auto", None),
        local(2026, 5, 4, 12, 0, 0)
    );
}

// from parse-date-value.test.ts: "distinguishes 1 AM from 1 PM"
#[test]
fn distinguishes_1_am_from_1_pm() {
    assert_eq!(
        parse("2026-05-04 01:30:00 AM", "auto", None),
        local(2026, 5, 4, 1, 30, 0)
    );
    assert_eq!(
        parse("2026-05-04 01:30:00 PM", "auto", None),
        local(2026, 5, 4, 13, 30, 0)
    );
}

// from parse-date-value.test.ts: "respects the explicit AM/PM preset"
#[test]
fn respects_the_explicit_am_pm_preset() {
    assert_eq!(
        parse("2026-05-04 12:00:00 PM", "YYYY-MM-DD hh:mm:ss A", None),
        local(2026, 5, 4, 12, 0, 0)
    );
}

// from parse-date-value.test.ts: "respects an explicit EU day/month AM/PM preset (no US-order fallback)"
#[test]
fn respects_an_explicit_eu_day_month_am_pm_preset_no_us_order_fallback() {
    assert_eq!(
        parse("04/05/2026 09:15:00 PM", "DD/MM/YYYY hh:mm:ss A", None),
        local(2026, 5, 4, 21, 15, 0)
    );
}

// from parse-date-value.test.ts: "still parses plain date-only values"
#[test]
fn still_parses_plain_date_only_values() {
    assert_eq!(parse("2026-05-04", "auto", None), ymd(2026, 5, 4));
}

// from parse-date-value.test.ts: "auto-detects month-name dates with hyphens"
#[test]
fn auto_detects_month_name_dates_with_hyphens() {
    assert_eq!(parse("May-19-2023", "auto", None), ymd(2023, 5, 19));
}

// from parse-date-value.test.ts: "auto-detects day-month-name dates with a two-digit year instead of an epoch date"
#[test]
fn auto_detects_day_month_name_dates_with_a_two_digit_year_instead_of_an_epoch_date() {
    assert_eq!(parse("21-Sep-26", "auto", None), ymd(2026, 9, 21));
}

// from parse-date-value.test.ts: "auto-detects a day-first dot date instead of interpreting it as a timestamp"
#[test]
fn auto_detects_a_day_first_dot_date_instead_of_interpreting_it_as_a_timestamp() {
    assert_eq!(parse("26.06.26", "auto", None), ymd(2026, 6, 26));
}

const AS_OF: &str = "09/16/2026 as of 09/15/2026";

// from parse-date-value.test.ts: "auto-detects the posting date"
#[test]
fn auto_detects_the_posting_date() {
    assert_eq!(parse(AS_OF, "auto", None), ymd(2026, 9, 16));
}

// from parse-date-value.test.ts: "reads the posting date with an explicit format"
#[test]
fn reads_the_posting_date_with_an_explicit_format() {
    assert_eq!(parse(AS_OF, "MM/DD/YYYY", None), ymd(2026, 9, 16));
}

// from parse-date-value.test.ts: "orders an ambiguous row by the column's posting dates"
#[test]
fn orders_an_ambiguous_row_by_the_columns_posting_dates() {
    let column = ["16/09/2026 as of 15/09/2026", "03/09/2026 as of 02/09/2026"];
    let order = detect_date_order(column);
    assert_eq!(parse(column[1], "auto", order), ymd(2026, 9, 3));
}

// from parse-date-value.test.ts: "ignores case and spacing around 'as of'"
#[test]
fn ignores_case_and_spacing_around_as_of() {
    assert_eq!(
        parse("09/16/2026  AS  OF  09/15/2026", "auto", None),
        ymd(2026, 9, 16)
    );
}

// from parse-date-value.test.ts: "still parses a bare timestamp in seconds"
#[test]
fn still_parses_a_bare_timestamp_in_seconds() {
    assert_eq!(
        parse("1714521600", "auto", None),
        instant("2024-05-01T00:00:00Z")
    );
}

// from parse-date-value.test.ts: "returns text with leading digits as-is instead of an epoch date"
#[test]
fn returns_text_with_leading_digits_as_is_instead_of_an_epoch_date() {
    let parsed = parse_date_value(Some("12 Main St"), "auto", None, reference());
    assert_eq!(parsed.date, None);
    assert_eq!(parsed.text, "12 Main St");
}

// from parse-date-value.test.ts: "flags a date no format could read"
// (the parseDateValue half; the error message is validateDraft's)
#[test]
fn flags_a_date_no_format_could_read() {
    let parsed = parse_date_value(Some("09/16/2026 10:30"), "auto", None, reference());
    assert_eq!(parsed.date, None);
    assert_eq!(parsed.text, "09/16/2026 10:30");
}

// from parse-date-value.test.ts: "accepts parsed, calendar and grid-edited dates"
// (the parsed-date half; calendar and grid-edited values never reach the mapper)
#[test]
fn accepts_parsed_calendar_and_grid_edited_dates() {
    assert_eq!(parse(AS_OF, "auto", None), ymd(2026, 9, 16));
}
