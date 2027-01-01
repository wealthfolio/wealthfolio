//! Date reading, ported from the frontend's `parseDateValue`, `tryParseDate`
//! and `detectDateOrder`, and the parts of date-fns 4 (`parse`, `parseISO`)
//! they rely on.
//!
//! A date's value goes into core's duplicate key, so this module reproduces
//! date-fns's behaviour, quirks included, rather than improving on it. Where
//! JavaScript works on a local `Date`, this module works on wall-clock fields
//! ([`StatementDate::Local`]); core places them in the device's timezone. Unlike
//! a `Date`, it tells a day without a time ([`StatementDate::Day`]) from
//! midnight.
//!
//! Not ported: date-fns tokens no built-in format uses (eras, quarters, weeks,
//! day of year, ordinals, `K`/`k`/`b`/`B` hours, timestamps `t`/`T`, the
//! localized `P`/`p` formats). A custom template format that uses one falls
//! through to auto-detection, as a format date-fns rejects does today.

use std::sync::LazyLock;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Utc};
use regex::Regex;

use crate::js;
use crate::StatementDate;

/// Field order of a purely numeric date such as "03/08/2026".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateOrder {
    Dmy,
    Mdy,
}

/// The date presets the mapping screen offers, as date-fns patterns. `auto`
/// and `ISO8601` have none; any other value is a custom date-fns pattern.
fn preset_pattern(format: &str) -> Option<Option<&'static str>> {
    let pattern = match format {
        "auto" | "ISO8601" => None,
        "YYYY-MM-DD" => Some("yyyy-MM-dd"),
        "DD/MM/YYYY" => Some("dd/MM/yyyy"),
        "MM/DD/YYYY" => Some("MM/dd/yyyy"),
        "DD.MM.YYYY" => Some("dd.MM.yyyy"),
        "DD-MM-YYYY" => Some("dd-MM-yyyy"),
        "MM-DD-YYYY" => Some("MM-dd-yyyy"),
        "YYYY-MM-DD HH:mm" => Some("yyyy-MM-dd HH:mm"),
        "YYYY-MM-DD HH:mm:ss" => Some("yyyy-MM-dd HH:mm:ss"),
        "DD/MM/YYYY HH:mm" => Some("dd/MM/yyyy HH:mm"),
        "DD/MM/YYYY HH:mm:ss" => Some("dd/MM/yyyy HH:mm:ss"),
        "MM/DD/YYYY HH:mm" => Some("MM/dd/yyyy HH:mm"),
        "MM/DD/YYYY HH:mm:ss" => Some("MM/dd/yyyy HH:mm:ss"),
        "DD.MM.YYYY HH:mm" => Some("dd.MM.yyyy HH:mm"),
        "DD-MM-YYYY HH:mm" => Some("dd-MM-yyyy HH:mm"),
        "MM-DD-YYYY HH:mm" => Some("MM-dd-yyyy HH:mm"),
        "YYYY-MM-DD hh:mm:ss A" => Some("yyyy-MM-dd hh:mm:ss a"),
        "YYYY-MM-DD hh:mm A" => Some("yyyy-MM-dd hh:mm a"),
        "MM/DD/YYYY hh:mm:ss A" => Some("MM/dd/yyyy hh:mm:ss a"),
        "DD/MM/YYYY hh:mm:ss A" => Some("dd/MM/yyyy hh:mm:ss a"),
        "DD/MM/YY" => Some("dd/MM/yy"),
        "MM/DD/YY" => Some("MM/dd/yy"),
        "DD.MM.YY" => Some("dd.MM.yy"),
        "MM.DD.YY" => Some("MM.dd.yy"),
        "DD-MM-YY" => Some("dd-MM-yy"),
        "MM-DD-YY" => Some("MM-dd-yy"),
        _ => return None,
    };
    Some(pattern)
}

/// `getDateFnsPattern`: a preset's pattern, or a custom pattern as typed.
fn date_fns_pattern(format: &str) -> Option<&str> {
    if format.is_empty() || format == "auto" {
        return None;
    }
    match preset_pattern(format) {
        Some(pattern) => pattern,
        None => Some(format),
    }
}

const MONTH_FIRST_NUMERIC_FORMATS: [&str; 9] = [
    "MM/dd/yyyy",
    "M/d/yyyy",
    "MM.dd.yyyy",
    "M.d.yyyy",
    "MM-dd-yyyy",
    "M-d-yyyy",
    "MM/dd/yy",
    "MM.dd.yy",
    "MM-dd-yy",
];

const DAY_FIRST_NUMERIC_FORMATS: [&str; 9] = [
    "dd/MM/yyyy",
    "d/M/yyyy",
    "dd.MM.yyyy",
    "d.M.yyyy",
    "dd-MM-yyyy",
    "d-M-yyyy",
    "dd/MM/yy",
    "dd.MM.yy",
    "dd-MM-yy",
];

/// The historical sequence `auto` keeps when a column gives no evidence.
const AUTO_NUMERIC_FORMATS: [&str; 13] = [
    "MM/dd/yyyy",
    "M/d/yyyy",
    "dd/MM/yyyy",
    "d/M/yyyy",
    "dd.MM.yyyy",
    "d.M.yyyy",
    "dd-MM-yyyy",
    "MM/dd/yy",
    "dd/MM/yy",
    "dd.MM.yy",
    "MM.dd.yy",
    "dd-MM-yy",
    "MM-dd-yy",
];

const LEADING_FORMATS: [&str; 13] = [
    "yyyy-MM-dd'T'HH:mm:ss'Z'",
    "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'",
    "yyyy-MM-dd'T'HH:mm:ss.SSSSSSXXX",
    "yyyy-MM-dd hh:mm:ss a",
    "yyyy-MM-dd hh:mm a",
    "yyyy-MM-dd",
    "yyyyMMdd",
    "yyyy/MM/dd",
    "yyyy.MM.dd",
    "MMM dd yyyy",
    "MMMM dd yyyy",
    "MMM-dd-yyyy",
    "MMMM-dd-yyyy",
];

