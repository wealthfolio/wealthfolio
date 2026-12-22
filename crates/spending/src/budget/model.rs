use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use super::pacing::{BudgetPace, PaceStatus};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetGroup {
    pub id: String,
    pub name: String,
    pub key: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub is_system: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBudgetGroup {
    pub id: Option<String>,
    pub name: String,
    pub key: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: Option<i32>,
    #[serde(default)]
    pub is_system: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBudgetGroup {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub color: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "deserialize_optional_string",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<i32>,
}

fn deserialize_optional_string<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_budget_group_roundtrip_preserves_omission_and_explicit_clear() {
        for input in [
            serde_json::json!({"name":"Renamed"}),
            serde_json::json!({"sortOrder":7}),
            serde_json::json!({"color":null,"icon":null}),
        ] {
            let patch: UpdateBudgetGroup = serde_json::from_value(input.clone()).expect("patch");
            let serialized = serde_json::to_value(patch).expect("serialize");
            assert_eq!(serialized, input);
            let restored: UpdateBudgetGroup =
                serde_json::from_value(serialized).expect("roundtrip");
            assert_eq!(restored.color, input.get("color").map(|_| None));
            assert_eq!(restored.icon, input.get("icon").map(|_| None));
        }
    }

    #[test]
    fn update_budget_group_preserves_explicit_null_nullable_fields() {
        let patch: UpdateBudgetGroup = serde_json::from_value(serde_json::json!({
            "color": null,
            "icon": null
        }))
        .expect("deserialize patch");

        assert_eq!(patch.color, Some(None));
        assert_eq!(patch.icon, Some(None));
    }

    #[test]
    fn update_budget_group_keeps_omitted_nullable_fields_as_none() {
        let patch: UpdateBudgetGroup =
            serde_json::from_value(serde_json::json!({})).expect("deserialize patch");

        assert_eq!(patch.color, None);
        assert_eq!(patch.icon, None);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetGroupAssignment {
    pub id: String,
    pub group_id: String,
    pub taxonomy_id: String,
    pub category_id: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBudgetGroupAssignment {
    pub id: Option<String>,
    pub group_id: String,
    #[serde(default = "default_spending_taxonomy")]
    pub taxonomy_id: String,
    pub category_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetTargetType {
    Category,
    GroupBuffer,
}

impl BudgetTargetType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::GroupBuffer => "group_buffer",
        }
    }
}

/// How a category's monthly target is expected to be spent across the month.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPacing {
    /// Spent gradually over the month (groceries, fuel).
    #[default]
    Linear,
    /// Spent once, on `due_day` (rent, a subscription).
    MonthlyOnDay,
}

impl BudgetPacing {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::MonthlyOnDay => "monthly_on_day",
        }
    }

    /// Unknown values read as `Linear`, the column default.
    pub fn from_db(value: &str) -> Self {
        match value {
            "monthly_on_day" => Self::MonthlyOnDay,
            _ => Self::Linear,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetTarget {
    pub id: String,
    pub period_key: String,
    pub target_type: BudgetTargetType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub group_id: Option<String>,
    pub amount: String,
    #[serde(default)]
    pub pacing: BudgetPacing,
    /// Day of month (1–31) for `MonthlyOnDay`; clamped to the month's length
    /// when pacing is computed. Always `None` for `Linear`.
    #[serde(default)]
    pub due_day: Option<i32>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBudgetTarget {
    pub id: Option<String>,
    pub period_key: String,
    pub target_type: BudgetTargetType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub group_id: Option<String>,
    pub amount: String,
    /// `None` keeps the pacing already stored for this row, or — for a new
    /// month override — inherits the category default's pacing.
    #[serde(default)]
    pub pacing: Option<BudgetPacing>,
    #[serde(default)]
    pub due_day: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetRolloverTargetType {
    Category,
    Group,
}

impl BudgetRolloverTargetType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Category => "category",
            Self::Group => "group",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetRolloverSetting {
    pub id: String,
    pub target_type: BudgetRolloverTargetType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub group_id: Option<String>,
    pub enabled: bool,
    pub start_month: String,
    pub starting_balance: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBudgetRolloverSetting {
    pub id: Option<String>,
    pub target_type: BudgetRolloverTargetType,
    pub taxonomy_id: Option<String>,
    pub category_id: Option<String>,
    pub group_id: Option<String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    pub start_month: String,
    pub starting_balance: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetCategoryRow {
    pub taxonomy_id: String,
    pub category_id: String,
    pub group_id: Option<String>,
    pub parent_id: Option<String>,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub target: f64,
    pub actual: f64,
    pub rollover_in: f64,
    pub rollover_out: f64,
    pub remaining: f64,
    pub overspent: bool,
    pub has_default_target: bool,
    pub has_month_override: bool,
    pub rollover_enabled: bool,
    /// Effective pacing for this period (month override → default → linear).
    pub pacing: BudgetPacing,
    pub due_day: Option<i32>,
    /// Pace of a spending row in a month view; `None` for the default
    /// period and for income rows.
    pub expected_to_date: Option<f64>,
    pub projected: Option<f64>,
    pub pace_status: Option<PaceStatus>,
}

/// A group is where categories are listed, not how their money counts. Its
/// planned, actual, remaining, overspent and rollover figures cover expense
/// categories and the buffer only (consumption, a limit); savings categories
/// listed in it add to `savings_target_total` and `savings_actual` instead
/// (a goal).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetGroupRow {
    pub group: BudgetGroup,
    pub category_target_total: f64,
    pub buffer: f64,
    pub planned_total: f64,
    pub actual: f64,
    pub rollover_in: f64,
    pub rollover_out: f64,
    pub remaining: f64,
    pub overspent: bool,
    pub rollover_enabled: bool,
    pub savings_target_total: f64,
    pub savings_actual: f64,
    pub categories: Vec<BudgetCategoryRow>,
}

/// `spending_*` is consumption: expense categories plus group buffers.
/// `savings_*` is the savings goal and the money moved to savings. The plan's total
/// allocation, to compare with income, is `spending_planned + savings_planned`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetTotals {
    pub spending_planned: f64,
    pub spending_actual: f64,
    pub spending_remaining: f64,
    pub savings_planned: f64,
    pub savings_actual: f64,
    pub income_planned: f64,
    pub income_actual: f64,
    pub group_buffer: f64,
    pub rollover_in: f64,
    pub rollover_out: f64,
    pub overspent_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSnapshotState {
    pub groups: Vec<BudgetGroup>,
    pub group_assignments: Vec<BudgetGroupAssignment>,
    pub targets: Vec<BudgetTarget>,
    pub rollover_settings: Vec<BudgetRolloverSetting>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSnapshotComputed {
    #[serde(default)]
    pub calculation_quality: crate::CalculationQuality,
    pub currency: String,
    pub period_key: String,
    pub fx_as_of: Option<String>,
    pub group_rows: Vec<BudgetGroupRow>,
    pub ungrouped_rows: Vec<BudgetCategoryRow>,
    pub income_rows: Vec<BudgetCategoryRow>,
    pub totals: BudgetTotals,
    /// Month-level pace and the on-track status every surface shows; `None`
    /// for the default period.
    #[serde(default)]
    pub pace: Option<BudgetPace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BudgetSnapshot {
    pub state: BudgetSnapshotState,
    pub computed: BudgetSnapshotComputed,
}

impl BudgetSnapshot {
    pub fn empty(period_key: String, currency: String) -> Self {
        Self {
            state: BudgetSnapshotState {
                groups: Vec::new(),
                group_assignments: Vec::new(),
                targets: Vec::new(),
                rollover_settings: Vec::new(),
            },
            computed: BudgetSnapshotComputed {
                calculation_quality: Default::default(),
                currency,
                period_key,
                fx_as_of: None,
                group_rows: Vec::new(),
                ungrouped_rows: Vec::new(),
                income_rows: Vec::new(),
                totals: BudgetTotals::default(),
                pace: None,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CopyMonthRequest {
    pub source_period_key: String,
    pub target_period_key: String,
    #[serde(default)]
    pub overwrite: bool,
}

fn default_spending_taxonomy() -> String {
    "spending_categories".to_string()
}

fn default_enabled() -> bool {
    true
}

/// One explicitly reviewed operation. Each agent commit is atomic; independent
/// operations remain separate reviews rather than a claimed whole-budget batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "operation",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum BudgetOperation {
    SetTarget {
        target: NewBudgetTarget,
    },
    RemoveTarget {
        id: String,
    },
    CopyTargets {
        source_period_key: String,
        target_period_key: String,
        overwrite: bool,
    },
    CreateGroup {
        group: NewBudgetGroup,
    },
    UpdateGroup {
        id: String,
        changes: UpdateBudgetGroup,
    },
    DeleteGroup {
        id: String,
        reassign_to_group_id: String,
    },
    AssignCategory {
        /// Absent in callers older than savings support, which only moved
        /// expense categories.
        #[serde(default = "default_spending_taxonomy")]
        taxonomy_id: String,
        category_id: String,
        group_id: String,
    },
    SetRollover {
        setting: NewBudgetRolloverSetting,
    },
    RemoveRollover {
        id: String,
    },
    ResetGroups,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BudgetReview {
    pub expected: BudgetSnapshotState,
    pub operation: BudgetOperation,
    pub period_key: String,
    pub currency: String,
}
