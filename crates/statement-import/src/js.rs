//! String rules of the TypeScript mapper this crate replaces. JavaScript's
//! whitespace, trimming and number reading differ from Rust's in edge cases,
//! and those differences would change parsed values, so the mapper uses these.

/// Characters JavaScript's `\s` and `String.prototype.trim` treat as space.
/// Rust's `char::is_whitespace` differs: it includes U+0085, excludes U+FEFF.
pub(crate) fn is_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// The regex class matching [`is_space`], for patterns ported from `\s`.
pub(crate) const SPACE_CLASS: &str = r"[\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

/// `String.prototype.trim`.
pub(crate) fn trim(value: &str) -> &str {
    value.trim_matches(is_space)
}

/// JavaScript's `Number(text)` for the text the mapper builds, when finite.
/// The text holds only digits, `.`, `,`, `+`, `-` and an `e` exponent, where
/// Rust's float grammar agrees with JavaScript's.
pub(crate) fn number(text: &str) -> Option<f64> {
    let trimmed = trim(text);
    if trimmed.is_empty() {
        // `Number("")` is 0, but every caller treats an empty value as absent.
        return Some(0.0);
    }
    if trimmed
        .chars()
        .any(|c| !(c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E')))
    {
        return None;
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// `toNumber` in the frontend: absent for missing, empty or non-finite.
pub(crate) fn to_number(value: Option<&str>) -> Option<f64> {
    match value {
        None | Some("") => None,
        Some(text) => number(text),
    }
}

pub(crate) fn has_positive_value(value: Option<&str>) -> bool {
    to_number(value).is_some_and(|number| number > 0.0)
}

pub(crate) fn has_non_zero_value(value: Option<&str>) -> bool {
    to_number(value).is_some_and(|number| number != 0.0)
}

/// Truthiness of `toNumber(value)`: present and non-zero.
pub(crate) fn is_truthy_number(value: Option<&str>) -> bool {
    has_non_zero_value(value)
}

/// Upper-cases like `String.prototype.toUpperCase` (full Unicode mapping).
pub(crate) fn upper(value: &str) -> String {
    value.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_javascript_whitespace() {
        assert_eq!(trim("\u{FEFF} a \u{A0}"), "a");
        assert_eq!(trim("\u{85}a"), "\u{85}a");
    }

    #[test]
    fn reads_numbers_like_javascript() {
        assert_eq!(number("5."), Some(5.0));
        assert_eq!(number(".5"), Some(0.5));
        assert_eq!(number("+5"), Some(5.0));
        assert_eq!(number("1e5"), Some(100000.0));
        assert_eq!(number("1e400"), None);
        assert_eq!(number("-+5"), None);
        assert_eq!(number("1,5"), None);
        assert_eq!(number("."), None);
    }
}
