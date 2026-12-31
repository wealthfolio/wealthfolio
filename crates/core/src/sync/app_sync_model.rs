//! App/device sync domain models and adapter contracts.

use serde::{Deserialize, Serialize};

/// Canonical list of local tables that participate in app-side device sync.
/// Order matters: parent tables before children (FK dependencies).
pub const APP_SYNC_TABLES: &[&str] = &[
    // Base tables (no FK deps)
    "platforms",
    "assets",
    // Per-addon key-value storage. Composite PK (addon_id, key), no FK deps.
    "addon_storage",
    // No FK deps
    "market_data_custom_providers",
    // Depends on: assets
    "quotes",
    "goals",
    "goal_plans",
    "ai_threads",
    "contribution_limits",
    // Depends on: platforms
    "accounts",
    // Spending payees. No FK deps: every reference to a payee is a plain ID.
    "spending_payees",
    // Images of assets, platforms, accounts, goals and payees: no foreign keys,
    // after its owners so a restore clears it before their delete triggers run.
    "entity_images",
    // Depends on: accounts
    "import_runs",
    // Depends on: accounts, assets, import_runs
    "activities",
    // No FK deps
    "import_templates",
    // Spending settings only; storage filters to spending.* keys.
    "app_settings",
    // Spending budget groups have no FK deps.
    "budget_groups",
    // Spending event types — no FK deps.
    "spending_event_types",
    // Depends on: import_templates
    "import_account_templates",
    // No FK deps (base table)
    "taxonomies",
    // Depends on: taxonomies
    "taxonomy_categories",
    // Depends on: assets, taxonomy_categories
    "asset_taxonomy_assignments",
    // Spending activity↔category join. Depends on: activities, taxonomies, taxonomy_categories
    "activity_taxonomy_assignments",
    // Spending activity split lines. Depends on: activities, taxonomies, taxonomy_categories
    "spending_activity_splits",
    // Spending categorization rules. Depends on: accounts (optional FK), taxonomies, taxonomy_categories
    "spending_categorization_rules",
    // Preset rule deletion memory. Depends logically on spending_categorization_rules payloads.
    "spending_preset_rule_deletions",
    // Spending events. Depends on: spending_event_types
    "spending_events",
    // Spending activity↔event tag. Depends on: activities, spending_events
    "spending_activity_events",
    // Payee merges and subscriptions. No FK deps, as above.
    "spending_payee_merges",
    "spending_subscriptions",
    // Spending activity↔payee row. Depends on: activities
    "spending_activity_payees",
    // Depends on: budget_groups, taxonomy_categories
    "budget_group_assignments",
    "budget_targets",
    "budget_rollover_settings",
    // Depends on: accounts, goals
    "goals_allocation",
    // Depends on: ai_threads
    "ai_messages",
    // Depends on: ai_threads
    "ai_thread_tags",
    // No FK deps (account_id has no FK constraint)
    "holdings_snapshots",
    // Depends on: holdings_snapshots, assets
    "snapshot_positions",
    // No FK deps
    "portfolios",
    // Depends on: portfolios, accounts
    "portfolio_accounts",
    // Depends on: taxonomy_categories, portfolios/accounts by optional scope.
    "allocation_targets",
    // Depends on: allocation_targets, taxonomy_categories.
    "allocation_target_weights",
    // Depends on: allocation_targets.
    "allocation_target_constraints",
];

/// Schema version stamped on uploaded snapshots. Version 4 uses compressed binary
/// encryption and includes broker holdings, activities and their import records.
/// Older clients must not restore it with their manual-only import filters.
/// Version 5 includes recurring contribution limits and per-limit exclusions. Do not
/// reuse older snapshots that cannot preserve these settings. Version 6 includes
/// permanent category-merge redirects; older restore filters would discard them.
/// Version 7 requires atomic merge receipts with budget origins, preserving
/// independently merged amounts when overlapping operations are replayed.
/// Version 8 adds `activities.description`, replaces `asset_logos` with
/// `entity_images`, and adds the payee tables and the rules' payee columns,
/// which ship in the same release. From version 8 a snapshot is restored only
/// at the app's own version: an older one would drop what it lacks.
/// Version 9 keeps an account's Spending choice in its `meta` instead of the
/// `spending.account_ids` setting, which older data would leave unread.
/// Version 10 includes complete built-in spending, income, and savings category
/// lists in snapshots; pre-fix v9 snapshots omit `cat_*` built-ins and must not
/// be restored into a v10 reader.
pub const SNAPSHOT_SCHEMA_VERSION: i32 = 10;

