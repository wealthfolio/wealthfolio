//! Idempotency key computation for activity deduplication.
//!
//! Provider IDs are unreliable - they can change when providers reprocess history.
//! This module computes stable fingerprints based on the activity's semantic content.

use std::borrow::Cow;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};

use crate::activities::{
    NewActivity, ACTIVITY_SUBTYPE_CONVERSION_IN, ACTIVITY_SUBTYPE_CONVERSION_OUT,
};

/// The activity type a key hashes. A conversion row's direction and group
/// join it: two rows of one day can otherwise match in every field (a fund's
/// units arriving by one conversion and leaving by the next, or one fund
/// converted into two others by the same units). The group keeps them apart;
/// a file imported again with the same groups still matches. Any other row
/// hashes its type alone, so the keys already stored stay valid.
pub fn idempotency_activity_type<'a>(
    activity_type: &'a str,
    subtype: Option<&str>,
    group: Option<&str>,
) -> Cow<'a, str> {
    match NewActivity::canonicalize_subtype(subtype).as_deref() {
        Some(direction @ (ACTIVITY_SUBTYPE_CONVERSION_OUT | ACTIVITY_SUBTYPE_CONVERSION_IN)) => {
            let group = group.map(str::trim).unwrap_or_default();
            Cow::Owned(format!("{activity_type}/{direction}/{group}"))
        }
        _ => Cow::Borrowed(activity_type),
    }
}

/// Computes a stable idempotency key for an activity.
///
/// The key is a SHA-256 hash of the activity's semantic content:
/// - account_id
/// - normalized activity type
/// - activity date
/// - asset_id (if present)
/// - quantity
/// - unit_price
/// - amount
/// - non-zero fee
/// - currency
/// - provider_reference_id (if available - huge win for deduplication)
/// - description/notes
///
/// This allows reliable upsert/dedupe even when provider IDs change.
#[allow(clippy::too_many_arguments)]
pub fn compute_idempotency_key(
    account_id: &str,
    activity_type: &str,
    activity_date: &DateTime<Utc>,
    asset_id: Option<&str>,
    quantity: Option<Decimal>,
    unit_price: Option<Decimal>,
    amount: Option<Decimal>,
    fee: Option<Decimal>,
    currency: &str,
    provider_reference_id: Option<&str>,
    description: Option<&str>,
) -> String {
    let mut hasher = Sha256::new();

    // Core identity fields
    hasher.update(account_id.as_bytes());
    hasher.update(b"|");
    hasher.update(activity_type.as_bytes());
    hasher.update(b"|");

    // Date - normalize to date only (ignore time component for matching)
    let date_str = activity_date.format("%Y-%m-%d").to_string();
    hasher.update(date_str.as_bytes());
    hasher.update(b"|");

    // Asset
    if let Some(aid) = asset_id {
        hasher.update(aid.as_bytes());
    }
    hasher.update(b"|");

    // Quantities - normalize to string with fixed precision
    if let Some(qty) = quantity {
        hasher.update(normalize_decimal(qty).as_bytes());
    }
    hasher.update(b"|");

    if let Some(price) = unit_price {
        hasher.update(normalize_decimal(price).as_bytes());
    }
    hasher.update(b"|");

    if let Some(amt) = amount {
        hasher.update(normalize_decimal(amt).as_bytes());
    }
    hasher.update(b"|");

    hasher.update(currency.as_bytes());
    hasher.update(b"|");

    // Provider reference - if available, greatly improves matching
    if let Some(ref_id) = provider_reference_id {
        hasher.update(ref_id.as_bytes());
    }
    hasher.update(b"|");

    // Description - normalize whitespace
    if let Some(desc) = description {
        let normalized = normalize_description(desc);
        hasher.update(normalized.as_bytes());
    }

    if let Some(fee) = fee.filter(|value| !value.is_zero()) {
        hasher.update(b"\x1ffee\x1f");
        hasher.update(normalize_decimal(fee).as_bytes());
    }

    // Convert to hex string
    let result = hasher.finalize();
    hex::encode(result)
}