// The frontend's list also holds "MMM dd FY yyyy", "dd MMM FY yyyy",
// "Qn yyyy" and "yyyy-Qn". date-fns rejects each of them (an unescaped `F` or
// `n`), so none ever matches and they are left out here.
const TRAILING_FORMATS: [&str; 14] = [
    "yyyy年MM月dd日",
    "yyyy년MM월dd일",
    "yyyy年M月d日",
    "MMMM d, yyyy",
    "MMM d, yyyy",
    "d MMM yyyy",
    "dd MMM yyyy",
    "d MMMM yyyy",
    "dd MMMM yyyy",
    "dd-MMM-yyyy",
    "dd-MMM-yy",
    "ddMMMyyyy",
    "dd MMM yy",
    "MMM dd, yy",
];

/// Schwab dates some rows "09/16/2026 as of 09/15/2026"; the first date is read.
static AS_OF_SUFFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i){space}+as{space}+of(?-u:\b)[^\n\r\x{{2028}}\x{{2029}}]*$",
        space = js::SPACE_CLASS
    ))
    .expect("static pattern")
});

/// A cell's date: the trimmed text, and the date read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedDate {
    pub text: String,
    pub date: Option<StatementDate>,
}

/// `parseDateValue`: the configured format first, then ISO for the ISO preset,
/// then auto-detection. `reference` is "now" in the user's timezone, which
/// date-fns uses for two-digit years and for fields a pattern doesn't set.
pub(crate) fn parse_date_value(
    value: Option<&str>,
    date_format: &str,
    order: Option<DateOrder>,
    reference: NaiveDateTime,
) -> ParsedDate {
    let Some(value) = value else {
        return ParsedDate {
            text: String::new(),
            date: None,
        };
    };
    let trimmed = js::trim(value);
    if trimmed.is_empty() {
        return ParsedDate {
            text: String::new(),
            date: None,
        };
    }
    let date_text = AS_OF_SUFFIX.replace(trimmed, "");

    let mut date = date_fns_pattern(date_format)
        .and_then(|pattern| date_fns_parse(&date_text, pattern, reference));
    if date.is_none() && date_format == "ISO8601" {
        date = parse_iso(&date_text);
    }
    if date.is_none() {
        date = try_parse_date(&date_text, order, reference);
    }
    ParsedDate {
        text: trimmed.to_string(),
        date,
    }
}

/// The formats `tryParseDate` tries, in order, for each day/month order:
/// the leading formats, the numeric ones, then the trailing ones. Tokenized
/// once, since every cell of a column tries them.
fn tokenized_patterns<'a>(numeric: impl IntoIterator<Item = &'a str>) -> Vec<Vec<Token>> {
    LEADING_FORMATS
        .iter()
        .copied()
        .chain(numeric)
        .chain(TRAILING_FORMATS.iter().copied())
        .map(tokenize)
        .collect()
}

static AUTO_PATTERNS: LazyLock<Vec<Vec<Token>>> =
    LazyLock::new(|| tokenized_patterns(AUTO_NUMERIC_FORMATS));
static DAY_FIRST_PATTERNS: LazyLock<Vec<Vec<Token>>> = LazyLock::new(|| {
    tokenized_patterns(
        DAY_FIRST_NUMERIC_FORMATS
            .into_iter()
            .chain(MONTH_FIRST_NUMERIC_FORMATS),
    )
});
static MONTH_FIRST_PATTERNS: LazyLock<Vec<Vec<Token>>> = LazyLock::new(|| {
    tokenized_patterns(
        MONTH_FIRST_NUMERIC_FORMATS
            .into_iter()
            .chain(DAY_FIRST_NUMERIC_FORMATS),
    )
});

/// `tryParseDate`: ISO, then the known formats, then a Unix timestamp. Every
/// result must fall in 1900-2100.
fn try_parse_date(
    value: &str,
    order: Option<DateOrder>,
    reference: NaiveDateTime,
) -> Option<StatementDate> {
    if value.is_empty() {
        return None;
    }
    let cleaned = js::upper(js::trim(&collapse_spaces(value)));

    if let Some(date) = parse_iso(&cleaned).filter(is_in_range) {
        return Some(date);
    }

    let patterns: &[Vec<Token>] = match order {
        None => &AUTO_PATTERNS,
        Some(DateOrder::Dmy) => &DAY_FIRST_PATTERNS,
        Some(DateOrder::Mdy) => &MONTH_FIRST_PATTERNS,
    };
    for tokens in patterns {
        if let Some(date) = parse_tokens(&cleaned, tokens, reference).filter(is_in_range) {
            return Some(date);
        }
    }

    // Only a bare number is a timestamp, in seconds or milliseconds.
    if !cleaned.is_empty() && cleaned.chars().all(|c| c.is_ascii_digit()) {
        let number: f64 = cleaned.parse().ok()?;
        let millis = if number > 1_000_000_000_000.0 {
            number
        } else {
            number * 1000.0
        };
        if millis.abs() <= 8.64e15 {
            let date = Utc.timestamp_millis_opt(millis.trunc() as i64).single()?;
            let date = StatementDate::Instant(date);
            if is_in_range(&date) {
                return Some(date);
            }
        }
    }
    None
}

