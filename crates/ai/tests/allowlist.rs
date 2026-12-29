//! Tool allowlist contract evals.
//!
//! When a chat thread is created, its provider config carries a
//! `tools_allowlist` snapshot. Two paths matter:
//!
//! - `DEFAULT_TOOLS_ALLOWLIST` — what new threads get out of the box.
//! - `normalize_tools_allowlist` — expands legacy "visible-tool" lists into
//!   the actual backend tools each capability group covers.
//!
//! Drift between either of these and the registered tools is the most common
//! cause of "I added a tool and the agent never calls it."
#![allow(clippy::unwrap_used, clippy::panic, reason = "test code")]

use wealthfolio_ai::types::{normalize_tools_allowlist, DEFAULT_TOOLS_ALLOWLIST};

#[test]
fn default_allowlist_includes_all_categorization_tools() {
    for tool in [
        "list_categorization_context",
        "propose_transaction_categories",
        "create_categorization_rule",
    ] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing {tool} — new chat threads won't have access to it",
        );
    }
}

#[test]
fn default_allowlist_includes_all_asset_classification_tools() {
    for tool in [
        "list_asset_taxonomies",
        "get_asset_taxonomy_assignments",
        "prepare_asset_classification",
    ] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing {tool} - new chat threads won't have access to it",
        );
    }
}

#[test]
fn default_allowlist_includes_core_data_tools() {
    for tool in [
        "get_accounts",
        "get_holdings",
        "get_performance",
        "search_activities",
        "get_valuation_history",
        "get_income",
        "get_asset_allocation",
        "get_goals",
        "get_cash_balances",
    ] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing read-only tool {tool}",
        );
    }
}

#[test]
fn default_allowlist_includes_action_tools() {
    for tool in ["record_activity", "record_activities", "import_csv"] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing action tool {tool}",
        );
    }
}

#[test]
fn normalize_expands_transactions_group_to_full_set() {
    // Legacy chat threads stored only `search_activities` for the Transactions
    // capability — the normalizer expands that to the full action set.
    let tools = normalize_tools_allowlist(Some(vec!["search_activities".to_string()])).unwrap();

    for tool in [
        "record_activity",
        "record_activities",
        "import_csv",
        "propose_transaction_categories",
        "list_categorization_context",
        "create_categorization_rule",
    ] {
        assert!(
            tools.contains(&tool.to_string()),
            "normalize_tools_allowlist did not expand search_activities → {tool}; \
             group expansion is broken",
        );
    }
}

#[test]
fn normalize_expands_accounts_group_to_cash_balances() {
    let tools = normalize_tools_allowlist(Some(vec!["get_accounts".to_string()])).unwrap();
    assert!(tools.contains(&"get_cash_balances".to_string()));
}

#[test]
fn normalize_expands_holdings_group_to_alternative_assets() {
    let tools = normalize_tools_allowlist(Some(vec!["get_holdings".to_string()])).unwrap();
    assert!(tools.contains(&"list_alternative_assets".to_string()));
    assert!(DEFAULT_TOOLS_ALLOWLIST.contains(&"list_alternative_assets"));
}

#[test]
fn normalize_expands_allocation_group_to_allocation_drift() {
    let tools = normalize_tools_allowlist(Some(vec!["get_asset_allocation".to_string()])).unwrap();
    assert!(tools.contains(&"get_allocation_drift".to_string()));
}

#[test]
fn normalize_expands_allocation_group_to_allocation_targets() {
    let tools = normalize_tools_allowlist(Some(vec!["get_asset_allocation".to_string()])).unwrap();
    assert!(tools.contains(&"get_allocation_targets".to_string()));
}

#[test]
fn default_allowlist_includes_allocation_target_tools() {
    for tool in ["get_allocation_drift", "get_allocation_targets"] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing read-only tool {tool}",
        );
    }
}