/// Longest entity id the sync relay accepts.
pub const MAX_SYNC_ENTITY_ID_LEN: usize = 256;

/// Whether an entity id can travel through device sync: non-empty, at most
/// [`MAX_SYNC_ENTITY_ID_LEN`] bytes, only ASCII letters, digits and `_ . : -`.
/// The push path dead-letters any other id.
pub fn is_sync_entity_id(entity_id: &str) -> bool {
    !entity_id.is_empty()
        && entity_id.len() <= MAX_SYNC_ENTITY_ID_LEN
        && entity_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
}

/// A remote snapshot is reusable only when it covers the required event cursor
/// and contains at least the schema required by the local client.
pub fn snapshot_covers_cursor_and_schema(
    snapshot_seq: i64,
    snapshot_schema_version: i32,
    required_seq: i64,
    required_schema_version: i32,
) -> bool {
    snapshot_seq >= required_seq && snapshot_schema_version >= required_schema_version
}

/// Entity names used by incremental sync events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncEntity {
    Account,
    Asset,
    Quote,
    AssetTaxonomyAssignment,
    Activity,
    BrokerActivityUserPatch,
    ActivityImportProfile,
    ImportTemplate,
    Goal,
    GoalPlan,
    GoalsAllocation,
    AiThread,
    AiMessage,
    AiThreadTag,
    ContributionLimit,
    /// Full limit payload including recurrence and exclusions; legacy clients skip it.
    ContributionLimitV2,
    Platform,
    Snapshot,
    CustomProvider,
    CustomTaxonomy,
    ImportRun,
    Portfolio,
    PortfolioAccount,
    AllocationTarget,
    AllocationTargetWeight,
    AllocationTargetConstraint,
    // Spending module (wealthfolio-spending crate). Prefixed with `Spending*`
    // because the bare names (`Event`, `EventType`, `CategorizationRule`)
    // would clash with the codebase's existing event-system vocabulary
    // (DomainEvent, EventBus, sync_applied_events, etc.).
    SpendingSetting,
    /// Allowlisted cross-device UI preferences stored in app_settings.
    AppPreference,
    ActivityTaxonomyAssignment,
    SpendingActivitySplit,
    SpendingActivityEvent,
    SpendingCategorizationRule,
    SpendingPresetRuleDeletion,
    SpendingEvent,
    SpendingEventType,
    SpendingPayee,
    /// Which payee an activity is with (PK activity_id).
    SpendingActivityPayee,
    /// A payee merged into another (PK source_id).
    SpendingPayeeMerge,
    SpendingSubscription,
    BudgetGroup,
    BudgetGroupAssignment,
    BudgetTarget,
    BudgetRolloverSetting,
    // Per-addon key-value storage (composite PK). Custom apply branch.
    AddonStorage,
    /// Wire name of asset logos before they moved into `entity_images`. Never
    /// written; replay translates it to the matching `EntityImage`. Remove once
    /// a minimum sync version guarantees every device is past the move.
    AssetLogo,
    /// Uploaded image of an asset, platform, account, goal or payee (PK
    /// `type:owner_id:role`). Pure LWW, generic apply.
    EntityImage,
}

impl SyncEntity {
    /// Permanent merge receipts must remain replayable after a peer resolves a
    /// configuration conflict. Never dead-letter them or advance their cursor.
    pub fn requires_atomic_replay(self, payload: &serde_json::Value) -> bool {
        self == Self::CustomTaxonomy
            && (payload.get("category_merges").is_some()
                || payload.get("merge_operation").and_then(|v| v.as_bool()) == Some(true))
    }

