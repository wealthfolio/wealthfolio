//! Number reading, ported from the frontend's `numeric-format.ts` and
//! `parseSignedNumericValue`. The text this produces is what the frontend
//! sent to core, so its value goes into the duplicate key unchanged.

use std::sync::LazyLock;

use regex::Regex;

use crate::js;

/// How a column's decimal separator was resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumericColumnAnalysis {
    /// ".", ",", or "auto" when the column couldn't be resolved.
    pub decimal_separator: String,
}

/// U+2212 MINUS SIGN as a hyphen, after trimming.
fn normalize_minus_sign(value: &str) -> String {
    js::trim(value).replace('\u{2212}', "-")
}

static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{L}$").expect("static pattern"));
static CURRENCY_SYMBOL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\p{Sc}$").expect("static pattern"));

fn is_letter(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    let mut buffer = [0u8; 4];
    LETTER.is_match(c.encode_utf8(&mut buffer))
}

fn is_currency_symbol(c: char) -> bool {
    // `$` is the only currency symbol in ASCII.
    if c.is_ascii() {
        return c == '$';
    }
    let mut buffer = [0u8; 4];
    CURRENCY_SYMBOL.is_match(c.encode_utf8(&mut buffer))
}

static TRAILING_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"([0-9.,]){space}*\p{{Sc}}*{space}*\p{{L}}{{1,3}}\.?$",
        space = js::SPACE_CLASS
    ))
    .expect("static pattern")
});

/// `stripCurrencyLabel`: drops a currency label around a number ("US$1,500",
/// "Rs. 1,500", "1,500 usd"). A dot after one or two letters ends an
/// abbreviation; after a three-letter code it can start the decimals.
pub(crate) fn strip_currency_label(value: &str) -> String {
    let trimmed = js::trim(value);
    let leading = strip_leading_label(trimmed);
    TRAILING_LABEL.replace(&leading, "$1").into_owned()
}

/// The first replacement of `stripCurrencyLabel`:
/// `^([+-]?)\s*\p{Sc}*\s*(?:(?:\p{L}{1,2}\.?|\p{L}{3}(?:\.(?=\s|\d+[.,]\d))?)\s*)?\p{Sc}*\s*(?=[+-]?[\d.,])`
/// → `$1`. Written out because the pattern needs lookaheads; the alternatives
/// are tried in the order a backtracking engine tries them.
fn strip_leading_label(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let skip = |mut i: usize, predicate: &dyn Fn(char) -> bool| {
        while i < chars.len() && predicate(chars[i]) {
            i += 1;
        }
        i
    };
    let space = |c: char| js::is_space(c);
    let symbol = |c: char| is_currency_symbol(c);
    let number_ahead = |i: usize| {
        let mut j = i;
        if matches!(chars.get(j), Some('+' | '-')) {
            j += 1;
        }
        matches!(chars.get(j), Some(c) if c.is_ascii_digit() || *c == '.' || *c == ',')
    };
    // `\.(?=\s|\d+[.,]\d)`
    let dot_starts_decimals = |i: usize| {
        if chars.get(i) != Some(&'.') {
            return false;
        }
        match chars.get(i + 1) {
            Some(c) if js::is_space(*c) => true,
            Some(c) if c.is_ascii_digit() => {
                let end = skip(i + 1, &|c: char| c.is_ascii_digit());
                matches!(chars.get(end), Some('.' | ','))
                    && chars.get(end + 1).is_some_and(char::is_ascii_digit)
            }
            _ => false,
        }
    };
    // After the label: `\s*\p{Sc}*\s*` and the lookahead.
    let finish = |i: usize| {
        let i = skip(i, &space);
        let i = skip(i, &symbol);
        let i = skip(i, &space);
        number_ahead(i).then_some(i)
    };

    let try_from = |start: usize| -> Option<usize> {
        let i = skip(start, &space);
        let i = skip(i, &symbol);
        let i = skip(i, &space);
        // `\p{L}{1,2}\.?`, longest first.
        for letters in [2usize, 1] {
            if (0..letters).all(|k| chars.get(i + k).is_some_and(|c| is_letter(*c))) {
                let after = i + letters;
                if chars.get(after) == Some(&'.') {
                    if let Some(end) = finish(after + 1) {
                        return Some(end);
                    }
                }
                if let Some(end) = finish(after) {
                    return Some(end);
                }
            }
        }
        // `\p{L}{3}(?:\.(?=…))?`
        if (0..3).all(|k| chars.get(i + k).is_some_and(|c| is_letter(*c))) {
            let after = i + 3;
            if dot_starts_decimals(after) {
                if let Some(end) = finish(after + 1) {
                    return Some(end);
                }
            }
            if let Some(end) = finish(after) {
                return Some(end);
            }
        }
        // No label.
        finish(i)
    };

    let has_sign = matches!(chars.first(), Some('+' | '-'));
    if has_sign {
        if let Some(end) = try_from(1) {
            let mut out = String::new();
            out.push(chars[0]);
            out.extend(&chars[end..]);
            return out;
        }
    }
    if let Some(end) = try_from(0) {
        return chars[end..].iter().collect();
    }
    value.to_string()
}