#[test]
fn normalize_expands_full_data_set_to_health_status() {
    let tools = normalize_tools_allowlist(Some(vec![
        "get_accounts".to_string(),
        "get_holdings".to_string(),
        "search_activities".to_string(),
        "get_performance".to_string(),
        "get_income".to_string(),
        "get_asset_allocation".to_string(),
        "get_valuation_history".to_string(),
        "get_goals".to_string(),
    ]))
    .unwrap();
    assert!(
        tools.contains(&"get_health_status".to_string()),
        "full data-tool set should imply health status access",
    );
}

#[test]
fn default_allowlist_includes_spending_read_tools() {
    for tool in [
        "get_spending_context",
        "search_spending_transactions",
        "get_budget",
        "list_spending_events",
        "get_spending_report",
        "get_spending_insight",
        "get_event_spending_summaries",
        "list_payees",
        "get_recurring_payments",
        "prepare_payee_change",
        "prepare_transaction_payees",
        "prepare_recurring_payment_change",
    ] {
        assert!(
            DEFAULT_TOOLS_ALLOWLIST.contains(&tool),
            "DEFAULT_TOOLS_ALLOWLIST missing Spending tool {tool}",
        );
    }
}

#[test]
fn normalize_never_grants_spending_to_a_saved_allowlist() {
    // A saved allowlist predates the Spending card, so the user never chose to
    // share Spending data. Even the full legacy data set must not imply it.
    let tools = normalize_tools_allowlist(Some(vec![
        "get_accounts".to_string(),
        "get_holdings".to_string(),
        "search_activities".to_string(),
        "get_performance".to_string(),
        "get_income".to_string(),
        "get_asset_allocation".to_string(),
        "get_valuation_history".to_string(),
        "get_goals".to_string(),
    ]))
    .unwrap();
    assert!(
        !tools.iter().any(|tool| tool.contains("spending")
            || tool == "get_budget"
            || tool == "list_payees"
            || tool == "get_recurring_payments"
            || tool.starts_with("prepare_payee")
            || tool == "prepare_transaction_payees"
            || tool == "prepare_recurring_payment_change"),
        "{tools:?}",
    );
}

#[test]
fn normalize_adds_payee_tools_only_to_the_whole_spending_group() {
    let group: Vec<String> = [
        "get_spending_context",
        "search_spending_transactions",
        "get_budget",
        "list_spending_events",
        "get_spending_report",
        "get_spending_insight",
        "get_event_spending_summaries",
    ]
    .map(String::from)
    .to_vec();
    let tools = normalize_tools_allowlist(Some(group.clone())).unwrap();
    assert!(tools.contains(&"list_payees".to_string()));
    assert!(tools.contains(&"get_recurring_payments".to_string()));
    // Settings saved before the payee reads gain the reviews too.
    assert!(tools.contains(&"prepare_payee_change".to_string()));

    let partial =
        normalize_tools_allowlist(Some(vec!["get_spending_insight".to_string()])).unwrap();
    assert_eq!(partial, ["get_spending_insight"]);
}

#[test]
fn normalize_adds_spending_reviews_only_to_the_whole_spending_group() {
    let group: Vec<String> = [
        "get_spending_context",
        "search_spending_transactions",
        "get_budget",
        "list_spending_events",
        "get_spending_report",
        "get_spending_insight",
        "get_event_spending_summaries",
        "list_payees",
        "get_recurring_payments",
    ]
    .map(String::from)
    .to_vec();
    let tools = normalize_tools_allowlist(Some(group)).unwrap();
    for tool in [
        "prepare_payee_change",
        "prepare_transaction_payees",
        "prepare_recurring_payment_change",
    ] {
        assert!(tools.contains(&tool.to_string()), "{tool}");
    }

    // The payee reads without the rest of the group were picked by hand: the
    // list gains nothing.
    let partial = normalize_tools_allowlist(Some(vec![
        "list_payees".to_string(),
        "get_recurring_payments".to_string(),
    ]))
    .unwrap();
    assert_eq!(partial, ["list_payees", "get_recurring_payments"]);
}

#[test]
fn normalize_preserves_none_and_empty() {
    assert!(normalize_tools_allowlist(None).is_none());
    assert_eq!(
        normalize_tools_allowlist(Some(Vec::new())),
        Some(Vec::new()),
    );
}
