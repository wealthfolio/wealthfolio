//! Ports of `instrument-type.test.ts`, the isinFallbackSymbol tests in
//! `validation-utils.test.ts`, and the canonicalizeActivitySubtype /
//! shouldResolveImportAsset tests in `lib/activity-utils.test.ts`.
//!
//! `null`/`undefined` inputs have no counterpart where the Rust function
//! takes `&str`; those assertions are left out.

use crate::symbols::{
    canonicalize_subtype, isin_fallback_symbol, normalize_instrument_type,
    should_resolve_import_asset, split_instrument_prefixed_symbol,
};

fn split(raw: &str) -> Option<(String, Option<&'static str>)> {
    split_instrument_prefixed_symbol(raw)
}

fn plain(symbol: &str) -> Option<(String, Option<&'static str>)> {
    Some((symbol.to_string(), None))
}

fn typed(symbol: &str, kind: &'static str) -> Option<(String, Option<&'static str>)> {
    Some((symbol.to_string(), Some(kind)))
}

// ---------------------------------------------------------------------------
// instrument-type.test.ts: normalizeInstrumentType
// ---------------------------------------------------------------------------

// from instrument-type.test.ts: "returns undefined for null/undefined/empty"
#[test]
fn returns_undefined_for_null_undefined_empty() {
    assert_eq!(normalize_instrument_type(""), None);
    assert_eq!(normalize_instrument_type("   "), None);
}

// from instrument-type.test.ts: "normalizes canonical types"
#[test]
fn normalizes_canonical_types() {
    for kind in ["EQUITY", "BOND", "OPTION", "CRYPTO", "FX", "METAL"] {
        assert_eq!(normalize_instrument_type(kind), Some(kind));
    }
}

// from instrument-type.test.ts: "normalizes aliases to canonical types"
#[test]
fn normalizes_aliases_to_canonical_types() {
    for (alias, expected) in [
        ("STOCK", "EQUITY"),
        ("ETF", "EQUITY"),
        ("MUTUALFUND", "EQUITY"),
        ("MUTUAL_FUND", "EQUITY"),
        ("INDEX", "EQUITY"),
        ("FIXEDINCOME", "BOND"),
        ("FIXED_INCOME", "BOND"),
        ("DEBT", "BOND"),
        ("OPT", "OPTION"),
        ("CRYPTOCURRENCY", "CRYPTO"),
        ("FOREX", "FX"),
        ("CURRENCY", "FX"),
        ("COMMODITY", "METAL"),
    ] {
        assert_eq!(normalize_instrument_type(alias), Some(expected), "{alias}");
    }
}

// from instrument-type.test.ts: "is case-insensitive"
#[test]
fn is_case_insensitive() {
    assert_eq!(normalize_instrument_type("bond"), Some("BOND"));
    assert_eq!(normalize_instrument_type("Bond"), Some("BOND"));
    assert_eq!(normalize_instrument_type("fixed_income"), Some("BOND"));
    assert_eq!(normalize_instrument_type("equity"), Some("EQUITY"));
}

// from instrument-type.test.ts: "handles whitespace and hyphens"
#[test]
fn handles_whitespace_and_hyphens() {
    assert_eq!(normalize_instrument_type("  BOND  "), Some("BOND"));
    assert_eq!(normalize_instrument_type("FIXED INCOME"), Some("BOND"));
    assert_eq!(normalize_instrument_type("fixed-income"), Some("BOND"));
    assert_eq!(normalize_instrument_type("MUTUAL FUND"), Some("EQUITY"));
    assert_eq!(normalize_instrument_type("mutual-fund"), Some("EQUITY"));
}

// from instrument-type.test.ts: "returns undefined for unrecognized types"
#[test]
fn returns_undefined_for_unrecognized_types() {
    assert_eq!(normalize_instrument_type("REAL_ESTATE"), None);
    assert_eq!(normalize_instrument_type("UNKNOWN"), None);
    assert_eq!(normalize_instrument_type("FUTURES"), None);
}

// ---------------------------------------------------------------------------
// instrument-type.test.ts: splitInstrumentPrefixedSymbol
// ---------------------------------------------------------------------------

