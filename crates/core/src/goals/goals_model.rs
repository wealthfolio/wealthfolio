//! Goals domain models.

use crate::planning::retirement::{
    compare_market_paths, replay_market_path, MarketPathYear, PairedMarketRisk, RetirementOverview,
    RetirementPlan, RetirementTimingMode, TaxBucketBalances,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Domain model representing a goal
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    pub id: String,
    pub goal_type: String,
    pub title: String,
    pub description: Option<String>,
    pub target_amount: Option<f64>,
    pub status_lifecycle: String,
    pub status_health: String,
    pub priority: i32,
    pub cover_image_key: Option<String>,
    pub currency: Option<String>,
    pub start_date: Option<String>,
    pub target_date: Option<String>,
    pub summary_current_value: Option<f64>,
    pub summary_progress: Option<f64>,
    pub projected_completion_date: Option<String>,
    /// For a retirement goal, in today's money, like its summary target.
    pub projected_value_at_target_date: Option<f64>,
    pub created_at: String,
    pub updated_at: String,
    /// For a retirement goal, the capital needed at the goal age in today's money, so
    /// it compares with the current value.
    pub summary_target_amount: Option<f64>,
}

/// Same goal object on the wire; an omitted deadline preserves it while explicit
/// null clears it. Presence information is not persisted in Goal records.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalUpdate {
    #[serde(default, deserialize_with = "deserialize_target_date")]
    pub target_date: Option<Option<String>>,
    #[serde(flatten)]
    pub goal: Goal,
}

fn deserialize_target_date<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

impl From<Goal> for GoalUpdate {
    fn from(goal: Goal) -> Self {
        Self {
            target_date: goal.target_date.clone().map(Some),
            goal,
        }
    }
}

/// Input model for creating a new goal
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NewGoal {
    pub id: Option<String>,
    pub goal_type: String,
    pub title: String,
    pub description: Option<String>,
    pub target_amount: Option<f64>,
    pub status_lifecycle: Option<String>,
    pub status_health: Option<String>,
    pub priority: Option<i32>,
    pub cover_image_key: Option<String>,
    pub currency: Option<String>,
    pub start_date: Option<String>,
    pub target_date: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// Domain model for goal funding rules (stored in goals_allocation table)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GoalFundingRule {
    pub id: String,
    pub goal_id: String,
    pub account_id: String,
    pub share_percent: f64,
    pub tax_bucket: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Input for saving funding rules for a goal
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GoalFundingRuleInput {
    pub account_id: String,
    pub share_percent: f64,
    pub tax_bucket: Option<String>,
}

/// Summary fields written back to goal root after summary computation.
#[derive(Debug, Clone)]
pub struct GoalSummaryUpdate {
    pub summary_target_amount: Option<f64>,
    pub summary_current_value: Option<f64>,
    pub summary_progress: Option<f64>,
    pub projected_completion_date: Option<String>,
    pub projected_value_at_target_date: Option<f64>,
    pub status_health: String,
}

/// Scoped notification after summary writes or goal-input edits. Portfolio-only
/// refreshes don't require clients to reload unchanged plans and funding rules.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalSummariesUpdated {
    pub goal_ids: Vec<String>,
    pub inputs_changed: bool,
}

/// Domain model for a goal plan (1:1 with goal for complex goal types)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GoalPlan {
    pub goal_id: String,
    pub plan_kind: String,
    pub planner_mode: Option<String>,
    pub settings_json: String,
    pub summary_json: String,
    pub version: i32,
    pub created_at: String,
    pub updated_at: String,
}

/// Input model for creating/updating a goal plan
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SaveGoalPlan {
    pub goal_id: String,
    pub plan_kind: String,
    pub planner_mode: Option<String>,
    pub settings_json: String,
    pub summary_json: Option<String>,
    /// The revision this save was made from. When given, the save is refused unless
    /// the stored plan is still at it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_version: Option<i32>,
}

/// Backend-owned retirement simulation inputs derived from a goal plan and funding rules.
#[derive(Debug, Clone)]
pub struct PreparedRetirementSimulationInput {
    pub plan: RetirementPlan,
    pub current_portfolio: f64,
    pub planner_mode: RetirementTimingMode,
    /// The revision of the saved plan these inputs were read from.
    pub plan_version: i32,
}

/// The changes a comparison may make to the saved retirement plan. Any other field is
/// refused, so a comparison cannot quietly work from different assumptions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetirementProposal {
    /// The age to retire at, or to want to in FIRE mode.
    #[serde(default)]
    pub retirement_age: Option<u32>,
    /// Ordinary monthly saving. Contributions to pension funds stay as saved.
    #[serde(default)]
    pub monthly_contribution: Option<f64>,
    /// Recurring spending as a share of what is saved: 0.9 spends a tenth less.
    /// One-time bills stay the amounts entered.
    #[serde(default)]
    pub recurring_spending_factor: Option<f64>,
}

/// A reviewed proposal to save, with what its comparison was worked out from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApplyRetirementProposal {
    pub proposal: RetirementProposal,
    pub plan_version: i32,
    pub portfolio_now: f64,
    pub tax_bucket_balances: TaxBucketBalances,
}

/// The saved plan and a proposal, worked out from one plan revision and one set of
/// account values.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetirementComparison {
    pub saved: RetirementOverview,
    pub proposal: RetirementOverview,
    /// The revision of the saved plan both were worked out from.
    pub plan_version: i32,
}

/// A saved plan and the same plan with a proposal's changes, with the money both
/// start from: what a simulation of the two runs on.
#[derive(Debug, Clone)]
pub struct RetirementProposalPlans {
    pub saved: RetirementPlan,
    pub proposal: RetirementPlan,
    pub current_portfolio: f64,
    pub planner_mode: RetirementTimingMode,
}

impl RetirementProposalPlans {
    /// Both plans across the same `n_sims` market paths. Heavy: run it off the async
    /// workers.
    pub fn market_risk(&self, n_sims: u32) -> PairedMarketRisk {
        compare_market_paths(
            &self.saved,
            &self.proposal,
            self.current_portfolio,
            n_sims,
            self.planner_mode,
        )
    }

    /// Market path `path` of both plans, year by year.
    pub fn market_path(&self, path: u32) -> PairedMarketPath {
        let years = |plan: &RetirementPlan| {
            replay_market_path(plan, self.current_portfolio, self.planner_mode, path)
        };
        PairedMarketPath {
            saved: years(&self.saved),
            proposal: years(&self.proposal),
        }
    }
}

/// One market path as the saved plan and the proposal each go through it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedMarketPath {
    pub saved: Vec<MarketPathYear>,
    pub proposal: Vec<MarketPathYear>,
}

/// Account valuations map: account_id → total value in base currency
pub type AccountValuationMap = HashMap<String, f64>;