    /// Wire versions share the ordinary row fields and deletion tombstone.
    /// Recurrence uses the V2 entity's own conflict metadata.
    pub fn conflict_entity(self) -> Self {
        match self {
            Self::ContributionLimitV2 => Self::ContributionLimit,
            entity => entity,
        }
    }

    /// Whether this entity's IDs are derived from natural or user keys (an
    /// account and a date, an activity and a taxonomy, a setting key), so a
    /// deleted ID can legitimately be written again.
    ///
    /// Replay resolves every operation on these entities by last-writer-wins:
    /// a delete is one more write to the key. The other entities get random IDs
    /// that never come back, so replay keeps their deletes permanent and treats
    /// a later write to a deleted ID as a stale edit.
    pub fn reuses_entity_ids(self) -> bool {
        match self {
            SyncEntity::Quote
            | SyncEntity::BrokerActivityUserPatch
            | SyncEntity::ImportTemplate
            | SyncEntity::GoalPlan
            | SyncEntity::Snapshot
            | SyncEntity::PortfolioAccount
            | SyncEntity::SpendingSetting
            | SyncEntity::AppPreference
            | SyncEntity::ActivityTaxonomyAssignment
            | SyncEntity::SpendingActivityEvent
            | SyncEntity::SpendingActivityPayee
            | SyncEntity::SpendingPayeeMerge
            | SyncEntity::SpendingCategorizationRule
            | SyncEntity::SpendingPresetRuleDeletion
            | SyncEntity::BudgetGroupAssignment
            | SyncEntity::BudgetTarget
            | SyncEntity::BudgetRolloverSetting
            | SyncEntity::AddonStorage
            | SyncEntity::AssetLogo
            | SyncEntity::EntityImage => true,
            SyncEntity::Account
            | SyncEntity::Asset
            | SyncEntity::AssetTaxonomyAssignment
            | SyncEntity::Activity
            | SyncEntity::ActivityImportProfile
            | SyncEntity::Goal
            | SyncEntity::GoalsAllocation
            | SyncEntity::AiThread
            | SyncEntity::AiMessage
            | SyncEntity::AiThreadTag
            | SyncEntity::ContributionLimit
            | SyncEntity::ContributionLimitV2
            | SyncEntity::Platform
            | SyncEntity::CustomProvider
            | SyncEntity::CustomTaxonomy
            | SyncEntity::ImportRun
            | SyncEntity::Portfolio
            | SyncEntity::AllocationTarget
            | SyncEntity::AllocationTargetWeight
            | SyncEntity::AllocationTargetConstraint
            | SyncEntity::SpendingActivitySplit
            | SyncEntity::SpendingEvent
            | SyncEntity::SpendingEventType
            | SyncEntity::SpendingPayee
            | SyncEntity::SpendingSubscription
            | SyncEntity::BudgetGroup => false,
        }
    }

    /// Whether remote changes to this entity can change portfolio holdings,
    /// valuations, or performance history and therefore require a portfolio
    /// recalculation job.
    pub fn affects_portfolio_valuation(self) -> bool {
        match self {
            SyncEntity::Account
            | SyncEntity::Asset
            | SyncEntity::Quote
            | SyncEntity::Activity
            | SyncEntity::BrokerActivityUserPatch
            | SyncEntity::Snapshot => true,
            SyncEntity::AssetTaxonomyAssignment
            | SyncEntity::ActivityImportProfile
            | SyncEntity::ImportTemplate
            | SyncEntity::Goal
            | SyncEntity::GoalPlan
            | SyncEntity::GoalsAllocation
            | SyncEntity::AiThread
            | SyncEntity::AiMessage
            | SyncEntity::AiThreadTag
            | SyncEntity::ContributionLimit
            | SyncEntity::ContributionLimitV2
            | SyncEntity::Platform
            | SyncEntity::CustomProvider
            | SyncEntity::CustomTaxonomy
            | SyncEntity::ImportRun
            | SyncEntity::Portfolio
            | SyncEntity::PortfolioAccount
            | SyncEntity::AllocationTarget
            | SyncEntity::AllocationTargetWeight
            | SyncEntity::AllocationTargetConstraint
            | SyncEntity::SpendingSetting
            | SyncEntity::AppPreference
            | SyncEntity::ActivityTaxonomyAssignment
            | SyncEntity::SpendingActivitySplit
            | SyncEntity::SpendingActivityEvent
            | SyncEntity::SpendingCategorizationRule
            | SyncEntity::SpendingPresetRuleDeletion
            | SyncEntity::SpendingEvent
            | SyncEntity::SpendingEventType
            | SyncEntity::SpendingPayee
            | SyncEntity::SpendingActivityPayee
            | SyncEntity::SpendingPayeeMerge
            | SyncEntity::SpendingSubscription
            | SyncEntity::BudgetGroup
            | SyncEntity::BudgetGroupAssignment
            | SyncEntity::BudgetTarget
            | SyncEntity::BudgetRolloverSetting
            | SyncEntity::AddonStorage
            | SyncEntity::AssetLogo
            | SyncEntity::EntityImage => false,
        }
    }