// from instrument-type.test.ts: "returns undefined symbol for null/undefined/empty"
#[test]
fn returns_undefined_symbol_for_null_undefined_empty() {
    assert_eq!(split(""), None);
    assert_eq!(split("   "), None);
}

// from instrument-type.test.ts: "returns plain symbol when no prefix"
#[test]
fn returns_plain_symbol_when_no_prefix() {
    assert_eq!(split("AAPL"), plain("AAPL"));
    assert_eq!(split("US912828ZT58"), plain("US912828ZT58"));
    assert_eq!(split("BTC-USD"), plain("BTC-USD"));
}

// from instrument-type.test.ts: "splits recognized prefixed symbols"
#[test]
fn splits_recognized_prefixed_symbols() {
    assert_eq!(split("bond:US912828ZT58"), typed("US912828ZT58", "BOND"));
    assert_eq!(
        split("option:AAPL260918C00200000"),
        typed("AAPL260918C00200000", "OPTION")
    );
    assert_eq!(split("crypto:BTC-USD"), typed("BTC-USD", "CRYPTO"));
    assert_eq!(split("equity:MSFT"), typed("MSFT", "EQUITY"));
}

// from instrument-type.test.ts: "handles spacing around colon"
#[test]
fn handles_spacing_around_colon() {
    assert_eq!(split("bond : US912828ZT58"), typed("US912828ZT58", "BOND"));
}

// from instrument-type.test.ts: "treats unrecognized prefix as plain symbol"
#[test]
fn treats_unrecognized_prefix_as_plain_symbol() {
    assert_eq!(split("futures:CL2412"), plain("futures:CL2412"));
}

// from instrument-type.test.ts: "does not split on colons that are part of the symbol"
#[test]
fn does_not_split_on_colons_that_are_part_of_the_symbol() {
    assert_eq!(
        split("thisisaverylongprefixthatisover20:XYZ"),
        plain("thisisaverylongprefixthatisover20:XYZ")
    );
}

// ---------------------------------------------------------------------------
// validation-utils.test.ts: isinFallbackSymbol
// ---------------------------------------------------------------------------

const FUND: &str = "PARAG PARIKH FLEXI CAP FUND - DIRECT PLAN";

// from validation-utils.test.ts: "returns the ISIN when Symbol is a name and the ISIN is valid"
#[test]
fn returns_the_isin_when_symbol_is_a_name_and_the_isin_is_valid() {
    assert_eq!(
        isin_fallback_symbol(FUND, Some("INF879O01027")).as_deref(),
        Some("INF879O01027")
    );
    assert_eq!(
        isin_fallback_symbol(&format!(" {FUND} "), Some(" inf879o01027 ")).as_deref(),
        Some("INF879O01027")
    );
}

// from validation-utils.test.ts: "keeps a symbol that passes the symbol check"
#[test]
fn keeps_a_symbol_that_passes_the_symbol_check() {
    assert_eq!(isin_fallback_symbol("AAPL", Some("US0378331005")), None);
    assert_eq!(
        isin_fallback_symbol("US0378331005", Some("US0378331005")),
        None
    );
}

// from validation-utils.test.ts: "ignores a blank Symbol and a missing or invalid ISIN"
#[test]
fn ignores_a_blank_symbol_and_a_missing_or_invalid_isin() {
    assert_eq!(isin_fallback_symbol("", Some("INF879O01027")), None);
    assert_eq!(isin_fallback_symbol("   ", Some("INF879O01027")), None);
    assert_eq!(isin_fallback_symbol(FUND, None), None);
    assert_eq!(isin_fallback_symbol(FUND, Some("")), None);
    // Wrong check digit
    assert_eq!(isin_fallback_symbol(FUND, Some("INF879O01028")), None);
    assert_eq!(isin_fallback_symbol(FUND, Some(FUND)), None);
}

// ---------------------------------------------------------------------------
// lib/activity-utils.test.ts: shouldResolveImportAsset (its fourth argument
// defaults to true in TypeScript)
// ---------------------------------------------------------------------------