/// `/\s+/g` → `" "`.
fn collapse_spaces(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_space = false;
    for c in value.chars() {
        if js::is_space(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

/// `isDateInRange`: a year from 1900 to 2100. JavaScript reads the year in
/// the local timezone; for an instant this reads it in UTC, which differs only
/// within hours of 1 January 1900 or 31 December 2100.
fn is_in_range(date: &StatementDate) -> bool {
    let year = match date {
        StatementDate::Day(day) => day.year(),
        StatementDate::Local(local) => local.year(),
        StatementDate::Instant(instant) => instant.year(),
    };
    (1900..=2100).contains(&year)
}

/// Reads the dates of an export that writes midnight on every row as days:
/// such a file holds no times. One row with a time, or one that names an
/// instant, leaves every row as read.
pub(crate) fn midnights_as_days<'a>(dates: impl Iterator<Item = &'a mut StatementDate>) {
    let dates: Vec<&mut StatementDate> = dates.collect();
    let holds_no_time = dates.iter().all(|date| match date {
        StatementDate::Day(_) => true,
        StatementDate::Local(local) => local.time() == NaiveTime::MIN,
        StatementDate::Instant(_) => false,
    });
    if holds_no_time {
        for date in dates {
            if let StatementDate::Local(local) = date {
                *date = StatementDate::Day(local.date());
            }
        }
    }
}

/// `detectDateOrder`: one unambiguous numeric date settles the column.
/// `None` when the column gives no evidence or contradicts itself.
pub(crate) fn detect_date_order<'a>(
    values: impl IntoIterator<Item = &'a str>,
) -> Option<DateOrder> {
    let mut day_first = false;
    let mut month_first = false;
    for value in values {
        let Some((first, second)) = numeric_date_fields(js::trim(value)) else {
            continue;
        };
        if first > 12 && second <= 12 {
            day_first = true;
        } else if second > 12 && first <= 12 {
            month_first = true;
        }
    }
    if day_first == month_first {
        return None;
    }
    Some(if day_first {
        DateOrder::Dmy
    } else {
        DateOrder::Mdy
    })
}

/// `/^(\d{1,2})([/.-])(\d{1,2})\2(\d{4}|\d{2})(?:\D|$)/`: the two leading
/// fields of a numeric date.
fn numeric_date_fields(value: &str) -> Option<(u32, u32)> {
    let bytes = value.as_bytes();
    let digit_run = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let first_len = digit_run(0);
    if !(1..=2).contains(&first_len) {
        return None;
    }
    let separator = *bytes.get(first_len)?;
    if !matches!(separator, b'/' | b'.' | b'-') {
        return None;
    }
    let second_start = first_len + 1;
    let second_len = digit_run(second_start);
    if !(1..=2).contains(&second_len) {
        return None;
    }
    let second_separator = second_start + second_len;
    if bytes.get(second_separator) != Some(&separator) {
        return None;
    }
    let year_len = digit_run(second_separator + 1);
    if year_len != 2 && year_len != 4 {
        return None;
    }
    let first = value[..first_len].parse().ok()?;
    let second = value[second_start..second_separator].parse().ok()?;
    Some((first, second))
}

// ---------------------------------------------------------------------------
// date-fns `parse`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Field(char, usize),
    Literal(String),
    /// A token date-fns either rejects or this port doesn't read.
    Unsupported,
}

/// date-fns's `formattingTokensRegExp`:
/// `/[yYQqMLwIdDecihHKkms]o|(\w)\1*|''|'(''|[^'])+('|$)|./g`.
fn tokenize(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if "yYQqMLwIdDecihHKkms".contains(c) && chars.get(i + 1) == Some(&'o') {
            tokens.push(Token::Unsupported);
            i += 2;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == '_' {
            let mut len = 1;
            while chars.get(i + len) == Some(&c) {
                len += 1;
            }
            i += len;
            if c.is_ascii_alphabetic() {
                tokens.push(match c {
                    'y' | 'M' | 'd' | 'E' | 'a' | 'h' | 'H' | 'm' | 's' | 'S' | 'X' | 'x' => {
                        Token::Field(c, len)
                    }
                    _ => Token::Unsupported,
                });
            } else {
                // Digits and `_` are matched as text, one character per token.
                for _ in 0..len {
                    tokens.push(Token::Literal(c.to_string()));
                }
            }
            continue;
        }
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                tokens.push(Token::Literal("'".to_string()));
                i += 2;
                continue;
            }
            // `'(''|[^'])+('|$)`, then `cleanEscapedString`.
            let mut j = i + 1;
            let mut text = String::new();
            loop {
                match chars.get(j) {
                    None => break,
                    Some('\'') if chars.get(j + 1) == Some(&'\'') => {
                        text.push('\'');
                        j += 2;
                    }
                    Some('\'') => {
                        j += 1;
                        break;
                    }
                    Some(other) => {
                        text.push(*other);
                        j += 1;
                    }
                }
            }
            if j == i + 1 {
                // A lone quote: `.` matches it and it cleans to nothing.
                i += 1;
                continue;
            }
            tokens.push(Token::Literal(text));
            i = j;
            continue;
        }
        if !matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            tokens.push(Token::Literal(c.to_string()));
        }
        i += 1;
    }
    tokens
}

/// Tokens a field can't share a pattern with (date-fns `incompatibleTokens`).
/// A field's own letter is always incompatible with itself.
fn incompatible_tokens(field: char) -> &'static str {
    match field {
        'y' => "YRuwIiectT",
        'M' => "YRqQLwIDiectT",
        'd' => "YRqQwIDiectT",
        'E' => "DiectT",
        'a' => "bBHktT",
        'h' => "HKktT",
        'H' => "abhKktT",
        'm' | 's' | 'S' => "tT",
        'X' => "tTx",
        'x' => "tTX",
        _ => "",
    }
}

#[derive(Debug, Clone, Copy)]
enum Setter {
    Year {
        year: i64,
        two_digit: bool,
    },
    Month(i64),
    Date(i64),
    /// A weekday name: matched, then overridden by the day of month.
    Weekday,
    DayPeriod(u32),
    Hour23(i64),
    Hour12(i64),
    Minute(i64),
    Second(i64),
    Millisecond(i64),
    Offset(i64),
}

impl Setter {
    fn priority(self) -> (i32, i32) {
        match self {
            Self::Year { .. } => (130, 0),
            Self::Month(_) => (110, 0),
            Self::Date(_) => (90, 1),
            Self::Weekday => (90, 0),
            Self::DayPeriod(_) => (80, 0),
            Self::Hour23(_) | Self::Hour12(_) => (70, 0),
            Self::Minute(_) => (60, 0),
            Self::Second(_) => (50, 0),
            Self::Millisecond(_) => (30, 0),
            Self::Offset(_) => (10, 0),
        }
    }
}

/// The local `Date` date-fns mutates.
#[derive(Debug, Clone, Copy)]
struct Fields {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millisecond: u32,
}

