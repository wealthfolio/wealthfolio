//! Symbol, instrument-type and subtype rules the column mapper applies to a
//! row, ported from the frontend (`instrument-type.ts`, `validation-utils.ts`,
//! `lib/isin.ts`, `lib/occ-symbol.ts`, `lib/activity-utils.ts`).

use chrono::NaiveDate;

use crate::js;

/// `normalizeInstrumentType`: a CSV label as one of the instrument types the
/// importer supports, or `None`.
pub fn normalize_instrument_type(raw: &str) -> Option<&'static str> {
    let normalized = normalize_token(raw);
    if normalized.is_empty() {
        return None;
    }
    instrument_alias(&normalized).or_else(|| instrument_alias(&normalized.replace('_', "")))
}

fn instrument_alias(token: &str) -> Option<&'static str> {
    Some(match token {
        "EQUITY" | "STOCK" | "ETF" | "MUTUALFUND" | "MUTUAL_FUND" | "INDEX" => "EQUITY",
        "BOND" | "FIXEDINCOME" | "FIXED_INCOME" | "DEBT" => "BOND",
        "OPTION" | "OPT" => "OPTION",
        "CRYPTO" | "CRYPTOCURRENCY" => "CRYPTO",
        "FX" | "FOREX" | "CURRENCY" => "FX",
        "METAL" | "COMMODITY" => "METAL",
        _ => return None,
    })
}