fn remove_symbols_and_spaces(value: &str) -> String {
    value
        .chars()
        .filter(|c| !(is_currency_symbol(*c) || js::is_space(*c)))
        .collect()
}

fn unwrap_parentheses(value: &str) -> Option<&str> {
    value.strip_prefix('(').and_then(|v| v.strip_suffix(')'))
}

static WELL_FORMED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[+-]?([0-9.,]+)(?:[eE][+-]?[0-9]+)?$").expect("static pattern"));
static COMMA_GROUPED_DOT_DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}(,[0-9]{3})+\.[0-9]+$").expect("static pattern"));
static LAKH_DOT_DECIMAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[0-9]{1,2}(,[0-9]{2})+,[0-9]{3}\.[0-9]+$").expect("static pattern")
});
static DOT_GROUPED_COMMA_DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}(\.[0-9]{3})+,[0-9]+$").expect("static pattern"));
static COMMA_GROUPED_TWICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}(,[0-9]{3}){2,}$").expect("static pattern"));
static LAKH_GROUPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,2}(,[0-9]{2})+,[0-9]{3}$").expect("static pattern"));
static DOT_GROUPED_TWICE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}(\.[0-9]{3}){2,}$").expect("static pattern"));
static SINGLE_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([0-9]*)([.,])([0-9]*)$").expect("static pattern"));
static AMBIGUOUS_GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9]{1,3}[.,][0-9]{3}$").expect("static pattern"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    Dot,
    Comma,
    Ambiguous,
}

/// `classifyNumericFormat`: only well-formed numbers give evidence.
fn classify_numeric_format(value: Option<&str>, thousands_separator: &str) -> Option<Evidence> {
    let value = value.filter(|v| !v.is_empty())?;
    let mut normalized = normalize_minus_sign(value);
    if let Some(inner) = unwrap_parentheses(&normalized) {
        normalized = inner.to_string();
    }
    normalized = remove_symbols_and_spaces(&strip_currency_label(&normalized));
    if let Some(inner) = unwrap_parentheses(&normalized) {
        normalized = strip_currency_label(inner);
    }
    let captures = WELL_FORMED.captures(&normalized)?;
    let mantissa = captures.get(1)?.as_str();
    let allows_grouping = thousands_separator == "auto";

    if mantissa.contains(',') && mantissa.contains('.') {
        if !allows_grouping {
            return None;
        }
        if COMMA_GROUPED_DOT_DECIMAL.is_match(mantissa) || LAKH_DOT_DECIMAL.is_match(mantissa) {
            return Some(Evidence::Dot);
        }
        if DOT_GROUPED_COMMA_DECIMAL.is_match(mantissa) {
            return Some(Evidence::Comma);
        }
        return None;
    }
    if allows_grouping
        && (COMMA_GROUPED_TWICE.is_match(mantissa) || LAKH_GROUPED.is_match(mantissa))
    {
        return Some(Evidence::Dot);
    }
    if allows_grouping && DOT_GROUPED_TWICE.is_match(mantissa) {
        return Some(Evidence::Comma);
    }
    let single = SINGLE_SEPARATOR.captures(mantissa)?;
    if !mantissa.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    if allows_grouping && &single[1] != "0" && AMBIGUOUS_GROUP.is_match(mantissa) {
        return Some(Evidence::Ambiguous);
    }
    Some(if &single[2] == "." {
        Evidence::Dot
    } else {
        Evidence::Comma
    })
}