fn is_leap_year(year: i64) -> bool {
    year % 400 == 0 || (year % 4 == 0 && year % 100 != 0)
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        3 | 5 | 8 | 10 => 30,
        _ => 31,
    }
}

fn normalize_two_digit_year(two_digit_year: i64, current_year: i64) -> i64 {
    let is_common_era = current_year > 0;
    let abs_current_year = if is_common_era {
        current_year
    } else {
        1 - current_year
    };
    let result = if abs_current_year <= 50 {
        if two_digit_year == 0 {
            100
        } else {
            two_digit_year
        }
    } else {
        let range_end = abs_current_year + 50;
        let range_end_century = (range_end / 100) * 100;
        let is_previous_century = two_digit_year >= range_end % 100;
        two_digit_year + range_end_century - if is_previous_century { 100 } else { 0 }
    };
    if is_common_era {
        result
    } else {
        1 - result
    }
}

/// date-fns `parse(value, pattern, reference)` with the en-US locale.
fn date_fns_parse(value: &str, pattern: &str, reference: NaiveDateTime) -> Option<StatementDate> {
    if pattern.is_empty() {
        return None;
    }
    parse_tokens(value, &tokenize(pattern), reference)
}

/// [`date_fns_parse`] with the pattern already tokenized.
fn parse_tokens(value: &str, tokens: &[Token], reference: NaiveDateTime) -> Option<StatementDate> {
    let mut rest = value;
    let mut setters: Vec<Setter> = Vec::new();
    let mut used: Vec<char> = Vec::new();
    let mut has_date_of_month = false;

    for token in tokens {
        match *token {
            Token::Unsupported => return None,
            Token::Literal(ref text) => {
                rest = rest.strip_prefix(text.as_str())?;
            }
            Token::Field(field, len) => {
                let incompatible = incompatible_tokens(field);
                if used
                    .iter()
                    .any(|u| *u == field || incompatible.contains(*u))
                {
                    // date-fns throws; the caller treats it as no match.
                    return None;
                }
                used.push(field);
                let (setter, remaining) = parse_field(field, len, rest)?;
                if matches!(setter, Setter::Date(_)) {
                    has_date_of_month = true;
                }
                setters.push(setter);
                rest = remaining;
            }
        }
    }
    if rest.chars().any(|c| !js::is_space(c)) {
        return None;
    }
    if setters.iter().any(|s| matches!(s, Setter::Weekday)) && !has_date_of_month {
        // Setting a weekday alone isn't ported.
        return None;
    }

    // One setter per priority: the highest sub-priority, then the first.
    let mut ordered: Vec<Setter> = Vec::new();
    let mut priorities: Vec<i32> = setters.iter().map(|s| s.priority().0).collect();
    priorities.sort_by(|a, b| b.cmp(a));
    priorities.dedup();
    for priority in priorities {
        let mut best: Option<Setter> = None;
        for setter in setters.iter().filter(|s| s.priority().0 == priority) {
            if best.is_none_or(|b| setter.priority().1 > b.priority().1) {
                best = Some(*setter);
            }
        }
        if let Some(best) = best {
            ordered.push(best);
        }
    }

    let mut fields = Fields {
        year: i64::from(reference.year()),
        month: reference.month0(),
        day: reference.day(),
        hour: reference.hour(),
        minute: reference.minute(),
        second: reference.second(),
        millisecond: reference.nanosecond() / 1_000_000,
    };
    let mut offset: Option<i64> = None;
    for setter in ordered {
        match setter {
            Setter::Year { year, two_digit } => {
                if !(two_digit || year > 0) {
                    return None;
                }
                fields.year = if two_digit {
                    normalize_two_digit_year(year, fields.year)
                } else {
                    year
                };
                fields.month = 0;
                fields.day = 1;
                fields.hour = 0;
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Month(month) => {
                if !(0..=11).contains(&month) {
                    return None;
                }
                fields.month = month as u32;
                fields.day = 1;
                fields.hour = 0;
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Date(day) => {
                if day < 1 || day > i64::from(days_in_month(fields.year, fields.month)) {
                    return None;
                }
                fields.day = day as u32;
                fields.hour = 0;
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Weekday => {}
            Setter::DayPeriod(hours) => {
                fields.hour = hours;
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Hour23(hour) => {
                if !(0..=23).contains(&hour) {
                    return None;
                }
                fields.hour = hour as u32;
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Hour12(hour) => {
                if !(1..=12).contains(&hour) {
                    return None;
                }
                let is_pm = fields.hour >= 12;
                fields.hour = if is_pm && hour < 12 {
                    hour as u32 + 12
                } else if !is_pm && hour == 12 {
                    0
                } else {
                    hour as u32
                };
                fields.minute = 0;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Minute(minute) => {
                if !(0..=59).contains(&minute) {
                    return None;
                }
                fields.minute = minute as u32;
                fields.second = 0;
                fields.millisecond = 0;
            }
            Setter::Second(second) => {
                if !(0..=59).contains(&second) {
                    return None;
                }
                fields.second = second as u32;
                fields.millisecond = 0;
            }
            Setter::Millisecond(millisecond) => {
                fields.millisecond = millisecond as u32;
            }
            Setter::Offset(millis) => offset = Some(millis),
        }
    }

    let year = i32::try_from(fields.year).ok()?;
    let date = NaiveDate::from_ymd_opt(year, fields.month + 1, fields.day)?;
    let time = NaiveTime::from_hms_milli_opt(
        fields.hour,
        fields.minute,
        fields.second,
        fields.millisecond,
    )?;
    let local = NaiveDateTime::new(date, time);
    // Without a year, month or day the time comes from `reference`.
    let sets_day = used.iter().any(|field| matches!(field, 'y' | 'M' | 'd'));
    let sets_time = used
        .iter()
        .any(|field| matches!(field, 'a' | 'h' | 'H' | 'm' | 's' | 'S'));
    Some(match offset {
        None if sets_day && !sets_time => StatementDate::Day(date),
        None => StatementDate::Local(local),
        Some(millis) => {
            StatementDate::Instant(Utc.from_utc_datetime(&(local - Duration::milliseconds(millis))))
        }
    })
}

static MONTH_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:1[0-2]|0?[0-9])").expect("static pattern"));
static DATE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:3[0-1]|[0-2]?[0-9])").expect("static pattern"));
static HOUR23_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:2[0-3]|[0-1]?[0-9])").expect("static pattern"));
static HOUR12_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:1[0-2]|0?[0-9])").expect("static pattern"));
static SEXAGESIMAL_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-5]?[0-9]").expect("static pattern"));

fn parse_with(regex: &Regex, text: &str) -> Option<(i64, usize)> {
    let found = regex.find(text)?;
    Some((parse_int(found.as_str()), found.end()))
}

/// `parseNDigits(n)`: one to `n` digits.
fn parse_digits(n: usize, text: &str) -> Option<(i64, usize)> {
    let len = text.bytes().take(n).take_while(u8::is_ascii_digit).count();
    if len == 0 {
        return None;
    }
    Some((parse_int(&text[..len]), len))
}

fn parse_int(digits: &str) -> i64 {
    digits.bytes().fold(0i64, |acc, d| {
        acc.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    })
}

fn parse_field(field: char, len: usize, text: &str) -> Option<(Setter, &str)> {
    let (setter, consumed) = match field {
        'y' => {
            let (year, consumed) = match len {
                1 => parse_digits(4, text)?,
                _ => parse_digits(len, text)?,
            };
            (
                Setter::Year {
                    year,
                    two_digit: len == 2,
                },
                consumed,
            )
        }
        'M' => match len {
            1 => parse_with(&MONTH_NUMBER, text).map(|(v, c)| (Setter::Month(v - 1), c))?,
            2 => parse_digits(2, text).map(|(v, c)| (Setter::Month(v - 1), c))?,
            3 => {
                let (month, consumed) = match_month(text, MonthWidth::Abbreviated)
                    .or_else(|| match_month(text, MonthWidth::Narrow))?;
                (Setter::Month(month), consumed)
            }
            5 => {
                let (month, consumed) = match_month(text, MonthWidth::Narrow)?;
                (Setter::Month(month), consumed)
            }
            _ => {
                let (month, consumed) = match_month(text, MonthWidth::Wide)
                    .or_else(|| match_month(text, MonthWidth::Abbreviated))
                    .or_else(|| match_month(text, MonthWidth::Narrow))?;
                (Setter::Month(month), consumed)
            }
        },
        'd' => match len {
            1 => parse_with(&DATE_NUMBER, text).map(|(v, c)| (Setter::Date(v), c))?,
            _ => parse_digits(len, text).map(|(v, c)| (Setter::Date(v), c))?,
        },
        'E' => (Setter::Weekday, match_weekday(text, len)?),
        'a' => {
            let (hours, consumed) = match len {
                5 => match_day_period(text, true)?,
                _ => match_day_period(text, false).or_else(|| match_day_period(text, true))?,
            };
            (Setter::DayPeriod(hours), consumed)
        }
        'H' => match len {
            1 => parse_with(&HOUR23_NUMBER, text).map(|(v, c)| (Setter::Hour23(v), c))?,
            _ => parse_digits(len, text).map(|(v, c)| (Setter::Hour23(v), c))?,
        },
        'h' => match len {
            1 => parse_with(&HOUR12_NUMBER, text).map(|(v, c)| (Setter::Hour12(v), c))?,
            _ => parse_digits(len, text).map(|(v, c)| (Setter::Hour12(v), c))?,
        },
        'm' => match len {
            1 => parse_with(&SEXAGESIMAL_NUMBER, text).map(|(v, c)| (Setter::Minute(v), c))?,
            _ => parse_digits(len, text).map(|(v, c)| (Setter::Minute(v), c))?,
        },
        's' => match len {
            1 => parse_with(&SEXAGESIMAL_NUMBER, text).map(|(v, c)| (Setter::Second(v), c))?,
            _ => parse_digits(len, text).map(|(v, c)| (Setter::Second(v), c))?,
        },
        'S' => {
            let (value, consumed) = parse_digits(len, text)?;
            // Math.trunc(value * 10 ** (3 - len))
            let millis = (value as f64 * 10f64.powi(3 - len as i32)).trunc() as i64;
            (Setter::Millisecond(millis), consumed)
        }
        'X' | 'x' => {
            let (millis, consumed) = parse_offset(len, text)?;
            (Setter::Offset(millis), consumed)
        }
        _ => return None,
    };
    Some((setter, &text[consumed..]))
}

#[derive(Clone, Copy)]
enum MonthWidth {
    Narrow,
    Abbreviated,
    Wide,
}

const MONTHS_WIDE: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Case-insensitive ASCII prefix test; returns the prefix's byte length.
fn starts_with_ci(text: &str, prefix: &str) -> Option<usize> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then_some(prefix.len())
}