/// trim, `/[\s-]+/g` → `_`, upper-case.
fn normalize_token(raw: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in js::trim(raw).chars() {
        if js::is_space(c) || c == '-' {
            if !in_run {
                out.push('_');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    js::upper(&out)
}

/// `splitInstrumentPrefixedSymbol`: a typed prefix such as `bond:` or
/// `crypto:` gives the instrument type; an unknown prefix stays part of the
/// symbol. `None` for a blank symbol.
pub fn split_instrument_prefixed_symbol(raw: &str) -> Option<(String, Option<&'static str>)> {
    let trimmed = js::trim(raw);
    if trimmed.is_empty() {
        return None;
    }
    let unchanged = || Some((trimmed.to_string(), None));
    // `/^([A-Za-z][A-Za-z0-9_\-\s]{0,20})\s*:\s*(.+)$/`
    let Some((prefix_part, value_part)) = trimmed.split_once(':') else {
        return unchanged();
    };
    let prefix_chars: Vec<char> = prefix_part.chars().collect();
    let allowed =
        |c: &char| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || js::is_space(*c);
    let valid_prefix = prefix_chars
        .first()
        .is_some_and(char::is_ascii_alphabetic)
        && prefix_chars.iter().all(allowed)
        // The group takes at most 21 characters; spaces after it go to `\s*`.
        && prefix_chars.len()
            - prefix_chars.iter().rev().take_while(|c| js::is_space(**c)).count()
            <= 21;
    let value_is_line =
        !value_part.is_empty() && !value_part.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
    if !valid_prefix || !value_is_line {
        return unchanged();
    }
    let Some(kind) = normalize_instrument_type(prefix_part) else {
        return unchanged();
    };
    let symbol = js::trim(value_part);
    if symbol.is_empty() {
        return unchanged();
    }
    Some((symbol.to_string(), Some(kind)))
}

/// `parseIsin`: twelve characters with a valid check digit.
pub(crate) fn is_valid_isin(value: &str) -> bool {
    let upper = js::upper(js::trim(value));
    let bytes = upper.as_bytes();
    if upper.chars().count() != 12 || bytes.len() != 12 {
        return false;
    }
    if !bytes[..2].iter().all(u8::is_ascii_uppercase)
        || !bytes[2..11]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || !bytes[11].is_ascii_digit()
    {
        return false;
    }
    let mut digits = Vec::new();
    for b in &bytes[..11] {
        if b.is_ascii_digit() {
            digits.push(u32::from(b - b'0'));
        } else {
            let value = u32::from(b - b'A') + 10;
            digits.push(value / 10);
            digits.push(value % 10);
        }
    }
    let mut sum = 0;
    for (position, digit) in digits.iter().rev().enumerate() {
        let mut value = *digit;
        if position % 2 == 0 {
            value *= 2;
            if value > 9 {
                value -= 9;
            }
        }
        sum += value;
    }
    (10 - sum % 10) % 10 == u32::from(bytes[11] - b'0')
}

/// `looksLikeIsin`: the ISIN shape, check digit not verified.
fn looks_like_isin(value: &str) -> bool {
    let trimmed = js::trim(value);
    let bytes = trimmed.as_bytes();
    bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_alphabetic)
        && bytes[..11].iter().all(u8::is_ascii_alphanumeric)
        && bytes[11].is_ascii_digit()
}

/// `looksLikeOccSymbol`: `{underlying}{YYMMDD}{C|P}{strike ×1000, 8 digits}`.
pub(crate) fn looks_like_occ_symbol(value: &str) -> bool {
    let chars: Vec<char> = js::trim(value).chars().collect();
    let len = chars.len();
    if !(15..=21).contains(&len) {
        return false;
    }
    let kind = chars[len - 9].to_ascii_uppercase();
    (kind == 'C' || kind == 'P')
        && chars[len - 8..].iter().all(char::is_ascii_digit)
        && chars[len - 15..len - 9].iter().all(char::is_ascii_digit)
}

/// An OCC expiration `YYMMDD` read as 20YY that is a real calendar date.
fn is_valid_occ_expiration(date: &str) -> bool {
    let field = |range: std::ops::Range<usize>| date.get(range).and_then(|s| s.parse::<u32>().ok());
    match (field(0..2), field(2..4), field(4..6)) {
        (Some(year), Some(month), Some(day)) => {
            NaiveDate::from_ymd_opt(2000 + year as i32, month, day).is_some()
        }
        _ => false,
    }
}

/// Whether `normalizeOptionSymbol` turns a compact broker option symbol
/// (Fidelity's "-MU270115C600") into an OCC symbol.
fn normalizes_option_symbol(value: &str) -> bool {
    let mut s = js::trim(value);
    if let Some(stripped) = s.strip_prefix('-') {
        s = stripped;
    }
    if s.is_empty() || looks_like_occ_symbol(s) {
        return false;
    }
    // `/^([A-Za-z]+)(\d{6})([CPcp])(\d+)$/`
    let bytes = s.as_bytes();
    let letters = bytes.iter().take_while(|b| b.is_ascii_alphabetic()).count();
    if letters == 0 || bytes.len() < letters + 8 {
        return false;
    }
    // A multi-byte character can straddle the date; that is no option symbol.
    let Some(date) = s.get(letters..letters + 6) else {
        return false;
    };
    if !date.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if !matches!(bytes[letters + 6], b'C' | b'P' | b'c' | b'p') {
        return false;
    }
    let strike = &s[letters + 7..];
    if strike.is_empty() || !strike.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if !is_valid_occ_expiration(date) {
        return false;
    }
    // strike × 1000 must fit in 8 digits.
    let significant = strike.trim_start_matches('0');
    significant.len() <= 5
}

/// `validateTickerSymbol`: a ticker, OCC option, ISIN or CUSIP.
fn is_ticker_symbol(symbol: &str) -> bool {
    let stripped = split_instrument_prefixed_symbol(symbol)
        .map(|(symbol, _)| symbol)
        .unwrap_or_default();
    let normalized = js::trim(&stripped);
    if normalized.is_empty() {
        return false;
    }
    let upper = js::upper(normalized);
    is_plain_ticker(&upper)
        || looks_like_occ_symbol(normalized)
        || normalizes_option_symbol(normalized)
        || looks_like_isin(normalized)
        || is_cusip(&upper)
}

/// `/^(?=.{1,100}$)(CASH:[A-Z]{3}|[A-Z0-9_]+([.-][A-Z0-9_]+){0,2}(=[A-Z])?)$/`
fn is_plain_ticker(upper: &str) -> bool {
    if upper.is_empty() || upper.len() > 100 {
        return false;
    }
    if let Some(currency) = upper.strip_prefix("CASH:") {
        if currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return true;
        }
    }
    let word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    };
    // A trailing `=` and letter is a Yahoo future or FX pair (GC=F, EURUSD=X).
    let body = match upper.as_bytes() {
        [.., b'=', last] if last.is_ascii_uppercase() => &upper[..upper.len() - 2],
        _ => upper,
    };
    let mut separators = 0;
    let mut start = 0;
    for (i, b) in body.bytes().enumerate() {
        if b == b'.' || b == b'-' {
            if !word(&body[start..i]) {
                return false;
            }
            separators += 1;
            start = i + 1;
        }
    }
    separators <= 2 && word(&body[start..])
}