/// `analyzeNumericColumn`: resolve Auto once per column; an explicit setting
/// always wins.
pub(crate) fn analyze_numeric_column<'a>(
    values: impl IntoIterator<Item = Option<&'a str>>,
    decimal_separator: &str,
    thousands_separator: &str,
) -> NumericColumnAnalysis {
    let resolved = |separator: &str| NumericColumnAnalysis {
        decimal_separator: separator.to_string(),
    };
    if decimal_separator != "auto" {
        return resolved(decimal_separator);
    }
    if thousands_separator == "," {
        return resolved(".");
    }
    if thousands_separator == "." {
        return resolved(",");
    }
    let mut dot = false;
    let mut comma = false;
    for value in values {
        match classify_numeric_format(value, thousands_separator) {
            Some(Evidence::Dot) => dot = true,
            Some(Evidence::Comma) => comma = true,
            _ => {}
        }
    }
    match (dot, comma) {
        (true, false) => resolved("."),
        (false, true) => resolved(","),
        _ => resolved("auto"),
    }
}

/// `resolveNumericDecimalSeparator`: a value's own evidence when its column
/// couldn't be resolved, else the last separator in it.
fn resolve_decimal_separator(
    value: &str,
    decimal_separator: &str,
    thousands_separator: &str,
) -> String {
    let analysis = analyze_numeric_column([Some(value)], decimal_separator, thousands_separator);
    if analysis.decimal_separator != "auto" {
        return analysis.decimal_separator;
    }
    if value.rfind(',').map(|i| i as isize).unwrap_or(-1)
        > value.rfind('.').map(|i| i as isize).unwrap_or(-1)
    {
        ",".to_string()
    } else {
        ".".to_string()
    }
}

static EXPONENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9.,][eE]([+-]?[0-9]+)[^0-9+-]*$").expect("static pattern"));

/// `parseSignedNumericValue`: the number's text, with its sign.
pub(crate) fn parse_signed(
    value: Option<&str>,
    decimal_separator: &str,
    thousands_separator: &str,
) -> Option<String> {
    let value = value?;
    if js::trim(value).is_empty() {
        return None;
    }
    let mut normalized = normalize_minus_sign(value);
    let mut is_negative = false;
    if let Some(inner) = unwrap_parentheses(&normalized) {
        is_negative = true;
        normalized = inner.to_string();
    }
    normalized = strip_currency_label(&normalized);

    let mut mantissa = normalized.as_str();
    let mut exponent = "";
    if let Some(captures) = EXPONENT.captures(&normalized) {
        let whole = captures.get(0)?;
        mantissa = &normalized[..whole.start() + 1];
        exponent = captures.get(1)?.as_str();
    }

    let resolved_decimal =
        resolve_decimal_separator(mantissa, decimal_separator, thousands_separator);
    let mut cleaned: String = mantissa
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '+' | '-'))
        .collect();

    if thousands_separator != "none" && thousands_separator != "auto" {
        cleaned = cleaned.replace(thousands_separator, "");
    } else {
        let default_thousands = if resolved_decimal == "," { "." } else { "," };
        cleaned = cleaned.replace(default_thousands, "");
    }

    let decimal = if resolved_decimal == "," { ',' } else { '.' };
    let mut parts: Vec<&str> = cleaned.split(decimal).collect();
    if parts.len() > 1 {
        let decimal_part = parts.pop().unwrap_or_default();
        cleaned = format!("{}.{}", parts.concat(), decimal_part);
    }

    let mut candidate = cleaned;
    if is_negative && !candidate.is_empty() && !candidate.starts_with('-') {
        candidate = format!("-{candidate}");
    }
    if !exponent.is_empty() {
        candidate = format!("{candidate}e{exponent}");
    }
    if candidate.is_empty() || candidate == "-" || candidate == "+" {
        return None;
    }
    js::number(&candidate)?;
    Some(candidate)
}