/// en-US `match.month`: the matched text, then its index by the parse
/// patterns (`narrow` for the narrow width, `any` otherwise).
fn match_month(text: &str, width: MonthWidth) -> Option<(i64, usize)> {
    let matched = match width {
        MonthWidth::Narrow => text
            .chars()
            .next()
            .filter(|c| "jfmasondJFMASOND".contains(*c))
            .map(|_| 1)?,
        MonthWidth::Abbreviated => MONTHS_WIDE
            .iter()
            .find_map(|month| starts_with_ci(text, &month[..3]))?,
        MonthWidth::Wide => MONTHS_WIDE
            .iter()
            .find_map(|month| starts_with_ci(text, month))?,
    };
    let matched_text = &text[..matched];
    let index = match width {
        MonthWidth::Narrow => ["j", "f", "m", "a", "m", "j", "j", "a", "s", "o", "n", "d"]
            .iter()
            .position(|p| starts_with_ci(matched_text, p).is_some())?,
        _ => [
            "ja", "f", "mar", "ap", "may", "jun", "jul", "au", "s", "o", "n", "d",
        ]
        .iter()
        .position(|p| starts_with_ci(matched_text, p).is_some())?,
    };
    Some((index as i64, matched))
}

/// en-US `match.day`, for its length only: the weekday is overridden.
fn match_weekday(text: &str, len: usize) -> Option<usize> {
    const WIDE: [&str; 7] = [
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];
    let abbreviated = || WIDE.iter().find_map(|d| starts_with_ci(text, &d[..3]));
    let short = || WIDE.iter().find_map(|d| starts_with_ci(text, &d[..2]));
    let narrow = || {
        text.chars()
            .next()
            .filter(|c| "smtwfSMTWF".contains(*c))
            .map(|_| 1)
    };
    let wide = || WIDE.iter().find_map(|d| starts_with_ci(text, d));
    match len {
        1..=3 => abbreviated().or_else(short).or_else(narrow),
        5 => narrow(),
        6 => short().or_else(narrow),
        _ => wide().or_else(abbreviated).or_else(short).or_else(narrow),
    }
}