/// `/^[A-Z0-9]{8}\d$/`
fn is_cusip(upper: &str) -> bool {
    let bytes = upper.as_bytes();
    bytes.len() == 9
        && bytes[..8]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && bytes[8].is_ascii_digit()
}

/// `isinFallbackSymbol`: when the Symbol column holds something that isn't a
/// symbol (a fund name) and the ISIN column a valid ISIN, the ISIN.
pub(crate) fn isin_fallback_symbol(symbol: &str, isin: Option<&str>) -> Option<String> {
    let trimmed = js::trim(symbol);
    let isin = isin.filter(|isin| !isin.is_empty())?;
    if trimmed.is_empty() || is_ticker_symbol(trimmed) {
        return None;
    }
    is_valid_isin(isin).then(|| js::upper(js::trim(isin)))
}

// ---------------------------------------------------------------------------
// Activity rules the mapper needs (lib/activity-utils.ts)
// ---------------------------------------------------------------------------

pub(crate) const DRIP: &str = "DRIP";
pub(crate) const DIVIDEND_IN_KIND: &str = "DIVIDEND_IN_KIND";
pub(crate) const STAKING_REWARD: &str = "STAKING_REWARD";
pub(crate) const REFUND: &str = "REFUND";
pub(crate) const BONUS: &str = "BONUS";
pub(crate) const REBATE: &str = "REBATE";
pub(crate) const REIMBURSEMENT: &str = "REIMBURSEMENT";
const OPTION_EXPIRY: &str = "OPTION_EXPIRY";
const RETURN_OF_CAPITAL: &str = "RETURN_OF_CAPITAL";
const NOTIONAL_DISTRIBUTION: &str = "NOTIONAL_DISTRIBUTION";
const CONVERSION_OUT: &str = "CONVERSION_OUT";
const CONVERSION_IN: &str = "CONVERSION_IN";
const POSITION_OPEN: &str = "POSITION_OPEN";
const POSITION_CLOSE: &str = "POSITION_CLOSE";

pub(crate) const BUY_OPEN_ALIASES: [&str; 4] = ["BTO", "BUYTOOPEN", "BUYOPEN", "OPENBUY"];
pub(crate) const BUY_CLOSE_ALIASES: [&str; 7] = [
    "BTC",
    "BUYTOCLOSE",
    "BUYCLOSE",
    "CLOSEBUY",
    "BUYTOCOVER",
    "BUYCOVER",
    "COVERSHORT",
];
pub(crate) const SELL_OPEN_ALIASES: [&str; 7] = [
    "STO",
    "SELLTOOPEN",
    "SELLOPEN",
    "OPENSELL",
    "SELLSHORT",
    "SHORTSELL",
    "SELLSHORTTOOPEN",
];
pub(crate) const SELL_CLOSE_ALIASES: [&str; 4] = ["STC", "SELLTOCLOSE", "SELLCLOSE", "CLOSESELL"];

/// trim, upper-case, drop runs of spaces, `_` and `-`.
pub(crate) fn normalize_label(value: &str) -> String {
    js::upper(js::trim(value))
        .chars()
        .filter(|c| !(js::is_space(*c) || *c == '_' || *c == '-'))
        .collect()
}

/// `canonicalizeActivitySubtype`.
pub(crate) fn canonicalize_subtype(activity_type: &str, subtype: Option<&str>) -> Option<String> {
    let trimmed = js::trim(subtype.unwrap_or(""));
    if trimmed.is_empty() {
        return None;
    }
    let alias = normalize_label(trimmed);
    let side = js::upper(js::trim(activity_type));
    let (open, close): (&[&str], &[&str]) = match side.as_str() {
        "BUY" => (&BUY_OPEN_ALIASES, &BUY_CLOSE_ALIASES),
        "SELL" => (&SELL_OPEN_ALIASES, &SELL_CLOSE_ALIASES),
        _ => (&[], &[]),
    };
    if open.contains(&alias.as_str()) {
        return Some(POSITION_OPEN.to_string());
    }
    if close.contains(&alias.as_str()) {
        return Some(POSITION_CLOSE.to_string());
    }
    let known: String = js::upper(trimmed)
        .chars()
        .map(|c| if c == ' ' || c == '-' { '_' } else { c })
        .collect();
    if [
        RETURN_OF_CAPITAL,
        NOTIONAL_DISTRIBUTION,
        OPTION_EXPIRY,
        CONVERSION_OUT,
        CONVERSION_IN,
    ]
    .contains(&known.as_str())
    {
        return Some(known);
    }
    Some(trimmed.to_string())
}