/// Computes the idempotency key of an imported row that carries its source's
/// record ID: the account and the ID alone, so the row matches its earlier
/// import whatever its values or comment. The leading tag keeps these keys
/// apart from value keys.
pub fn compute_source_record_idempotency_key(account_id: &str, source_record_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"source-record\x1f");
    hasher.update(account_id.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(source_record_id.as_bytes());
    hex::encode(hasher.finalize())
}

/// Normalize decimal to consistent string format
fn normalize_decimal(d: Decimal) -> String {
    // Remove trailing zeros for consistent hashing
    d.normalize().to_string()
}

/// Normalize description by trimming and collapsing whitespace
fn normalize_description(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text an activity's idempotency key hashes: the source's description
/// when it has one, else the notes. Imports used to carry the description as
/// the comment, which became the notes, so a row keeps the key it had then.
pub fn idempotency_text<'a>(
    description: Option<&'a str>,
    notes: Option<&'a str>,
) -> Option<&'a str> {
    description
        .filter(|value| !value.trim().is_empty())
        .or(notes)
}

/// Compute idempotency key from an Activity struct
pub fn compute_activity_idempotency_key(activity: &crate::activities::Activity) -> String {
    compute_idempotency_key(
        &activity.account_id,
        &idempotency_activity_type(
            activity.effective_type(),
            activity.subtype.as_deref(),
            activity.source_group_id.as_deref(),
        ),
        &activity.activity_date,
        activity.asset_id.as_deref(),
        activity.quantity,
        activity.unit_price,
        activity.amount,
        activity.fee,
        &activity.currency,
        activity.source_record_id.as_deref(),
        idempotency_text(activity.description.as_deref(), activity.notes.as_deref()),
    )
}