/// en-US `match.dayPeriod`: the `any` or `narrow` match pattern, then the
/// `any` parse patterns, as hours.
fn match_day_period(text: &str, narrow: bool) -> Option<(u32, usize)> {
    let phrase = || {
        let after = starts_with_ci(text, "in the ").or_else(|| starts_with_ci(text, "at "))?;
        let rest = &text[after..];
        ["morning", "afternoon", "evening", "night"]
            .iter()
            .find_map(|word| starts_with_ci(rest, word))
            .map(|len| after + len)
    };
    let matched = if narrow {
        starts_with_ci(text, "a")
            .or_else(|| starts_with_ci(text, "p"))
            .or_else(|| starts_with_ci(text, "mi"))
            .or_else(|| starts_with_ci(text, "n"))
            .or_else(phrase)?
    } else {
        meridiem(text)
            .or_else(|| starts_with_ci(text, "midnight"))
            .or_else(|| starts_with_ci(text, "noon"))
            .or_else(phrase)?
    };
    let lower = text[..matched].to_ascii_lowercase();
    let hours = if lower.starts_with('a') {
        0
    } else if lower.starts_with('p') {
        12
    } else if lower.starts_with("mi") {
        0
    } else if lower.starts_with("no") {
        12
    } else if lower.contains("morning") {
        4
    } else if lower.contains("afternoon") {
        12
    } else if lower.contains("evening") {
        17
    } else {
        0
    };
    Some((hours, matched))
}

/// `[ap]\.?\s?m\.?`, case-insensitive.
fn meridiem(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().peekable();
    let (_, first) = chars.next()?;
    if !matches!(first.to_ascii_lowercase(), 'a' | 'p') {
        return None;
    }
    if chars.peek().is_some_and(|(_, c)| *c == '.') {
        chars.next();
    }
    if chars.peek().is_some_and(|(_, c)| js::is_space(*c)) {
        chars.next();
    }
    let (_, m) = chars.next()?;
    if !m.eq_ignore_ascii_case(&'m') {
        return None;
    }
    let mut end = chars.peek().map_or(text.len(), |(i, _)| *i);
    if chars.peek().is_some_and(|(_, c)| *c == '.') {
        chars.next();
        end = chars.peek().map_or(text.len(), |(i, _)| *i);
    }
    Some(end)
}

/// date-fns `parseTimezonePattern` for the `X`/`x` widths. Its patterns are
/// `^(sign)(hh)(mm)…|Z`: the `Z` alternative isn't anchored, and when it
/// matches the first character is dropped wherever the `Z` was.
fn parse_offset(len: usize, text: &str) -> Option<(i64, usize)> {
    let bytes = text.as_bytes();
    let two_digits = |at: usize| -> Option<i64> {
        let pair = bytes.get(at..at + 2)?;
        pair.iter()
            .all(u8::is_ascii_digit)
            .then(|| i64::from(pair[0] - b'0') * 10 + i64::from(pair[1] - b'0'))
    };
    let signed = || -> Option<(i64, usize)> {
        let sign = match bytes.first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let hours = two_digits(1)?;
        let (minutes, seconds, end) = match len {
            // basicOptionalMinutes
            1 => match two_digits(3) {
                Some(minutes) => (minutes, 0, 5),
                None => (0, 0, 3),
            },
            // basic
            2 => (two_digits(3)?, 0, 5),
            // basicOptionalSeconds
            4 => {
                let minutes = two_digits(3)?;
                match two_digits(5) {
                    Some(seconds) => (minutes, seconds, 7),
                    None => (minutes, 0, 5),
                }
            }
            // extendedOptionalSeconds
            5 => {
                if bytes.get(3) != Some(&b':') {
                    return None;
                }
                let minutes = two_digits(4)?;
                if bytes.get(6) == Some(&b':') {
                    if let Some(seconds) = two_digits(7) {
                        return Some((
                            sign * (hours * 3_600_000 + minutes * 60_000 + seconds * 1000),
                            9,
                        ));
                    }
                }
                (minutes, 0, 6)
            }
            // extended
            _ => {
                if bytes.get(3) != Some(&b':') {
                    return None;
                }
                (two_digits(4)?, 0, 6)
            }
        };
        Some((
            sign * (hours * 3_600_000 + minutes * 60_000 + seconds * 1000),
            end,
        ))
    };
    if let Some(found) = signed() {
        return Some(found);
    }
    if text.contains('Z') {
        let first = text.chars().next()?;
        return Some((0, first.len_utf8()));
    }
    None
}

// ---------------------------------------------------------------------------
// date-fns `parseISO`
// ---------------------------------------------------------------------------

static ISO_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:([0-9]{4}|[+-][0-9]{6})|([0-9]{2}|[+-][0-9]{4})$)").expect("static pattern")
});
static ISO_DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^-?(?:([0-9]{3})|([0-9]{2})(?:-?([0-9]{2}))?|W([0-9]{2})(?:-?([0-9]))?|)$")
        .expect("static pattern")
});
static ISO_TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([0-9]{2}(?:[.,][0-9]*)?)(?::?([0-9]{2}(?:[.,][0-9]*)?))?(?::?([0-9]{2}(?:[.,][0-9]*)?))?$",
    )
    .expect("static pattern")
});
static ISO_ZONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([+-])([0-9]{2})(?::?([0-9]{2}))?$").expect("static pattern"));