/// `isAssetBackedIncomeSubtype`.
pub(crate) fn is_asset_backed_income_subtype(activity_type: &str, subtype: Option<&str>) -> bool {
    let activity_type = js::upper(js::trim(activity_type));
    let subtype = subtype.map(|s| js::upper(js::trim(s)));
    let subtype = subtype.as_deref();
    (activity_type == "DIVIDEND" && matches!(subtype, Some(DRIP | DIVIDEND_IN_KIND)))
        || (activity_type == "INTEREST" && subtype == Some(STAKING_REWARD))
}

const SYMBOL_REQUIRED_TYPES: [&str; 5] = ["BUY", "SELL", "SPLIT", "DIVIDEND", "ADJUSTMENT"];

fn is_symbol_required(activity_type: &str) -> bool {
    SYMBOL_REQUIRED_TYPES.contains(&activity_type)
}

/// `isCashSymbol`: `$CASH-CAD`, `CASH:USD` and the like.
fn is_cash_symbol(symbol: &str) -> bool {
    let trimmed = js::trim(symbol);
    let upper = trimmed.to_ascii_uppercase();
    let rest = upper.strip_prefix('$').unwrap_or(&upper);
    let Some(rest) = rest.strip_prefix("CASH") else {
        return false;
    };
    let bytes = rest.as_bytes();
    bytes.len() == 4
        && matches!(bytes[0], b'-' | b'_' | b':')
        && bytes[1..].iter().all(u8::is_ascii_uppercase)
}

/// `isGarbageSymbol`: placeholders such as `-` or `$FOO`.
fn is_garbage_symbol(symbol: &str) -> bool {
    let normalized = js::trim(symbol);
    if normalized.is_empty() {
        return false;
    }
    if normalized.chars().all(|c| c == '-') {
        return true;
    }
    normalized.starts_with('$') && !is_cash_symbol(normalized)
}

/// `isCashTransfer` for a symbol.
fn is_cash_transfer(activity_type: &str, symbol: &str) -> bool {
    if activity_type != "TRANSFER_IN" && activity_type != "TRANSFER_OUT" {
        return false;
    }
    let symbol = js::trim(symbol);
    if symbol.is_empty() {
        return true;
    }
    let upper = js::upper(symbol);
    if upper == "CASH" {
        return true;
    }
    if let Some(currency) = upper.strip_prefix("CASH:") {
        return currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase());
    }
    is_cash_symbol(symbol)
}

/// `isSecuritiesTransfer` for a symbol.
fn is_securities_transfer(activity_type: &str, symbol: &str) -> bool {
    if activity_type != "TRANSFER_IN" && activity_type != "TRANSFER_OUT" {
        return false;
    }
    !js::trim(symbol).is_empty() && !is_cash_transfer(activity_type, symbol)
}

fn needs_import_asset_resolution(activity_type: &str, subtype: Option<&str>) -> bool {
    activity_type == "ADJUSTMENT"
        || is_symbol_required(activity_type)
        || is_asset_backed_income_subtype(activity_type, subtype)
}

fn is_asset_identity_required(activity_type: &str, subtype: Option<&str>) -> bool {
    if activity_type == "ADJUSTMENT" {
        let canonical = canonicalize_subtype(activity_type, subtype);
        return matches!(
            canonical.as_deref(),
            Some(
                OPTION_EXPIRY
                    | RETURN_OF_CAPITAL
                    | NOTIONAL_DISTRIBUTION
                    | CONVERSION_OUT
                    | CONVERSION_IN
            )
        );
    }
    is_symbol_required(activity_type) || is_asset_backed_income_subtype(activity_type, subtype)
}