    /// Whether remote changes to this entity require refreshing cached goal summaries.
    pub fn affects_goal_summaries(self) -> bool {
        matches!(
            self,
            SyncEntity::Goal | SyncEntity::GoalPlan | SyncEntity::GoalsAllocation
        )
    }
}

/// Supported sync operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOperation {
    Create,
    Update,
    Delete,
}

/// Local outbox lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncOutboxStatus {
    Pending,
    Sent,
    Dead,
}

/// Sync outbox event payload stored locally before server push.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOutboxEvent {
    pub event_id: String,
    pub entity: SyncEntity,
    pub entity_id: String,
    pub op: SyncOperation,
    pub client_timestamp: String,
    pub payload: String,
    pub payload_key_version: i32,
    pub sent: bool,
    pub status: SyncOutboxStatus,
    pub retry_count: i32,
    pub next_retry_at: Option<String>,
    pub last_error: Option<String>,
    pub last_error_code: Option<String>,
    pub created_at: String,
}

/// LWW metadata tracked per entity row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEntityMetadata {
    pub entity: SyncEntity,
    pub entity_id: String,
    pub last_event_id: String,
    pub last_client_timestamp: String,
    pub last_op: SyncOperation,
    pub last_seq: i64,
}

/// Device-local setting key for pausing sync on this device only.
/// Intentionally excluded from cross-device synced preferences.
pub const DEVICE_SYNC_PAUSED_SETTING_KEY: &str = "device_sync.paused";

/// Device-local setting key for opting into portfolio replication on this device.
/// Separate from device trust (which also powers broker sync and backups).
/// Intentionally excluded from cross-device synced preferences and portable backups.
pub const DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY: &str = "device_sync.portfolio_sync_enabled";

/// Device-local setting key recording the last time a sync check succeeded.
pub const DEVICE_SYNC_LAST_CHECK_SETTING_KEY: &str = "device_sync.last_successful_check_at";

/// Lightweight sync engine status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEngineStatus {
    pub cursor: i64,
    pub last_push_at: Option<String>,
    pub last_pull_at: Option<String>,
    pub last_error: Option<String>,
    pub consecutive_failures: i32,
    pub next_retry_at: Option<String>,
    pub last_cycle_status: Option<String>,
    pub last_cycle_duration_ms: Option<i64>,
    #[serde(default)]
    pub last_successful_check_at: Option<String>,
    #[serde(default)]
    pub waiting_to_send: i64,
    #[serde(default)]
    pub unresolved_outgoing: i64,
    #[serde(default)]
    pub update_needed: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub portfolio_sync_enabled: bool,
}

/// Replay result for one pulled event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReplayResult {
    pub event_id: String,
    pub entity: SyncEntity,
    pub entity_id: String,
    pub applied: bool,
    pub skipped_reason: Option<String>,
}

/// Envelope used for encrypted sync payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncEnvelopeV1 {
    pub version: i32,
    pub entity: SyncEntity,
    pub op: SyncOperation,
    pub body: String,
}

