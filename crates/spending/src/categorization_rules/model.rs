use chrono::{DateTime, NaiveDateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleMatchType {
    Contains,
    StartsWith,
    Exact,
    Regex,
    /// The transaction's payee, named by `match_payee_id`; the pattern is not
    /// used.
    Payee,
}

impl RuleMatchType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::StartsWith => "starts_with",
            Self::Exact => "exact",
            Self::Regex => "regex",
            Self::Payee => "payee",
        }
    }
    pub fn try_parse(s: &str) -> Option<Self> {
        match s {
            "contains" => Some(Self::Contains),
            "starts_with" => Some(Self::StartsWith),
            "exact" => Some(Self::Exact),
            "regex" => Some(Self::Regex),
            "payee" => Some(Self::Payee),
            _ => None,
        }
    }
    pub fn parse(s: &str) -> Self {
        Self::try_parse(s).unwrap_or(Self::Contains)
    }
}

/// Comparison operator for the optional amount condition. Compares against the
/// activity's unsigned amount (direction is carried by activity type, not sign).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAmountOp {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
    Between,
}

impl RuleAmountOp {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Eq => "eq",
            Self::Gt => "gt",
            Self::Gte => "gte",
            Self::Lt => "lt",
            Self::Lte => "lte",
            Self::Between => "between",
        }
    }
    pub fn try_parse(s: &str) -> Option<Self> {
        match s {
            "eq" => Some(Self::Eq),
            "gt" => Some(Self::Gt),
            "gte" => Some(Self::Gte),
            "lt" => Some(Self::Lt),
            "lte" => Some(Self::Lte),
            "between" => Some(Self::Between),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorizationRule {
    pub id: String,
    pub name: String,
    pub pattern: String,
    pub match_type: RuleMatchType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub activity_type: Option<String>,
    /// Optional amount condition on the activity's unsigned amount.
    /// `amount_value2` is the upper bound, used only when `amount_op` is `Between`.
    pub amount_op: Option<RuleAmountOp>,
    pub amount_value: Option<Decimal>,
    pub amount_value2: Option<Decimal>,
    pub priority: i32,
    pub is_global: bool,
    pub account_id: Option<String>,
    /// Preset provenance (NULL for user-created rules).
    pub preset_id: Option<String>,
    pub preset_rule_key: Option<String>,
    pub preset_version: Option<String>,
    /// True iff the user has edited a preset-sourced rule (drives the
    /// "keep yours / use new" prompt during preset updates).
    pub preset_modified: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    /// The payee this rule sets. Like `match_payee_id`, a stored reference,
    /// read through `PayeeDirectory`. After the released fields so the rules
    /// export keeps their order.
    pub payee_id: Option<String>,
    /// The payee a rule of type `Payee` matches; set exactly for that type,
    /// and such a rule sets no payee.
    pub match_payee_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCategorizationRule {
    pub id: Option<String>,
    pub name: String,
    pub pattern: String,
    #[serde(default = "default_match_type")]
    pub match_type: RuleMatchType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub activity_type: Option<String>,
    pub amount_op: Option<RuleAmountOp>,
    pub amount_value: Option<Decimal>,
    pub amount_value2: Option<Decimal>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default = "default_true")]
    pub is_global: bool,
    pub account_id: Option<String>,
    #[serde(default)]
    pub payee_id: Option<String>,
    #[serde(default)]
    pub match_payee_id: Option<String>,
    /// Set by the preset import path; user-facing rule creation leaves these None.
    pub preset_id: Option<String>,
    pub preset_rule_key: Option<String>,
    pub preset_version: Option<String>,
}

fn default_match_type() -> RuleMatchType {
    RuleMatchType::Contains
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCategorizationRule {
    pub name: Option<String>,
    pub pattern: Option<String>,
    pub match_type: Option<RuleMatchType>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub taxonomy_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub category_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub activity_type: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional")]
    pub amount_op: Option<Option<RuleAmountOp>>,
    #[serde(default, deserialize_with = "deserialize_optional")]
    pub amount_value: Option<Option<Decimal>>,
    #[serde(default, deserialize_with = "deserialize_optional")]
    pub amount_value2: Option<Option<Decimal>>,
    pub priority: Option<i32>,
    pub is_global: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub account_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub payee_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_string")]
    pub match_payee_id: Option<Option<String>>,
}

fn deserialize_optional_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

fn deserialize_optional<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_parse_rejects_unknown_match_type() {
        assert_eq!(
            RuleMatchType::try_parse("contains"),
            Some(RuleMatchType::Contains)
        );
        assert_eq!(
            RuleMatchType::try_parse("regex"),
            Some(RuleMatchType::Regex)
        );
        assert_eq!(RuleMatchType::try_parse("glob"), None);
    }

    #[test]
    fn update_rule_preserves_explicit_null_nullable_fields() {
        let patch: UpdateCategorizationRule = serde_json::from_value(serde_json::json!({
            "taxonomyId": null,
            "categoryId": null,
            "activityType": null,
            "accountId": null
        }))
        .expect("deserialize patch");

        assert_eq!(patch.taxonomy_id, Some(None));
        assert_eq!(patch.category_id, Some(None));
        assert_eq!(patch.activity_type, Some(None));
        assert_eq!(patch.account_id, Some(None));
    }

    #[test]
    fn update_rule_keeps_omitted_nullable_fields_as_none() {
        let patch: UpdateCategorizationRule =
            serde_json::from_value(serde_json::json!({})).expect("deserialize patch");

        assert_eq!(patch.taxonomy_id, None);
        assert_eq!(patch.category_id, None);
        assert_eq!(patch.activity_type, None);
        assert_eq!(patch.account_id, None);
        assert_eq!(patch.amount_op, None);
        assert_eq!(patch.amount_value, None);
        assert_eq!(patch.amount_value2, None);
    }

    #[test]
    fn try_parse_rejects_unknown_amount_op() {
        assert_eq!(RuleAmountOp::try_parse("gt"), Some(RuleAmountOp::Gt));
        assert_eq!(
            RuleAmountOp::try_parse("between"),
            Some(RuleAmountOp::Between)
        );
        assert_eq!(RuleAmountOp::try_parse("approx"), None);
        assert_eq!(RuleAmountOp::try_parse(""), None);
    }

    #[test]
    fn update_rule_amount_fields_are_triple_state() {
        // Explicit nulls mean "clear".
        let patch: UpdateCategorizationRule = serde_json::from_value(serde_json::json!({
            "amountOp": null,
            "amountValue": null,
            "amountValue2": null
        }))
        .expect("deserialize patch");
        assert_eq!(patch.amount_op, Some(None));
        assert_eq!(patch.amount_value, Some(None));
        assert_eq!(patch.amount_value2, Some(None));

        // Values deserialize from JSON numbers (serde-float Decimal).
        let patch: UpdateCategorizationRule = serde_json::from_value(serde_json::json!({
            "amountOp": "between",
            "amountValue": 45.5,
            "amountValue2": 55
        }))
        .expect("deserialize patch");
        assert_eq!(patch.amount_op, Some(Some(RuleAmountOp::Between)));
        assert_eq!(
            patch.amount_value,
            Some(Some("45.5".parse::<Decimal>().unwrap()))
        );
        assert_eq!(
            patch.amount_value2,
            Some(Some("55".parse::<Decimal>().unwrap()))
        );
    }
}

/// What a rule not yet saved would match among the transactions. Other rules
/// are not consulted, so one of higher priority may still win some of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePreview {
    pub match_count: usize,
    /// Of those, the transactions that show a payee other than the one the
    /// rule sets. None for a rule that sets no payee.
    pub other_payee_count: usize,
    /// Of those, the transactions without a payee that the rule would give
    /// one. None for a rule that sets no payee.
    pub without_payee_count: usize,
    /// Of those, the uncategorized transactions that saving the rule would
    /// categorize. None for a rule that sets no category.
    pub uncategorized_count: usize,
    /// The newest of them.
    pub examples: Vec<RulePreviewRow>,
}

