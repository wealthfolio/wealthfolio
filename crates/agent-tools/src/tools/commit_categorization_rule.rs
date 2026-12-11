//! Commit Categorization Rule tool (MCP-only).
//!
//! `create_categorization_rule` returns a rule draft; the in-app assistant saves
//! it through its confirmation widget. External MCP clients use this tool after
//! the user reviews that draft.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wealthfolio_spending::categorization_rules::{
    compile_regex_pattern, validate_rule_payees, CategorizationRule, NewCategorizationRule,
    RuleMatchType, MAX_REGEX_PATTERN_LEN,
};

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCategorizationRuleArgs {
    pub rule: NewCategorizationRule,
    /// A payee the rule sets that doesn't exist yet: created on commit, in
    /// place of `rule.payeeId`.
    #[serde(default)]
    pub new_payee_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitCategorizationRuleOutput {
    pub created: CategorizationRule,
}

#[cfg(test)]
fn validate_draft(rule: &NewCategorizationRule) -> Result<(), AgentToolError> {
    validate_draft_with(rule, None)
}

/// Validates a rule draft. `new_payee` names a payee the rule sets that
/// doesn't exist yet: it takes the place of `rule.payeeId`.
pub(crate) fn validate_draft_with(
    rule: &NewCategorizationRule,
    new_payee: Option<&str>,
) -> Result<(), AgentToolError> {
    if let Some(name) = new_payee {
        if rule.payee_id.is_some() {
            return Err(AgentToolError::InvalidInput(
                "Give rule.payeeId or newPayeeName, not both".to_string(),
            ));
        }
        wealthfolio_spending::payees::validate_payee_name(name)
            .map_err(|err| AgentToolError::InvalidInput(err.to_string()))?;
    }
    let sets_payee = rule.payee_id.as_deref().or(new_payee);
    // The draft tool always assigns an ID. Requiring it here makes a retry
    // fail with a duplicate-ID error instead of silently creating two rules.
    if rule.id.as_deref().is_none_or(|id| id.trim().is_empty()) {
        return Err(AgentToolError::InvalidInput(
            "rule.id from create_categorization_rule is required".to_string(),
        ));
    }
    if rule.pattern.trim().is_empty() && rule.match_type != RuleMatchType::Payee {
        return Err(AgentToolError::InvalidInput(
            "rule.pattern cannot be empty".to_string(),
        ));
    }
    validate_rule_payees(
        rule.match_type,
        sets_payee,
        rule.match_payee_id.as_deref(),
        rule.category_id.as_deref(),
    )
    .map_err(|err| AgentToolError::InvalidInput(err.to_string()))?;
    if rule.pattern.len() > MAX_REGEX_PATTERN_LEN {
        return Err(AgentToolError::InvalidInput(format!(
            "rule.pattern must be {MAX_REGEX_PATTERN_LEN} characters or fewer"
        )));
    }
    if matches!(rule.match_type, RuleMatchType::Regex) {
        compile_regex_pattern(&rule.pattern).map_err(|_| {
            AgentToolError::InvalidInput("rule.pattern is not a valid regex".to_string())
        })?;
    }
    if !only_sets_payee(rule, new_payee.is_some()) {
        if rule
            .taxonomy_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
            || rule
                .category_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
        {
            return Err(AgentToolError::InvalidInput(
                "rule.taxonomyId and rule.categoryId are required unless the rule sets a payee"
                    .to_string(),
            ));
        }
        if !rule.taxonomy_id.as_deref().is_some_and(|id| {
            wealthfolio_core::taxonomies::TRANSACTION_CATEGORY_TAXONOMY_IDS.contains(&id)
        }) {
            return Err(AgentToolError::InvalidInput(
                "Only Spending transaction taxonomies are allowed".to_string(),
            ));
        }
    }
    // The scope, amount and activity type checks the save would make.
    wealthfolio_spending::categorization_rules::service::validate_rule_input(rule)
        .map_err(|err| AgentToolError::InvalidInput(err.to_string()))?;
    // Drafts are user-created rules, never preset imports. Do not let an MCP
    // caller mark a new rule as owned by a bundled preset.
    if rule.preset_id.is_some() || rule.preset_rule_key.is_some() || rule.preset_version.is_some() {
        return Err(AgentToolError::InvalidInput(
            "preset provenance is not allowed on a rule draft".to_string(),
        ));
    }
    Ok(())
}

/// Whether all the rule does is set a payee, so it needs no category.
fn only_sets_payee(rule: &NewCategorizationRule, new_payee: bool) -> bool {
    (rule.payee_id.is_some() || new_payee)
        && rule.taxonomy_id.is_none()
        && rule.category_id.is_none()
}

/// Validate target ownership and enrollment before touching a mutation
/// service. A payee the saved rule already names may be one that is gone.
pub(super) async fn validate_target(
    env: &dyn AgentEnvironment,
    rule: &NewCategorizationRule,
    saved: Option<&CategorizationRule>,
) -> Result<(), AgentToolError> {
    validate_target_with(env, rule, saved, false).await
}

/// [`validate_target`] for a rule that may set a payee created on commit.
async fn validate_target_with(
    env: &dyn AgentEnvironment,
    rule: &NewCategorizationRule,
    saved: Option<&CategorizationRule>,
    new_payee: bool,
) -> Result<(), AgentToolError> {
    let saved_payees = saved.map_or((None, None), |rule| {
        (rule.payee_id.as_deref(), rule.match_payee_id.as_deref())
    });
    for (chosen, saved) in [
        (rule.payee_id.as_deref(), saved_payees.0),
        (rule.match_payee_id.as_deref(), saved_payees.1),
    ] {
        if let Some(id) = chosen.filter(|_| chosen != saved) {
            payee_name(env, id).await?;
        }
    }
    if !only_sets_payee(rule, new_payee) {
        validate_category(env, rule)?;
    }
    if let Some(id) = &rule.account_id {
        let accounts = env
            .cash_activity_service()
            .spending_account_ids()
            .await
            .map_err(|_| {
                AgentToolError::ExecutionFailed("Unable to resolve Spending scope".into())
            })?;
        if !accounts.contains(id) {
            return Err(AgentToolError::InvalidInput(
                "Rule account is outside effective Spending scope".into(),
            ));
        }
    }
    Ok(())
}

/// The name of the payee a rule names, which must exist.
pub(super) async fn payee_name(
    env: &dyn AgentEnvironment,
    payee_id: &str,
) -> Result<String, AgentToolError> {
    env.cash_activity_service()
        .payee_directory()
        .await
        .map_err(|_| AgentToolError::ExecutionFailed("Unable to resolve payees".into()))?
        .get(payee_id)
        .map(|payee| payee.name.clone())
        .ok_or_else(|| {
            AgentToolError::InvalidInput(
                "Unknown payee; use an id from list_payees, or payeeName for a new payee".into(),
            )
        })
}

fn validate_category(
    env: &dyn AgentEnvironment,
    rule: &NewCategorizationRule,
) -> Result<(), AgentToolError> {
    let taxonomy = rule
        .taxonomy_id
        .as_deref()
        .ok_or_else(|| AgentToolError::InvalidInput("A transaction taxonomy is required".into()))?;
    if !wealthfolio_core::taxonomies::TRANSACTION_CATEGORY_TAXONOMY_IDS.contains(&taxonomy) {
        return Err(AgentToolError::InvalidInput(
            "Only transaction category taxonomies are allowed".into(),
        ));
    }
    let entry = env
        .taxonomy_service()
        .get_taxonomy(taxonomy)
        .map_err(|_| AgentToolError::ExecutionFailed("Unable to resolve rule target".into()))?
        .filter(|entry| entry.taxonomy.scope == "activity")
        .ok_or_else(|| AgentToolError::InvalidInput("Transaction taxonomy unavailable".into()))?;
    if !entry
        .categories
        .iter()
        .any(|cat| Some(cat.id.as_str()) == rule.category_id.as_deref())
    {
        return Err(AgentToolError::InvalidInput(
            "Rule category must belong to the chosen taxonomy".into(),
        ));
    }
    Ok(())
}

/// Commit one reviewed categorization rule draft.
pub struct CommitCategorizationRule;

#[async_trait::async_trait]
impl AgentTool for CommitCategorizationRule {
    fn name(&self) -> &'static str {
        "commit_categorization_rule"
    }

    fn description(&self) -> &'static str {
        "Persist a reviewed rule draft from create_categorization_rule. Pass the \
         returned rule object as `rule`, and its `newPayeeName` when the draft has \
         one: that payee is created first. This MUTATES data — call it only after \
         the user has reviewed and confirmed the draft. A successful call \
         returns the saved rule. It changes no existing transaction; call \
         rerun_categorization_rules for that."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "rule": {
                    "type": "object",
                    "description": "The rule object returned by create_categorization_rule, after user review. Copy its fields unchanged unless the user requests an edit.",
                    "properties": {
                        "id": { "type": "string" },
                        "name": { "type": "string" },
                        "pattern": { "type": "string", "maxLength": MAX_REGEX_PATTERN_LEN, "description": "Required unless matchType is payee, which does not use it." },
                        "matchType": { "type": "string", "enum": ["contains", "starts_with", "exact", "regex", "payee"] },
                        "taxonomyId": { "type": ["string", "null"] },
                        "categoryId": { "type": ["string", "null"] },
                        "activityType": { "type": ["string", "null"] },
                        "amountOp": { "type": ["string", "null"], "enum": ["eq", "gt", "gte", "lt", "lte", "between", null] },
                        "amountValue": { "type": ["string", "number", "null"] },
                        "amountValue2": { "type": ["string", "number", "null"] },
                        "priority": { "type": "integer" },
                        "isGlobal": { "type": "boolean" },
                        "accountId": { "type": ["string", "null"] },
                        "payeeId": { "type": ["string", "null"], "description": "Payee the rule sets. Not with matchType payee." },
                        "matchPayeeId": { "type": ["string", "null"], "description": "Payee the rule matches. Required with matchType payee, and only then." },
                        "presetId": { "type": "null" },
                        "presetRuleKey": { "type": "null" },
                        "presetVersion": { "type": "null" }
                    },
                    "required": ["id", "name", "pattern", "taxonomyId", "categoryId", "activityType", "amountOp", "amountValue", "amountValue2", "accountId", "presetId", "presetRuleKey", "presetVersion"]
                },
                "newPayeeName": { "type": "string", "description": "The draft's newPayeeName, when it has one: a payee created before the rule, which then sets it." }
            },
            "required": ["rule"]
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead, AgentScope::SpendingWrite]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Write
    }

    fn is_additive(&self) -> bool {
        true
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        if args.get("rule").is_some() {
            serde_json::json!({ "rule": "[redacted]" })
        } else {
            serde_json::json!({})
        }
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: CommitCategorizationRuleArgs = serde_json::from_value(args).map_err(|_| {
            AgentToolError::InvalidInput("Invalid categorization rule draft".to_string())
        })?;
        let new_payee = args.new_payee_name.as_deref();
        validate_draft_with(&args.rule, new_payee)?;
        validate_target_with(env.as_ref(), &args.rule, None, new_payee.is_some()).await?;

        let mut rule = args.rule;
        if let Some(name) = new_payee {
            let payees = env.payee_service().ok_or_else(|| {
                AgentToolError::ExecutionFailed(
                    "Payees are not available in this environment".into(),
                )
            })?;
            let payee = payees
                .find_or_create(wealthfolio_spending::payees::NewPayee {
                    name: name.to_string(),
                    ..Default::default()
                })
                .await
                .map_err(|_| {
                    AgentToolError::ExecutionFailed("The payee could not be created".into())
                })?;
            rule.payee_id = Some(payee.id);
        }
        let created = env
            .categorization_rules_service()
            .create(rule)
            .await
            .map_err(|_| {
                AgentToolError::ExecutionFailed(
                    "Rule could not be saved; refresh and review again".into(),
                )
            })?;
        Ok(AgentToolResult {
            content: serde_json::to_value(CommitCategorizationRuleOutput { created })?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_payload_matches_commit_schema() {
        let draft = NewCategorizationRule {
            id: Some("rule-1".to_string()),
            name: "Coffee".to_string(),
            pattern: "CAFE".to_string(),
            match_type: wealthfolio_spending::categorization_rules::RuleMatchType::Contains,
            taxonomy_id: Some("spending_categories".to_string()),
            category_id: Some("food".to_string()),
            activity_type: None,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority: 0,
            is_global: true,
            account_id: None,
            payee_id: None,
            match_payee_id: None,
            preset_id: None,
            preset_rule_key: None,
            preset_version: None,
        };
        let draft_json = serde_json::to_value(&draft).unwrap();
        let schema = CommitCategorizationRule.input_schema();
        for key in draft_json.as_object().unwrap().keys() {
            assert!(
                schema["properties"]["rule"]["properties"]
                    .get(key)
                    .is_some(),
                "commit schema is missing draft field {key}"
            );
        }
        let args: CommitCategorizationRuleArgs =
            serde_json::from_value(serde_json::json!({ "rule": draft_json })).unwrap();
        validate_draft(&args.rule).unwrap();
        assert_eq!(args.rule.id.as_deref(), Some("rule-1"));
        assert_eq!(args.rule.pattern, "CAFE");
    }

    #[test]
    fn a_payee_rule_needs_no_pattern_and_one_that_sets_a_payee_no_category() {
        let rule = |fields: serde_json::Value| {
            let mut rule = serde_json::json!({
                "id": "rule-1", "name": "Rule", "pattern": "", "matchType": "contains"
            });
            let fields = fields.as_object().unwrap().clone();
            rule.as_object_mut().unwrap().extend(fields);
            validate_draft(&serde_json::from_value(rule).unwrap())
        };
        let category = serde_json::json!({
            "taxonomyId": "spending_categories", "categoryId": "food"
        });
        let with_category = |mut fields: serde_json::Value| {
            let category = category.as_object().unwrap().clone();
            fields.as_object_mut().unwrap().extend(category);
            rule(fields)
        };
        use serde_json::json;
        assert!(with_category(json!({"matchType": "payee", "matchPayeeId": "p"})).is_ok());
        assert!(rule(json!({"pattern": "CAFE", "payeeId": "p"})).is_ok());
        assert!(
            with_category(json!({"pattern": "CAFE", "payeeId": "p"})).is_err(),
            "a payee or a category, not both"
        );

        assert!(rule(json!({"matchType": "payee", "matchPayeeId": "p"})).is_err());
        assert!(with_category(json!({"matchType": "payee"})).is_err());
        assert!(
            with_category(json!({"payeeId": "p"})).is_err(),
            "no pattern"
        );
        assert!(rule(json!({"pattern": "CAFE"})).is_err(), "does nothing");
        let half = json!({"pattern": "CAFE", "payeeId": "p", "categoryId": "food"});
        assert!(rule(half).is_err());
    }

    #[test]
    fn rejects_missing_id_and_preset_provenance() {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": null, "name": "Coffee", "pattern": "CAFE", "matchType": "contains",
            "taxonomyId": "spending_categories", "categoryId": "food", "activityType": null,
            "amountOp": null, "amountValue": null, "amountValue2": null,
            "priority": 0, "isGlobal": true, "accountId": null,
            "presetId": null, "presetRuleKey": null, "presetVersion": null
        }))
        .unwrap();
        assert!(matches!(
            validate_draft(&rule),
            Err(AgentToolError::InvalidInput(_))
        ));
        rule.id = Some("rule-1".to_string());
        rule.preset_id = Some("preset".to_string());
        assert!(matches!(
            validate_draft(&rule),
            Err(AgentToolError::InvalidInput(_))
        ));
    }

    /// The draft tool runs this too, so an unknown activity type is refused
    /// before the user reviews the draft.
    #[test]
    fn rejects_an_unknown_activity_type() {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": "rule-1", "name": "Coffee", "pattern": "CAFE", "matchType": "contains",
            "taxonomyId": "spending_categories", "categoryId": "food", "activityType": "PURCHASE",
            "amountOp": null, "amountValue": null, "amountValue2": null,
            "priority": 0, "isGlobal": true, "accountId": null,
            "presetId": null, "presetRuleKey": null, "presetVersion": null
        }))
        .unwrap();
        assert!(matches!(
            validate_draft(&rule),
            Err(AgentToolError::InvalidInput(_))
        ));
        rule.activity_type = Some("WITHDRAWAL".to_string());
        validate_draft(&rule).unwrap();
    }

    #[test]
    fn a_new_payee_name_takes_the_place_of_a_payee_id() {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": "rule-1", "name": "Coffee", "pattern": "CAFE", "matchType": "contains",
            "taxonomyId": null, "categoryId": null, "activityType": null,
            "amountOp": null, "amountValue": null, "amountValue2": null,
            "priority": 0, "isGlobal": true, "accountId": null,
            "presetId": null, "presetRuleKey": null, "presetVersion": null
        }))
        .unwrap();
        // A payee alone is enough for a rule; a blank name isn't one.
        validate_draft_with(&rule, Some("Corner Cafe")).unwrap();
        assert!(validate_draft_with(&rule, Some("  ")).is_err());
        rule.payee_id = Some("p-cafe".to_string());
        let error = validate_draft_with(&rule, Some("Corner Cafe"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("not both"), "{error}");
    }

    #[test]
    fn rejects_empty_and_oversized_patterns() {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": "rule-1", "name": "Coffee", "pattern": "CAFE", "matchType": "contains",
            "taxonomyId": "spending_categories", "categoryId": "food", "activityType": null,
            "amountOp": null, "amountValue": null, "amountValue2": null,
            "priority": 0, "isGlobal": true, "accountId": null,
            "presetId": null, "presetRuleKey": null, "presetVersion": null
        }))
        .unwrap();

        rule.pattern = "  ".to_string();
        assert!(matches!(
            validate_draft(&rule),
            Err(AgentToolError::InvalidInput(_))
        ));
        rule.pattern = "x".repeat(MAX_REGEX_PATTERN_LEN + 1);
        assert!(matches!(
            validate_draft(&rule),
            Err(AgentToolError::InvalidInput(_))
        ));
    }

    #[test]
    fn invalid_regex_error_does_not_echo_pattern() {
        let mut rule: NewCategorizationRule = serde_json::from_value(serde_json::json!({
            "id": "rule-1", "name": "Coffee", "pattern": "CAFE", "matchType": "regex",
            "taxonomyId": "spending_categories", "categoryId": "food", "activityType": null,
            "amountOp": null, "amountValue": null, "amountValue2": null,
            "priority": 0, "isGlobal": true, "accountId": null,
            "presetId": null, "presetRuleKey": null, "presetVersion": null
        }))
        .unwrap();
        rule.pattern = "PRIVATE-MERCHANT-(".to_string();
        let error = validate_draft(&rule).unwrap_err().to_string();
        assert!(!error.contains("PRIVATE-MERCHANT"));
    }

    #[test]
    fn audit_payload_redacts_merchant_and_account() {
        let sanitized = CommitCategorizationRule.sanitize_args_for_audit(&serde_json::json!({
            "rule": { "name": "Coffee", "pattern": "CAFE", "accountId": "account-1" },
            "extra": "sensitive"
        }));
        assert_eq!(sanitized, serde_json::json!({ "rule": "[redacted]" }));
    }
}