/// `shouldResolveImportAsset`: whether a row's symbol names a security to
/// resolve.
pub(crate) fn should_resolve_import_asset(
    activity_type: &str,
    subtype: Option<&str>,
    symbol: &str,
    has_nonzero_quantity_or_price: bool,
) -> bool {
    if !needs_import_asset_resolution(activity_type, subtype) {
        return has_nonzero_quantity_or_price
            && is_securities_transfer(activity_type, symbol)
            && !is_garbage_symbol(symbol);
    }
    if (is_symbol_required(activity_type)
        && activity_type != "DIVIDEND"
        && activity_type != "ADJUSTMENT")
        || (activity_type == "ADJUSTMENT" && is_asset_identity_required(activity_type, subtype))
    {
        return true;
    }
    !is_cash_symbol(symbol) && !is_garbage_symbol(symbol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_instrument_types() {
        assert_eq!(normalize_instrument_type("Mutual Fund"), Some("EQUITY"));
        assert_eq!(normalize_instrument_type("fixed-income"), Some("BOND"));
        assert_eq!(normalize_instrument_type("opt"), Some("OPTION"));
        assert_eq!(normalize_instrument_type("Cryptocurrency"), Some("CRYPTO"));
        assert_eq!(normalize_instrument_type("warrant"), None);
        assert_eq!(normalize_instrument_type("  "), None);
    }

    #[test]
    fn splits_typed_prefixes() {
        assert_eq!(
            split_instrument_prefixed_symbol("bond:US037833DU14"),
            Some(("US037833DU14".to_string(), Some("BOND")))
        );
        assert_eq!(
            split_instrument_prefixed_symbol(" crypto : BTC-USD "),
            Some(("BTC-USD".to_string(), Some("CRYPTO")))
        );
        assert_eq!(
            split_instrument_prefixed_symbol("CASH:USD"),
            Some(("CASH:USD".to_string(), None))
        );
        assert_eq!(split_instrument_prefixed_symbol("  "), None);
    }

    #[test]
    fn validates_isins_and_tickers() {
        assert!(is_valid_isin("US0378331005"));
        assert!(!is_valid_isin("US0378331006"));
        assert!(is_ticker_symbol("AAPL"));
        assert!(is_ticker_symbol("BRK.B"));
        assert!(is_ticker_symbol("AAPL240119C00195000"));
        assert!(is_ticker_symbol("-MU270115C600"));
        assert!(is_ticker_symbol("037833100"));
        assert!(!is_ticker_symbol("Vanguard Total World"));
        for symbol in ["GC=F", "CL=F", "EURUSD=X", "BRL=X"] {
            assert!(is_ticker_symbol(symbol), "{symbol}");
            assert_eq!(isin_fallback_symbol(symbol, Some("US0378331005")), None);
        }
        for symbol in ["=SUM(A1)", "A=B=C", "GC=", "=F"] {
            assert!(!is_ticker_symbol(symbol), "{symbol}");
        }
        assert_eq!(
            isin_fallback_symbol("Vanguard FTSE All-World", Some("ie00bk5bqt80")),
            Some("IE00BK5BQT80".to_string())
        );
        assert_eq!(isin_fallback_symbol("AAPL", Some("US0378331005")), None);
        assert_eq!(
            isin_fallback_symbol("FondsÉtéÉpargne", Some("US0378331005")),
            Some("US0378331005".to_string())
        );
    }

    #[test]
    fn canonicalizes_subtypes() {
        assert_eq!(
            canonicalize_subtype("BUY", Some("buy to open")).as_deref(),
            Some("POSITION_OPEN")
        );
        assert_eq!(
            canonicalize_subtype("SELL", Some("STC")).as_deref(),
            Some("POSITION_CLOSE")
        );
        assert_eq!(
            canonicalize_subtype("ADJUSTMENT", Some("return of capital")).as_deref(),
            Some("RETURN_OF_CAPITAL")
        );
        assert_eq!(
            canonicalize_subtype("DIVIDEND", Some(" Drip ")).as_deref(),
            Some("Drip")
        );
        assert_eq!(canonicalize_subtype("DIVIDEND", Some(" ")), None);
    }
}