/// Trigger source for sync cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncCycleTrigger {
    Startup,
    Foreground,
    LocalMutation,
    Periodic,
    Manual,
}

/// Context for applying events locally.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncApplyContext {
    LocalMutation,
    RemoteReplay,
}

/// Determines whether an incoming remote mutation should overwrite local state.
///
/// Rule:
/// 1. higher client timestamp wins
/// 2. if equal, lexicographically greater event_id wins
pub fn should_apply_lww(
    local_client_timestamp: &str,
    local_event_id: &str,
    remote_client_timestamp: &str,
    remote_event_id: &str,
) -> bool {
    let local_parsed = chrono::DateTime::parse_from_rfc3339(local_client_timestamp)
        .map(|dt| dt.timestamp_millis());
    let remote_parsed = chrono::DateTime::parse_from_rfc3339(remote_client_timestamp)
        .map(|dt| dt.timestamp_millis());

    if let (Ok(local_ts), Ok(remote_ts)) = (local_parsed, remote_parsed) {
        if remote_ts > local_ts {
            return true;
        }
        if remote_ts == local_ts {
            return remote_event_id > local_event_id;
        }
        return false;
    }

    // Fallback to lexical ordering when one/both timestamps are non-RFC3339.
    if remote_client_timestamp > local_client_timestamp {
        return true;
    }
    if remote_client_timestamp == local_client_timestamp {
        return remote_event_id > local_event_id;
    }
    false
}

/// Entity adapter contract used by the sync engine.
///
/// Implementations can be incremental; the trait is intentionally stable to
/// avoid future refactors when more entities are wired.
pub trait EntitySyncAdapter: Send + Sync {
    fn entity(&self) -> SyncEntity;

    fn serialize_create(&self, entity_id: &str) -> Result<serde_json::Value, String>;
    fn serialize_update(&self, entity_id: &str) -> Result<serde_json::Value, String>;
    fn serialize_delete(&self, entity_id: &str) -> Result<serde_json::Value, String>;

    fn apply_event_lww(
        &self,
        entity_id: &str,
        event_id: &str,
        client_timestamp: &str,
        payload: &serde_json::Value,
        previous: Option<&SyncEntityMetadata>,
        context: SyncApplyContext,
    ) -> Result<bool, String>;

    fn export_for_snapshot_import(&self) -> Result<Vec<serde_json::Value>, String>;
    fn import_from_snapshot_rowset(&self, rows: &[serde_json::Value]) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::{
        should_apply_lww, snapshot_covers_cursor_and_schema, SyncEntity, SNAPSHOT_SCHEMA_VERSION,
    };

    #[test]
    fn snapshot_reuse_requires_current_cursor_and_schema() {
        assert!(snapshot_covers_cursor_and_schema(10, 2, 10, 2));
        assert!(snapshot_covers_cursor_and_schema(11, 2, 10, 2));
        assert!(snapshot_covers_cursor_and_schema(11, 3, 10, 2));
        assert!(!snapshot_covers_cursor_and_schema(9, 2, 10, 2));
        assert!(!snapshot_covers_cursor_and_schema(11, 1, 10, 2));
        // A snapshot predating broker data inclusion must not be reused.
        assert!(!snapshot_covers_cursor_and_schema(
            11,
            3,
            10,
            SNAPSHOT_SCHEMA_VERSION
        ));
        // Version 4 snapshots do not contain recurring contribution limits.
        assert!(!snapshot_covers_cursor_and_schema(
            11,
            4,
            10,
            SNAPSHOT_SCHEMA_VERSION
        ));
    }

    #[test]
    fn lww_newer_timestamp_wins() {
        assert!(should_apply_lww(
            "2026-01-01T00:00:00.000Z",
            "a",
            "2026-01-01T00:00:01.000Z",
            "b"
        ));
    }

    #[test]
    fn lww_event_id_tiebreaker() {
        assert!(should_apply_lww(
            "2026-01-01T00:00:00.000Z",
            "0001",
            "2026-01-01T00:00:00.000Z",
            "0002"
        ));
    }