/// `parseNumericValue`: the number's text without its sign.
pub(crate) fn parse_unsigned(
    value: Option<&str>,
    decimal_separator: &str,
    thousands_separator: &str,
) -> Option<String> {
    parse_signed(value, decimal_separator, thousands_separator).map(without_sign)
}

/// A [`parse_signed`] result without its sign, as [`parse_unsigned`] reads it.
pub(crate) fn without_sign(candidate: String) -> String {
    match candidate.strip_prefix('-') {
        Some(stripped) => stripped.to_string(),
        None => candidate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(value: &str, decimal: &str, thousands: &str) -> Option<String> {
        parse_signed(Some(value), decimal, thousands)
    }

    #[test]
    fn ascii_shortcuts_agree_with_the_unicode_classes() {
        for byte in 0u8..=127 {
            let c = char::from(byte);
            let mut buffer = [0u8; 4];
            let text = c.encode_utf8(&mut buffer);
            assert_eq!(is_letter(c), LETTER.is_match(text), "{c:?}");
            assert_eq!(
                is_currency_symbol(c),
                CURRENCY_SYMBOL.is_match(text),
                "{c:?}"
            );
        }
    }

    #[test]
    fn strips_currency_labels() {
        assert_eq!(strip_currency_label("US$1,500"), "1,500");
        assert_eq!(strip_currency_label("Rs. 1,500"), "1,500");
        assert_eq!(strip_currency_label("1,500 usd"), "1,500");
        assert_eq!(strip_currency_label("-$12.50"), "-12.50");
        assert_eq!(strip_currency_label("USD.50"), ".50");
        assert_eq!(strip_currency_label("kr. 100"), "100");
        assert_eq!(strip_currency_label("€ 1.234,56"), "1.234,56");
        assert_eq!(strip_currency_label("abc"), "abc");
    }

    #[test]
    fn parses_signed_values() {
        assert_eq!(
            parse("1,234.50", "auto", "auto").as_deref(),
            Some("1234.50")
        );
        assert_eq!(
            parse("1.234,50", "auto", "auto").as_deref(),
            Some("1234.50")
        );
        assert_eq!(parse("(5.00)", "auto", "auto").as_deref(), Some("-5.00"));
        assert_eq!(parse("\u{2212}3", "auto", "auto").as_deref(), Some("-3"));
        assert_eq!(parse("1.5e3", "auto", "auto").as_deref(), Some("1.5e3"));
        assert_eq!(parse("$-12.5", "auto", "auto").as_deref(), Some("-12.5"));
        assert_eq!(parse("1 234,5", ",", " ").as_deref(), Some("1234.5"));
        assert_eq!(parse("abc", "auto", "auto"), None);
        assert_eq!(parse("", "auto", "auto"), None);
        assert_eq!(parse("-", "auto", "auto"), None);
    }

    #[test]
    fn resolves_a_column_once() {
        let analysis = analyze_numeric_column([Some("1,234"), Some("2,5")], "auto", "auto");
        assert_eq!(analysis.decimal_separator, ",");
        let analysis = analyze_numeric_column([Some("1,234")], "auto", "auto");
        assert_eq!(analysis.decimal_separator, "auto");
        let analysis = analyze_numeric_column([Some("1.5"), Some("2,5")], "auto", "auto");
        assert_eq!(analysis.decimal_separator, "auto");
    }
}
