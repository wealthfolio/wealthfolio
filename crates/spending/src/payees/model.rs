use chrono::NaiveDateTime;
use serde::{Deserialize, Deserializer, Serialize};
use wealthfolio_core::activities::MAX_PAYEE_NAME_CHARS;

use super::{brands, normalize_payee_name};
use crate::error::SpendingError;

/// Chosen by the user, or cleared by them when there is no payee.
pub const PAYEE_SOURCE_MANUAL: &str = "manual";
pub const PAYEE_SOURCE_RULE: &str = "rule";
/// Found from the imported name, or not resolved yet when there is no payee.
pub const PAYEE_SOURCE_IMPORT: &str = "import";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payee {
    pub id: String,
    pub name: String,
    pub normalized_name: String,
    /// Key into the brand catalog. Matched once, when the payee is created;
    /// after that only the user changes it.
    pub brand_key: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

/// A payee as shown beside a transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeSummary {
    pub id: String,
    pub name: String,
    pub brand_key: Option<String>,
    /// The brand's logo reference: a ticker symbol, or an image path.
    pub brand_logo: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

impl From<&Payee> for PayeeSummary {
    fn from(payee: &Payee) -> Self {
        Self {
            id: payee.id.clone(),
            name: payee.name.clone(),
            brand_logo: payee
                .brand_key
                .as_deref()
                .and_then(brands::find)
                .and_then(|brand| brand.logo.clone()),
            brand_key: payee.brand_key.clone(),
            icon: payee.icon.clone(),
            color: payee.color.clone(),
        }
    }
}

/// A payee in the list of those shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeListItem {
    #[serde(flatten)]
    pub payee: PayeeSummary,
    /// The payees merged into it, which rules may still name.
    pub merged_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPayee {
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

/// An omitted field is left as it is; a null one is cleared.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdatePayee {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "explicit_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub brand_key: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "explicit_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "explicit_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Option<String>>,
}

fn explicit_null<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

/// An activity's payee row, as stored. `payee_id` may name a merged payee or
/// one this device does not have; read it through `PayeeDirectory`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityPayee {
    pub activity_id: String,
    pub payee_id: Option<String>,
    /// What the bank or file called the other party. Only imports write it.
    pub imported_name: Option<String>,
    pub source: String,
    /// The recurring payment the transaction is kept with, whatever its
    /// amount and day. It may name one that is gone; that reads as none.
    pub subscription_id: Option<String>,
}

/// The payee and source of a transaction's payee row, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeLinkState {
    pub payee_id: Option<String>,
    pub source: String,
}

impl PayeeLinkState {
    pub fn validate(&self) -> Result<(), SpendingError> {
        let known = [PAYEE_SOURCE_MANUAL, PAYEE_SOURCE_RULE, PAYEE_SOURCE_IMPORT];
        if !known.contains(&self.source.as_str()) {
            return Err(SpendingError::InvalidInput {
                message: "Unknown payee source".into(),
            });
        }
        Ok(())
    }
}

/// A transaction whose payee the user cleared, and the payee row it had
/// before, none when it had no row. Sent back to put the payee back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearedPayee {
    pub activity_id: String,
    #[serde(default)]
    pub link: Option<PayeeLinkState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayeeMerge {
    pub source_id: String,
    pub target_id: String,
}

/// The name as stored, trimmed, or why it cannot be one.
pub fn validate_payee_name(name: &str) -> Result<String, SpendingError> {
    let invalid = |message: String| Err(SpendingError::InvalidInput { message });
    let trimmed = name.trim();
    if normalize_payee_name(trimmed).is_empty() {
        return invalid("Payee name is required".into());
    }
    if trimmed.chars().count() > MAX_PAYEE_NAME_CHARS {
        return invalid(format!(
            "Payee name must be {MAX_PAYEE_NAME_CHARS} characters or fewer"
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_trimmed_and_limited_in_characters_not_bytes() {
        assert_eq!(validate_payee_name("  Café ").unwrap(), "Café");
        assert!(validate_payee_name("   ").is_err());
        assert!(validate_payee_name(&"é".repeat(MAX_PAYEE_NAME_CHARS)).is_ok());
        assert!(validate_payee_name(&"é".repeat(MAX_PAYEE_NAME_CHARS + 1)).is_err());
    }

    #[test]
    fn an_update_tells_an_omitted_field_from_a_cleared_one() {
        let patch: UpdatePayee = serde_json::from_str(r#"{"brandKey":null}"#).unwrap();
        assert_eq!(patch.brand_key, Some(None));
        assert_eq!(patch.icon, None);
    }
}
