//! Create Categorization Rule tool.
//!
//! When a user gives a "save this for next time" hint (e.g. "T&T is groceries",
//! "treat coffee shops as food/coffee"), the agent calls this to draft a
//! `categorization_rule` row for user review. The in-app confirmation widget
//! or the MCP commit tool persists the rule only after user confirmation.

use log::debug;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;

use crate::env::AgentEnvironment;
use crate::scope::AgentScope;
use crate::tool::{AgentTool, AgentToolAccess, AgentToolError, AgentToolResult};
use wealthfolio_spending::categorization_rules::{
    compile_regex_pattern, validate_rule_payees, NewCategorizationRule, RuleMatchType,
    MAX_REGEX_PATTERN_LEN,
};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCategorizationRuleArgs {
    /// Short human-readable rule name (shown in Spending Settings). Optional —
    /// when omitted, the tool generates "{pattern} → {category_path}".
    #[serde(default)]
    pub name: Option<String>,
    /// Substring/pattern to match against the transaction's notes, bank
    /// description and imported payee name; one match is enough. Contains,
    /// starts_with, and exact matches are case-insensitive. For `matchType:
    /// "regex"` this is a Rust regex and is case-sensitive unless the pattern
    /// includes an inline flag such as `(?i)`.
    #[serde(default)]
    pub pattern: String,
    /// "contains" (default) | "starts_with" | "exact" | "regex". Use "contains" unless
    /// the user explicitly asks for stricter matching. Not used with
    /// `matchPayeeId`.
    #[serde(default)]
    pub match_type: Option<String>,
    /// Stable category key from the activity-scope taxonomy (e.g. "groceries",
    /// "food_dining_restaurants"). Get this from `list_categorization_context.taxonomies`.
    #[serde(default)]
    pub category_key: String,
    /// Taxonomy ID containing `categoryKey`. Required with it because keys are
    /// only unique within a taxonomy.
    #[serde(default)]
    pub taxonomy_id: String,
    /// Payee the rule sets, in place of a category.
    #[serde(default)]
    pub payee_id: Option<String>,
    /// Name of the payee the rule sets, in place of `payeeId`, for one that
    /// may not exist yet. An existing payee with that name is used as is.
    #[serde(default)]
    pub payee_name: Option<String>,
    /// Payee the rule matches, in place of `pattern`.
    #[serde(default)]
    pub match_payee_id: Option<String>,
    /// Optional: restrict to one activity type (e.g. "WITHDRAWAL"). Usually omit.
    #[serde(default)]
    pub activity_type: Option<String>,
    /// Optional: restrict the rule to one account. Omit for a global rule.
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCategorizationRuleOutput {
    pub draft_status: String,
    pub rule_id: Option<String>,
    pub rule: NewCategorizationRule,
    /// Empty for a rule that only sets a payee.
    pub category_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payee_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_payee_name: Option<String>,
    /// A payee the rule sets that doesn't exist yet. Saving the draft
    /// creates it first, then the rule with its ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_payee_name: Option<String>,
    pub account_name: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<String>,
}

const CREATE_CATEGORIZATION_RULE_DESCRIPTION: &str =
    "Draft a persistent categorization rule for user confirmation. Call this when the user gives a \
     generalizable hint like 'T&T is groceries', 'treat coffee shops as food', \
     'gym charges are health'. The rule is not saved by this tool. \
     \n\nWORKFLOW: In the in-app assistant, render the confirmation widget and stop; \
     the widget saves the rule when confirmed. In an external MCP client, show \
     the returned draft to the user and, after confirmation, pass its `rule` \
     object to `commit_reviewed_categorization_rule`. \
     \n\nUse `pattern: \"T&T\"` with default `matchType: \"contains\"` for typical \
     merchant-name hints. Get both `taxonomyId` and `categoryKey` from the `taxonomies` \
     list returned by `list_categorization_context`. When the hint names one of its \
     `payees`, pass that payee as `matchPayeeId` instead of a pattern: it matches \
     every transaction that has that payee, or a payee merged into it. To make a text set a payee, pass `pattern` with \
     `payeeId`, or `payeeName` when no such payee exists yet (it is created when the \
     rule is saved), and no category: a rule sets a payee or a category, not both. If \
     the user scopes the hint to an \
     account, pass that account's ID as `accountId`.";

pub struct CreateCategorizationRule;

impl CreateCategorizationRule {
    pub(crate) async fn build_output(
        env: &dyn AgentEnvironment,
        args: CreateCategorizationRuleArgs,
    ) -> Result<CreateCategorizationRuleOutput, AgentToolError> {
        debug!(
            "create_categorization_rule called: pattern_len={}",
            args.pattern.chars().count()
        );

        let nonblank = |id: &Option<String>| {
            let id = id.as_deref().map(str::trim).filter(|id| !id.is_empty());
            id.map(str::to_string)
        };
        let mut payee_id = nonblank(&args.payee_id);
        let match_payee_id = nonblank(&args.match_payee_id);
        let mut new_payee_name = None;
        if let Some(name) = nonblank(&args.payee_name) {
            if payee_id.is_some() {
                return Err(AgentToolError::InvalidInput(
                    "Give payeeId or payeeName, not both".to_string(),
                ));
            }
            let name = wealthfolio_spending::payees::validate_payee_name(&name)
                .map_err(|err| AgentToolError::InvalidInput(err.to_string()))?;
            let directory = env
                .cash_activity_service()
                .payee_directory()
                .await
                .map_err(|_| AgentToolError::ExecutionFailed("Unable to resolve payees".into()))?;
            match directory.find_by_name(&name) {
                Some(payee) => payee_id = Some(payee.id.clone()),
                None => new_payee_name = Some(name),
            }
        }
        let payee_name = match &payee_id {
            Some(id) => Some(super::commit_categorization_rule::payee_name(env, id).await?),
            None => new_payee_name.clone(),
        };
        let match_payee_name = match &match_payee_id {
            Some(id) => Some(super::commit_categorization_rule::payee_name(env, id).await?),
            None => None,
        };
        let pattern = match &match_payee_id {
            Some(_) => String::new(),
            None => args.pattern.trim().to_string(),
        };
        if pattern.is_empty() && match_payee_id.is_none() {
            return Err(AgentToolError::ExecutionFailed(
                "pattern is required unless matchPayeeId is given".to_string(),
            ));
        }
        if pattern.len() > MAX_REGEX_PATTERN_LEN {
            return Err(AgentToolError::ExecutionFailed(format!(
                "pattern must be {MAX_REGEX_PATTERN_LEN} characters or fewer"
            )));
        }
        let has_category = (payee_id.is_none() && new_payee_name.is_none())
            || !args.category_key.trim().is_empty()
            || !args.taxonomy_id.trim().is_empty();
        if has_category && args.category_key.trim().is_empty() {
            return Err(AgentToolError::ExecutionFailed(
                "categoryKey is required and cannot be empty".to_string(),
            ));
        }
        if has_category && args.taxonomy_id.trim().is_empty() {
            return Err(AgentToolError::ExecutionFailed(
                "taxonomyId is required and cannot be empty".to_string(),
            ));
        }

        // Resolve (taxonomy_id, category_key) → (category_id, path) using the live taxonomy.
        let tax_service = env.taxonomy_service();
        let taxonomies = tax_service
            .get_taxonomies_with_categories()
            .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;

        let mut key_lookup: HashMap<(String, String), (String, Vec<String>)> = HashMap::new();
        for entry in &taxonomies {
            if entry.taxonomy.scope != "activity"
                || !wealthfolio_core::taxonomies::TRANSACTION_CATEGORY_TAXONOMY_IDS
                    .contains(&entry.taxonomy.id.as_str())
            {
                continue;
            }
            let cats_by_id: HashMap<&str, &_> = entry
                .categories
                .iter()
                .map(|c| (c.id.as_str(), c))
                .collect();
            for cat in &entry.categories {
                let mut parts = vec![cat.name.clone()];
                let mut cur = cat.parent_id.as_deref();
                let mut depth = 0;
                while let Some(pid) = cur {
                    if depth > 8 {
                        break;
                    }
                    if let Some(parent) = cats_by_id.get(pid) {
                        parts.push(parent.name.clone());
                        cur = parent.parent_id.as_deref();
                    } else {
                        break;
                    }
                    depth += 1;
                }
                parts.reverse();
                key_lookup.insert(
                    (entry.taxonomy.id.clone(), cat.key.clone()),
                    (cat.id.clone(), parts),
                );
            }
        }

        let taxonomy_id = args.taxonomy_id.trim().to_string();
        let category_key = args.category_key.trim().to_string();
        let category = key_lookup.get(&(taxonomy_id.clone(), category_key));
        if has_category && category.is_none() {
            return Err(AgentToolError::ExecutionFailed(
                "Unknown transaction category; select one from category discovery".into(),
            ));
        }

        let match_type = match args.match_type.as_deref().map(str::trim) {
            _ if match_payee_id.is_some() => RuleMatchType::Payee,
            Some(s) if !s.is_empty() => RuleMatchType::try_parse(s)
                .ok_or_else(|| AgentToolError::ExecutionFailed("Unsupported matchType".into()))?,
            None => RuleMatchType::Contains,
            Some(_) => RuleMatchType::Contains,
        };
        validate_rule_payees(
            match_type,
            payee_id.as_deref().or(new_payee_name.as_deref()),
            match_payee_id.as_deref(),
            category.map(|(id, _)| id.as_str()),
        )
        .map_err(|err| AgentToolError::InvalidInput(err.to_string()))?;
        if matches!(match_type, RuleMatchType::Regex) {
            compile_regex_pattern(&pattern).map_err(|_| {
                AgentToolError::ExecutionFailed("invalid regex pattern".to_string())
            })?;
        }

        let category_path = category
            .map(|(_, path)| path.join(" / "))
            .unwrap_or_default();
        let condition = match_payee_name.as_deref().unwrap_or(&pattern);
        let result = [payee_name.as_deref(), Some(category_path.as_str())]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ");

        // Default name when missing or whitespace: "{condition} → {result}".
        let name = args
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{condition} → {result}"));

        let account_id = args
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let account_name = if let Some(account_id) = account_id.as_deref() {
            if !env
                .cash_activity_service()
                .spending_account_ids()
                .await
                .map_err(|_| {
                    AgentToolError::ExecutionFailed("Unable to resolve Spending scope".into())
                })?
                .iter()
                .any(|id| id == account_id)
            {
                return Err(AgentToolError::InvalidInput(
                    "Rule account is outside effective Spending scope".into(),
                ));
            }
            let account = env
                .account_service()
                .get_account(account_id)
                .map_err(|e| AgentToolError::ExecutionFailed(e.to_string()))?;
            Some(account.name)
        } else {
            None
        };

        let message = format!("Drafted rule: anything matching \"{condition}\" will be {result}.");
        let new_rule = NewCategorizationRule {
            id: Some(Uuid::now_v7().to_string()),
            name,
            pattern,
            match_type,
            taxonomy_id: category.map(|_| taxonomy_id),
            category_id: category.map(|(id, _)| id.clone()),
            activity_type: args.activity_type,
            amount_op: None,
            amount_value: None,
            amount_value2: None,
            priority: 0,
            is_global: account_id.is_none(),
            account_id,
            payee_id,
            match_payee_id,
            preset_id: None,
            preset_rule_key: None,
            preset_version: None,
        };
        // Refused now rather than when the user saves the draft.
        super::commit_categorization_rule::validate_draft_with(
            &new_rule,
            new_payee_name.as_deref(),
        )?;

        Ok(CreateCategorizationRuleOutput {
            draft_status: "draft".to_string(),
            rule_id: None,
            rule: new_rule,
            category_path,
            payee_name,
            match_payee_name,
            new_payee_name,
            account_name,
            message,
            submitted: None,
            submitted_at: None,
        })
    }
}

#[async_trait::async_trait]
impl AgentTool for CreateCategorizationRule {
    fn name(&self) -> &'static str {
        "create_categorization_rule"
    }

    fn description(&self) -> &'static str {
        CREATE_CATEGORIZATION_RULE_DESCRIPTION
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Short rule name shown in settings. Default: derive from pattern, e.g. \"T&T → Groceries\"."
                },
                "pattern": {
                    "type": "string",
                    "description": "Substring/pattern matched against the transaction's notes, bank description and imported payee name; one match is enough. contains/starts_with/exact are case-insensitive; regex is a Rust regex and is case-sensitive unless it uses an inline flag like (?i). For \"contains\" matchType use a distinctive merchant fragment (e.g. \"T&T\", \"COBS BREAD\")."
                },
                "matchType": {
                    "type": "string",
                    "enum": ["contains", "starts_with", "exact", "regex"],
                    "description": "Default \"contains\". Use stricter modes only if user asked. Not used with matchPayeeId."
                },
                "matchPayeeId": {
                    "type": "string",
                    "description": "Match this payee, from the payees in list_categorization_context, instead of a pattern. Not together with payeeId."
                },
                "payeeId": {
                    "type": "string",
                    "description": "Set this payee, from the payees in list_categorization_context, on what the pattern matches. Not together with a category."
                },
                "payeeName": {
                    "type": "string",
                    "description": "Set the payee with this name on what the pattern matches, in place of payeeId, when the user names a payee that may not exist yet. An existing payee with that name is used; otherwise it is created when the rule is saved. Not together with a category."
                },
                "categoryKey": {
                    "type": "string",
                    "description": "Category key from the activity-scope taxonomies (e.g. \"groceries\")."
                },
                "taxonomyId": {
                    "type": "string",
                    "description": "Taxonomy ID containing categoryKey. Required with it because category keys are taxonomy-scoped."
                },
                "activityType": {
                    "type": "string",
                    "description": "Optional activity-type narrowing (e.g. WITHDRAWAL). Usually omit."
                },
                "accountId": {
                    "type": "string",
                    "description": "Optional account ID when the user explicitly scopes the rule to one account."
                }
            },
            "required": []
        })
    }

    fn required_scopes(&self) -> &'static [AgentScope] {
        &[AgentScope::SpendingRead]
    }

    fn access_level(&self) -> AgentToolAccess {
        AgentToolAccess::Suggest
    }

    fn sanitize_args_for_audit(&self, args: &serde_json::Value) -> serde_json::Value {
        // `pattern` and `name` echo the user's real merchant/transaction text,
        // and `accountId` is identifying. Keep only the structural fields (match
        // type + target category) so the audit row records what kind of rule was
        // created without persisting the spending-pattern string. Allowlist, so
        // any future arg is excluded by default rather than leaked.
        let mut redacted = serde_json::Map::new();
        if let Some(obj) = args.as_object() {
            for key in ["matchType", "categoryKey", "taxonomyId", "activityType"] {
                if let Some(value) = obj.get(key) {
                    redacted.insert(key.to_string(), value.clone());
                }
            }
            if obj.contains_key("pattern") {
                redacted.insert("pattern".to_string(), serde_json::json!("[redacted]"));
            }
            if obj.contains_key("name") {
                redacted.insert("name".to_string(), serde_json::json!("[redacted]"));
            }
        }
        serde_json::Value::Object(redacted)
    }

    async fn call(
        &self,
        env: Arc<dyn AgentEnvironment>,
        args: serde_json::Value,
    ) -> Result<AgentToolResult, AgentToolError> {
        let args: CreateCategorizationRuleArgs = serde_json::from_value(args)?;
        let output = CreateCategorizationRule::build_output(env.as_ref(), args).await?;
        Ok(AgentToolResult {
            content: serde_json::to_value(output)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Schema contract: the arguments of saved chat threads stay valid, so
    /// fields keep their names and none becomes required.
    #[test]
    fn schema_keeps_its_fields_and_requires_none_of_them_alone() {
        let json = CreateCategorizationRule.input_schema();
        for field in ["name", "pattern", "matchType", "taxonomyId", "categoryKey"] {
            assert!(json["properties"][field].is_object(), "{field}");
        }
        // Which fields are needed depends on the rule: `matchPayeeId` takes the
        // place of `pattern`, and `payeeId` takes the place of the category.
        assert_eq!(json["required"], serde_json::json!([]));
    }

    #[test]
    fn audit_redaction_drops_pattern_and_name() {
        let args = serde_json::json!({
            "name": "T&T → Groceries",
            "pattern": "COBS BREAD",
            "matchType": "contains",
            "categoryKey": "groceries",
            "taxonomyId": "spending_categories",
            "accountId": "acct-1",
        });
        let redacted = CreateCategorizationRule.sanitize_args_for_audit(&args);
        // Structural fields are kept for a useful audit trail.
        assert_eq!(redacted["categoryKey"], serde_json::json!("groceries"));
        assert_eq!(redacted["matchType"], serde_json::json!("contains"));
        // The user's merchant/transaction text must never be persisted.
        assert_eq!(redacted["pattern"], serde_json::json!("[redacted]"));
        assert_eq!(redacted["name"], serde_json::json!("[redacted]"));
        assert!(!redacted.to_string().contains("COBS BREAD"));
        // Identifying / unrecognized fields are dropped by the allowlist.
        assert!(redacted.get("accountId").is_none());
    }

    #[test]
    fn schema_match_type_enum_matches_rule_match_type_variants() {
        let json = CreateCategorizationRule.input_schema();
        let allowed = json["properties"]["matchType"]["enum"]
            .as_array()
            .expect("matchType.enum is an array")
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        // Must match exactly the variants of RuleMatchType — drift here means the
        // agent will produce values the parser quietly remaps to "contains".
        for variant in &["contains", "starts_with", "exact", "regex"] {
            assert!(
                allowed.contains(&variant.to_string()),
                "matchType.enum missing {variant}",
            );
        }
        assert_eq!(allowed.len(), 4, "no extra/missing enum variants");
    }

    /// Args deserialization contract: the agent's tool call (camelCase JSON) must
    /// round-trip into our snake_case Rust struct without surprises.
    #[test]
    fn args_deserialize_from_camel_case_minimal() {
        let json = serde_json::json!({
            "name": "T&T → Groceries",
            "pattern": "T&T",
            "taxonomyId": "spending_categories",
            "categoryKey": "groceries",
        });
        let args: CreateCategorizationRuleArgs = serde_json::from_value(json).unwrap();
        assert_eq!(args.pattern, "T&T");
        assert_eq!(args.taxonomy_id, "spending_categories");
        assert_eq!(args.category_key, "groceries");
        assert_eq!(args.match_type, None);
        assert_eq!(args.activity_type, None);
        assert_eq!(args.account_id, None);
    }

    #[test]
    fn args_deserialize_with_all_fields() {
        let json = serde_json::json!({
            "name": "Cobs → Groceries",
            "pattern": "COBS BREAD",
            "matchType": "starts_with",
            "taxonomyId": "spending_categories",
            "categoryKey": "groceries",
            "activityType": "WITHDRAWAL",
            "accountId": "account-1",
        });
        let args: CreateCategorizationRuleArgs = serde_json::from_value(json).unwrap();
        assert_eq!(args.match_type.as_deref(), Some("starts_with"));
        assert_eq!(args.activity_type.as_deref(), Some("WITHDRAWAL"));
        assert_eq!(args.account_id.as_deref(), Some("account-1"));
    }

    #[test]
    fn args_deserialize_without_name_uses_default() {
        // The agent must be able to omit `name` per schema.
        let json = serde_json::json!({
            "pattern": "T&T",
            "taxonomyId": "spending_categories",
            "categoryKey": "groceries",
        });
        let args: CreateCategorizationRuleArgs = serde_json::from_value(json).unwrap();
        assert_eq!(args.name, None);
    }
}