/// date-fns `parseISO` with two additional year digits.
pub(crate) fn parse_iso(value: &str) -> Option<StatementDate> {
    let parts: Vec<&str> = value.split(['T', ' ']).collect();
    if parts.len() > 2 || parts[0].contains(':') {
        return None;
    }
    let mut date_part = parts[0];
    let mut time_part = parts.get(1).copied().unwrap_or("");
    if date_part.contains(['Z', 'z']) {
        let end = value.find(['Z', 'z', ' ']).unwrap_or(value.len());
        date_part = &value[..end];
        time_part = &value[end..];
    }
    let (time_text, zone_text) = if time_part.is_empty() {
        ("", None)
    } else {
        // `/([Z+-].*)$/`; `.` stops at a line break.
        match time_part.find(['Z', '+', '-']) {
            Some(at) if !time_part[at..].contains(['\n', '\r', '\u{2028}', '\u{2029}']) => {
                (&time_part[..at], Some(&time_part[at..]))
            }
            _ => (time_part, None),
        }
    };

    let captures = ISO_YEAR.captures(date_part)?;
    let (year, year_len) = if let Some(year) = captures.get(1) {
        (parse_signed(year.as_str())?, year.as_str().len())
    } else {
        let century = captures.get(2)?;
        (
            parse_signed(century.as_str())? * 100,
            century.as_str().len(),
        )
    };
    let date = parse_iso_date(&date_part[year_len..], year)?;

    // `if (dateStrings.time)`: an empty time string, as in "2024-05-01Z", is midnight.
    let millis = if time_text.is_empty() {
        0.0
    } else {
        parse_iso_time(time_text)?
    };

    let midnight = date.and_hms_opt(0, 0, 0)?;
    match zone_text {
        Some(zone) => {
            let offset = parse_iso_zone(zone)?;
            let total = (millis + offset as f64).trunc() as i64;
            Some(StatementDate::Instant(Utc.from_utc_datetime(
                &(midnight + Duration::milliseconds(total)),
            )))
        }
        None if time_text.is_empty() => Some(StatementDate::Day(date)),
        None => Some(StatementDate::Local(
            midnight + Duration::milliseconds(millis.trunc() as i64),
        )),
    }
}

fn parse_signed(text: &str) -> Option<i64> {
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => (1, text),
    };
    Some(sign * digits.parse::<i64>().ok()?)
}

fn parse_iso_date(text: &str, year: i64) -> Option<NaiveDate> {
    let captures = ISO_DATE.captures(text)?;
    let unit = |index: usize| -> i64 {
        captures
            .get(index)
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .unwrap_or(1)
    };
    let year32 = i32::try_from(year).ok()?;
    if captures.get(4).is_some() {
        let week = unit(4);
        let day_of_week = unit(5) - 1;
        if !(1..=53).contains(&week) || !(0..=6).contains(&day_of_week) {
            return None;
        }
        let fourth = NaiveDate::from_ymd_opt(year32, 1, 4)?;
        let fourth_day = i64::from(fourth.weekday().num_days_from_sunday());
        let fourth_day = if fourth_day == 0 { 7 } else { fourth_day };
        let diff = (week - 1) * 7 + day_of_week + 1 - fourth_day;
        return fourth.checked_add_signed(Duration::days(diff));
    }
    let day_of_year = unit(1);
    let month = unit(2) - 1;
    let day = unit(3);
    let leap = is_leap_year(year);
    if !(0..=11).contains(&month) || day < 1 || day > i64::from(days_in_month(year, month as u32)) {
        return None;
    }
    if day_of_year < 1 || day_of_year > if leap { 366 } else { 365 } {
        return None;
    }
    let first = NaiveDate::from_ymd_opt(year32, month as u32 + 1, 1)?;
    first.checked_add_signed(Duration::days(day_of_year.max(day) - 1))
}

/// Milliseconds since midnight, as date-fns computes them (fractions kept).
fn parse_iso_time(text: &str) -> Option<f64> {
    let captures = ISO_TIME.captures(text)?;
    let unit = |index: usize| -> f64 {
        captures
            .get(index)
            .map(|m| parse_float_prefix(&m.as_str().replacen(',', ".", 1)))
            .unwrap_or(0.0)
    };
    let hours = unit(1);
    let minutes = unit(2);
    let seconds = unit(3);
    let valid = if hours == 24.0 {
        minutes == 0.0 && seconds == 0.0
    } else {
        (0.0..60.0).contains(&seconds)
            && (0.0..60.0).contains(&minutes)
            && (0.0..25.0).contains(&hours)
    };
    valid.then_some(hours * 3_600_000.0 + minutes * 60_000.0 + seconds * 1000.0)
}

/// `parseFloat` on text of digits and at most one `.`.
fn parse_float_prefix(text: &str) -> f64 {
    let trimmed = text.trim_end_matches('.');
    trimmed.parse::<f64>().unwrap_or(0.0)
}