/// The rule to offer once the user chose a category for a transaction. A new
/// one matches its payee, or without one its bank text, unless a rule of its
/// own is there to change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleOffer {
    /// The rule that decides the transaction's category now.
    pub winning_rule: Option<CategorizationRule>,
    /// The rule to change instead of adding one: the merchant's own. It may be
    /// the winning one, or lose to it.
    pub own_rule: Option<CategorizationRule>,
    /// The priority at which the offered rule decides the transaction.
    pub priority: i32,
    /// What a new rule matches when the transaction has no payee.
    pub text: Option<RuleOfferText>,
}

/// The merchant a bank text names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleOfferText {
    /// The pattern of a "contains" rule: the merchant as the text spells it.
    pub pattern: String,
    /// The name of the rule.
    pub name: String,
}

/// A transaction a rule would match.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RulePreviewRow {
    pub activity_id: String,
    pub date: DateTime<Utc>,
    /// The imported payee name, else the description, else the notes.
    pub text: Option<String>,
    pub amount: Option<Decimal>,
    pub currency: String,
    /// The payee shown for it.
    pub payee_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorizationRunSummary {
    pub matched: usize,
    /// Rows whose payee changed, or would. The rest counts only categories.
    pub payees_changed: usize,
    #[serde(flatten)]
    pub decisions: crate::activity_assignments::RuleAssignmentResult,
}