// from activity-utils.test.ts: "matches backend placeholder classification for optional-asset imports"
// (the shouldResolveImportAsset half; isGarbageSymbol is private here)
#[test]
fn matches_backend_placeholder_classification_for_optional_asset_imports() {
    assert!(!should_resolve_import_asset(
        "ADJUSTMENT",
        Some("CASH_SWEEP"),
        "----",
        true
    ));
    assert!(!should_resolve_import_asset(
        "ADJUSTMENT",
        Some("CORPORATE_ACTION"),
        "$FOO",
        true
    ));
    assert!(should_resolve_import_asset(
        "ADJUSTMENT",
        Some("CORPORATE_ACTION"),
        "AAPL",
        true
    ));
}

// from activity-utils.test.ts: "keeps malformed required-asset symbols in validation"
#[test]
fn keeps_malformed_required_asset_symbols_in_validation() {
    assert!(should_resolve_import_asset("BUY", None, "----", true));
}

// from activity-utils.test.ts: "requires an asset for %s adjustments, including import placeholders"
// (the shouldResolveImportAsset half; isAssetIdentityRequired is private here)
#[test]
fn requires_an_asset_for_adjustments_including_import_placeholders() {
    for subtype in [
        "RETURN_OF_CAPITAL",
        "Return of Capital",
        "return-of-capital",
        "NOTIONAL_DISTRIBUTION",
        "Notional Distribution",
        "notional-distribution",
        "option_expiry",
        "Option Expiry",
        "option-expiry",
    ] {
        assert!(
            should_resolve_import_asset("ADJUSTMENT", Some(subtype), "", true),
            "{subtype}"
        );
        assert!(
            should_resolve_import_asset("ADJUSTMENT", Some(subtype), "----", true),
            "{subtype}"
        );
    }
}

// ---------------------------------------------------------------------------
// lib/activity-utils.test.ts: canonicalizeActivitySubtype
// ---------------------------------------------------------------------------

fn canonical(activity_type: &str, subtype: &str) -> Option<String> {
    canonicalize_subtype(activity_type, Some(subtype))
}

// from activity-utils.test.ts: "canonicalizes distribution labels while preserving unknown provider labels"
#[test]
fn canonicalizes_distribution_labels_while_preserving_unknown_provider_labels() {
    assert_eq!(
        canonical("DIVIDEND", "Return of Capital").as_deref(),
        Some("RETURN_OF_CAPITAL")
    );
    assert_eq!(
        canonical("ADJUSTMENT", "notional-distribution").as_deref(),
        Some("NOTIONAL_DISTRIBUTION")
    );
    assert_eq!(
        canonical("ADJUSTMENT", "Provider Custom-Label").as_deref(),
        Some("Provider Custom-Label")
    );
}

// from activity-utils.test.ts: "canonicalizes option position intent aliases by activity side"
#[test]
fn canonicalizes_option_position_intent_aliases_by_activity_side() {
    assert_eq!(
        canonical("BUY", "BUY_TO_OPEN").as_deref(),
        Some("POSITION_OPEN")
    );
    assert_eq!(canonical("BUY", "BTC").as_deref(), Some("POSITION_CLOSE"));
    assert_eq!(canonical("SELL", "STO").as_deref(), Some("POSITION_OPEN"));
    assert_eq!(
        canonical("SELL", "SELL_TO_CLOSE").as_deref(),
        Some("POSITION_CLOSE")
    );
}

// from activity-utils.test.ts: "canonicalizes stock short aliases by activity side"
#[test]
fn canonicalizes_stock_short_aliases_by_activity_side() {
    assert_eq!(
        canonical("SELL", "SELL_SHORT").as_deref(),
        Some("POSITION_OPEN")
    );
    assert_eq!(
        canonical("SELL", "SHORT_SELL").as_deref(),
        Some("POSITION_OPEN")
    );
    assert_eq!(
        canonical("BUY", "BUY_TO_COVER").as_deref(),
        Some("POSITION_CLOSE")
    );
    assert_eq!(
        canonical("BUY", "COVER_SHORT").as_deref(),
        Some("POSITION_CLOSE")
    );
}