    #[test]
    fn lww_uses_timestamp_value_not_lexical_format() {
        assert!(should_apply_lww(
            "2026-01-01T01:00:00+01:00",
            "0001",
            "2026-01-01T00:00:00Z",
            "0002"
        ));
    }

    #[test]
    fn sync_entity_serialization_matches_backend_contract() {
        let actual = [
            SyncEntity::Account,
            SyncEntity::Asset,
            SyncEntity::Quote,
            SyncEntity::AssetTaxonomyAssignment,
            SyncEntity::Activity,
            SyncEntity::BrokerActivityUserPatch,
            SyncEntity::ActivityImportProfile,
            SyncEntity::Goal,
            SyncEntity::GoalPlan,
            SyncEntity::GoalsAllocation,
            SyncEntity::AiThread,
            SyncEntity::AiMessage,
            SyncEntity::AiThreadTag,
            SyncEntity::ContributionLimit,
            SyncEntity::ContributionLimitV2,
            SyncEntity::Platform,
            SyncEntity::Snapshot,
            SyncEntity::CustomProvider,
            SyncEntity::CustomTaxonomy,
            SyncEntity::ImportRun,
            SyncEntity::Portfolio,
            SyncEntity::PortfolioAccount,
            SyncEntity::AllocationTarget,
            SyncEntity::AllocationTargetWeight,
            SyncEntity::AllocationTargetConstraint,
            SyncEntity::SpendingSetting,
            SyncEntity::AppPreference,
            SyncEntity::ActivityTaxonomyAssignment,
            SyncEntity::SpendingActivitySplit,
            SyncEntity::SpendingActivityEvent,
            SyncEntity::SpendingCategorizationRule,
            SyncEntity::SpendingPresetRuleDeletion,
            SyncEntity::SpendingEvent,
            SyncEntity::SpendingEventType,
            SyncEntity::SpendingPayee,
            SyncEntity::SpendingActivityPayee,
            SyncEntity::SpendingPayeeMerge,
            SyncEntity::SpendingSubscription,
            SyncEntity::BudgetGroup,
            SyncEntity::BudgetGroupAssignment,
            SyncEntity::BudgetTarget,
            SyncEntity::BudgetRolloverSetting,
            SyncEntity::AddonStorage,
            SyncEntity::AssetLogo,
            SyncEntity::EntityImage,
        ]
        .iter()
        .map(|entity| serde_json::to_string(entity).expect("serialize sync entity"))
        .collect::<Vec<_>>();

        let expected = vec![
            "\"account\"",
            "\"asset\"",
            "\"quote\"",
            "\"asset_taxonomy_assignment\"",
            "\"activity\"",
            "\"broker_activity_user_patch\"",
            "\"activity_import_profile\"",
            "\"goal\"",
            "\"goal_plan\"",
            "\"goals_allocation\"",
            "\"ai_thread\"",
            "\"ai_message\"",
            "\"ai_thread_tag\"",
            "\"contribution_limit\"",
            "\"contribution_limit_v2\"",
            "\"platform\"",
            "\"snapshot\"",
            "\"custom_provider\"",
            "\"custom_taxonomy\"",
            "\"import_run\"",
            "\"portfolio\"",
            "\"portfolio_account\"",
            "\"allocation_target\"",
            "\"allocation_target_weight\"",
            "\"allocation_target_constraint\"",
            "\"spending_setting\"",
            "\"app_preference\"",
            "\"activity_taxonomy_assignment\"",
            "\"spending_activity_split\"",
            "\"spending_activity_event\"",
            "\"spending_categorization_rule\"",
            "\"spending_preset_rule_deletion\"",
            "\"spending_event\"",
            "\"spending_event_type\"",
            "\"spending_payee\"",
            "\"spending_activity_payee\"",
            "\"spending_payee_merge\"",
            "\"spending_subscription\"",
            "\"budget_group\"",
            "\"budget_group_assignment\"",
            "\"budget_target\"",
            "\"budget_rollover_setting\"",
            "\"addon_storage\"",
            "\"asset_logo\"",
            "\"entity_image\"",
        ];

        assert_eq!(actual, expected);
    }
}