/// Generate idempotency key for manual activities
/// Uses a UUID-based approach since manual activities don't have provider references
pub fn generate_manual_idempotency_key() -> String {
    let uuid = uuid::Uuid::new_v4();
    format!("manual:{}", uuid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use rust_decimal::prelude::FromStr;

    #[test]
    fn a_conversion_row_keys_its_direction_and_group_and_other_rows_keep_their_keys() {
        assert_eq!(
            idempotency_activity_type("ADJUSTMENT", None, Some("g")),
            "ADJUSTMENT"
        );
        assert_eq!(
            idempotency_activity_type("ADJUSTMENT", Some("RETURN_OF_CAPITAL"), Some("g")),
            "ADJUSTMENT"
        );
        assert_eq!(
            idempotency_activity_type("TRANSFER_IN", None, Some("g")),
            "TRANSFER_IN"
        );
        assert_eq!(idempotency_activity_type("BUY", Some("DRIP"), None), "BUY");
        let arriving = idempotency_activity_type("ADJUSTMENT", Some("conversion_in"), Some(" g1 "));
        let leaving = idempotency_activity_type("ADJUSTMENT", Some("CONVERSION_OUT"), Some("g1"));
        assert_eq!(arriving, "ADJUSTMENT/CONVERSION_IN/g1");
        assert_ne!(arriving, leaving);
        assert_ne!(
            leaving,
            idempotency_activity_type("ADJUSTMENT", Some("CONVERSION_OUT"), Some("g2"))
        );
    }

    #[test]
    fn a_source_record_key_depends_on_the_account_and_the_id() {
        let key = compute_source_record_idempotency_key("acc-1", "r-1");
        assert_eq!(key, compute_source_record_idempotency_key("acc-1", "r-1"));
        assert_ne!(key, compute_source_record_idempotency_key("acc-2", "r-1"));
        assert_ne!(key, compute_source_record_idempotency_key("acc-1", "r-2"));
    }

    #[test]
    fn test_compute_idempotency_key_basic() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            Some(Decimal::from(15000)),
            None,
            "USD",
            None,
            None,
        );

        assert!(!key.is_empty());
        assert_eq!(key.len(), 64); // SHA-256 hex is 64 chars
    }

    #[test]
    fn test_same_inputs_same_key() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key1 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            Some(Decimal::from(15000)),
            None,
            "USD",
            None,
            None,
        );

        let key2 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            Some(Decimal::from(15000)),
            None,
            "USD",
            None,
            None,
        );

        assert_eq!(key1, key2);
    }

    #[test]
    fn test_different_time_same_date_same_key() {
        // Time component should be ignored
        let date1 = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();
        let date2 = Utc.with_ymd_and_hms(2025, 1, 15, 23, 59, 59).unwrap();

        let key1 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date1,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            None,
            None,
        );

        let key2 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date2,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            None,
            None,
        );

        assert_eq!(key1, key2);
    }

    #[test]
    fn test_different_account_different_key() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key1 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            None,
            None,
        );

        let key2 = compute_idempotency_key(
            "account-2",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            None,
            None,
        );

        assert_ne!(key1, key2);
    }

    #[test]
    fn test_provider_reference_included() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key1 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            Some("ref-123"),
            None,
        );

        let key2 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            None,
            None,
            None,
            "USD",
            Some("ref-456"),
            None,
        );

        assert_ne!(key1, key2);
    }

    #[test]
    fn test_fee_included() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key1 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            None,
            Some(Decimal::from(1)),
            "USD",
            None,
            None,
        );

        let key2 = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            None,
            Some(Decimal::from(2)),
            "USD",
            None,
            None,
        );

        assert_ne!(key1, key2);
    }

    #[test]
    fn test_zero_fee_matches_absent_fee() {
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();

        let key_without_fee = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            None,
            None,
            "USD",
            None,
            None,
        );

        let key_with_zero_fee = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from(100)),
            Some(Decimal::from(150)),
            None,
            Some(Decimal::ZERO),
            "USD",
            None,
            None,
        );

        assert_eq!(key_without_fee, key_with_zero_fee);
    }

    #[test]
    fn test_normalize_decimal() {
        // 100.00 and 100 should produce same string
        let d1 = Decimal::from_str("100.00").unwrap();
        let d2 = Decimal::from(100);

        assert_eq!(normalize_decimal(d1), normalize_decimal(d2));
    }

    #[test]
    fn test_normalize_description() {
        let desc1 = "  Buy  AAPL   stock  ";
        let desc2 = "Buy AAPL stock";

        assert_eq!(normalize_description(desc1), desc2);
    }

    #[test]
    fn test_generate_manual_idempotency_key() {
        let key1 = generate_manual_idempotency_key();
        let key2 = generate_manual_idempotency_key();

        assert!(key1.starts_with("manual:"));
        assert!(key2.starts_with("manual:"));
        assert_ne!(key1, key2); // Should be unique
    }

    #[test]
    fn golden_idempotency_keys() {
        // Stored keys deduplicate later imports, so today's values must not change.
        let date = Utc.with_ymd_and_hms(2025, 1, 15, 10, 30, 0).unwrap();
        let full = compute_idempotency_key(
            "account-1",
            "BUY",
            &date,
            Some("AAPL"),
            Some(Decimal::from_str("10.50").unwrap()),
            Some(Decimal::from_str("150.2500").unwrap()),
            Some(Decimal::from_str("1577.625").unwrap()),
            Some(Decimal::from_str("1.00").unwrap()),
            "USD",
            Some("ref-123"),
            Some("  Bought   shares  "),
        );
        assert_eq!(
            full,
            "23cc6832daa510ff81c342891927247e8d717000d19074da5673a120bdf6b566"
        );
        let minimal = compute_idempotency_key(
            "account-1",
            "DEPOSIT",
            &date,
            None,
            None,
            None,
            Some(Decimal::from(500)),
            None,
            "EUR",
            None,
            None,
        );
        assert_eq!(
            minimal,
            "95de3f6a36e841e7e6af4d0365d447c5bf6915074c0f401f1ec19846a4399c74"
        );
        let conversion = compute_idempotency_key(
            "account-1",
            &idempotency_activity_type("ADJUSTMENT", Some("CONVERSION_OUT"), Some(" group-1 ")),
            &date,
            Some("FUND-A"),
            Some(Decimal::from(5)),
            None,
            None,
            None,
            "USD",
            None,
            None,
        );
        assert_eq!(
            conversion,
            "aa94510fa9f2f336c8fa295135b59ad654cfda623359db5b69f6664fee43ebd6"
        );
    }
}