/// Offset in milliseconds to add to the wall time to reach UTC.
fn parse_iso_zone(text: &str) -> Option<i64> {
    if text == "Z" {
        return Some(0);
    }
    let Some(captures) = ISO_ZONE.captures(text) else {
        return Some(0);
    };
    let sign = if &captures[1] == "+" { -1 } else { 1 };
    let hours: i64 = captures[2].parse().ok()?;
    let minutes: i64 = captures
        .get(3)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    if !(0..=59).contains(&minutes) {
        return None;
    }
    Some(sign * (hours * 3_600_000 + minutes * 60_000))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 12, 3)
            .unwrap()
            .and_hms_opt(15, 4, 5)
            .unwrap()
    }

    fn local(y: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<StatementDate> {
        Some(StatementDate::Local(
            NaiveDate::from_ymd_opt(y, m, d)
                .unwrap()
                .and_hms_opt(h, mi, s)
                .unwrap(),
        ))
    }

    fn day(y: i32, m: u32, d: u32) -> Option<StatementDate> {
        NaiveDate::from_ymd_opt(y, m, d).map(StatementDate::Day)
    }

    fn instant(text: &str) -> Option<StatementDate> {
        Some(StatementDate::Instant(text.parse().unwrap()))
    }

    fn auto(text: &str) -> Option<StatementDate> {
        parse_date_value(Some(text), "auto", None, reference()).date
    }

    #[test]
    fn reads_iso_days_and_times_and_offsets_as_instants() {
        assert_eq!(auto("2024-05-01"), day(2024, 5, 1));
        assert_eq!(auto("2024-05-01T10:30:00"), local(2024, 5, 1, 10, 30, 0));
        assert_eq!(auto("2024-05-01 10:30"), local(2024, 5, 1, 10, 30, 0));
        assert_eq!(
            auto("2024-05-01T10:30:00Z"),
            instant("2024-05-01T10:30:00Z")
        );
        assert_eq!(
            auto("2024-05-01T10:30:00-04:00"),
            instant("2024-05-01T14:30:00Z")
        );
        assert_eq!(auto("20240501"), day(2024, 5, 1));
        assert_eq!(auto("2024-122"), day(2024, 5, 1));
        assert_eq!(auto("2024-W18-3"), day(2024, 5, 1));
    }

    #[test]
    fn midnight_is_a_time_and_a_date_alone_is_a_day() {
        let midnight = local(2024, 5, 1, 0, 0, 0);
        assert_eq!(auto("2024-05-01 00:00"), midnight);
        assert_eq!(auto("2024-05-01T00:00:00"), midnight);
        for (text, format, expected) in [
            ("01/05/2024", "DD/MM/YYYY", day(2024, 5, 1)),
            ("01/05/2024 00:00", "DD/MM/YYYY HH:mm", midnight),
            ("2024-05-01 12:00 AM", "YYYY-MM-DD hh:mm A", midnight),
        ] {
            let parsed = parse_date_value(Some(text), format, None, reference());
            assert_eq!(parsed.date, expected, "{text}");
        }
    }

    #[test]
    fn a_file_that_writes_midnight_on_every_row_holds_days() {
        let read = |cells: &[&str]| {
            let mut dates: Vec<StatementDate> =
                cells.iter().filter_map(|cell| auto(cell)).collect();
            midnights_as_days(dates.iter_mut());
            dates.into_iter().map(Some).collect::<Vec<_>>()
        };
        assert_eq!(
            read(&["2024-05-01 00:00", "2024-05-02T00:00:00", "2024-05-03"]),
            [day(2024, 5, 1), day(2024, 5, 2), day(2024, 5, 3)]
        );
        // One real time shows that the file writes them, so midnight is one.
        assert_eq!(
            read(&["2024-05-01 00:00", "2024-05-02 14:05"]),
            [local(2024, 5, 1, 0, 0, 0), local(2024, 5, 2, 14, 5, 0)]
        );
        assert_eq!(
            read(&["2024-05-01 00:00", "2024-05-02T00:00:00Z"]),
            [local(2024, 5, 1, 0, 0, 0), instant("2024-05-02T00:00:00Z")]
        );
    }

    #[test]
    fn reads_a_two_digit_century_like_date_fns() {
        assert_eq!(auto("20"), day(2000, 1, 1));
    }

    #[test]
    fn numeric_dates_follow_the_column_order() {
        assert_eq!(auto("05/01/2024"), day(2024, 5, 1));
        assert_eq!(
            parse_date_value(
                Some("05/01/2024"),
                "auto",
                Some(DateOrder::Dmy),
                reference()
            )
            .date,
            day(2024, 1, 5)
        );
        assert_eq!(auto("13/01/2024"), day(2024, 1, 13));
        assert_eq!(auto("01.05.2024"), day(2024, 5, 1));
        assert_eq!(auto("05/01/24"), day(2024, 5, 1));
    }

    #[test]
    fn reads_month_names_and_meridiems() {
        assert_eq!(auto("May 1, 2024"), day(2024, 5, 1));
        assert_eq!(auto("01-MAY-24"), day(2024, 5, 1));
        assert_eq!(auto("1 September 2024"), day(2024, 9, 1));
        assert_eq!(auto("2024-05-01 01:15:00 PM"), local(2024, 5, 1, 13, 15, 0));
        assert_eq!(auto("2024-05-01 12:00 AM"), local(2024, 5, 1, 0, 0, 0));
    }

    #[test]
    fn explicit_formats_skip_the_range_check() {
        assert_eq!(
            parse_date_value(Some("05/01/24"), "MM/DD/YYYY", None, reference()).date,
            day(24, 5, 1)
        );
        assert_eq!(
            parse_date_value(
                Some("01/05/2024 14:30"),
                "DD/MM/YYYY HH:mm",
                None,
                reference()
            )
            .date,
            local(2024, 5, 1, 14, 30, 0)
        );
    }

    #[test]
    fn as_of_suffix_and_unreadable_text() {
        let parsed = parse_date_value(
            Some(" 09/16/2026 as of 09/15/2026 "),
            "auto",
            None,
            reference(),
        );
        assert_eq!(parsed.text, "09/16/2026 as of 09/15/2026");
        assert_eq!(parsed.date, day(2026, 9, 16));
        let parsed = parse_date_value(Some("not a date"), "auto", None, reference());
        assert_eq!(parsed.text, "not a date");
        assert_eq!(parsed.date, None);
    }

    #[test]
    fn unix_timestamps_are_instants() {
        assert_eq!(auto("1700000000"), instant("2023-11-14T22:13:20Z"));
        assert_eq!(auto("1700000000000"), instant("2023-11-14T22:13:20Z"));
    }

    #[test]
    fn detects_column_order() {
        assert_eq!(
            detect_date_order(["13/01/2024", "05/01/2024"]),
            Some(DateOrder::Dmy)
        );
        assert_eq!(detect_date_order(["01/13/2024"]), Some(DateOrder::Mdy));
        assert_eq!(detect_date_order(["01/02/2024"]), None);
        assert_eq!(detect_date_order(["13/01/2024", "01/13/2024"]), None);
        assert_eq!(detect_date_order(["13/01/202"]), None);
    }
}
