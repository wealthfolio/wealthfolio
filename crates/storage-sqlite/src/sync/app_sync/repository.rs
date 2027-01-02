//! Repository for app-side device sync tables.

use chrono::{DateTime, Duration, Utc};
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use rust_decimal::Decimal;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use uuid::Uuid;

use wealthfolio_core::activities::stored_type_override;
use wealthfolio_core::constants::DECIMAL_PRECISION;
use wealthfolio_core::entity_images::{entity_image_id, EntityImageOwner};
use wealthfolio_core::errors::{DatabaseError, Error, Result, ValidationError};
use wealthfolio_core::portfolio::snapshot::Position;
use wealthfolio_core::sync::{
    should_apply_lww, SyncEngineStatus, SyncEntity, SyncEntityMetadata, SyncOperation,
    SyncOutboxEvent, SyncOutboxStatus, APP_SYNC_TABLES, DEVICE_SYNC_LAST_CHECK_SETTING_KEY,
    DEVICE_SYNC_PAUSED_SETTING_KEY, DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY,
};

use crate::addons::addon_storage_id;
use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::schema::{
    activities, addon_storage, app_settings, spending_preset_rule_deletions, sync_applied_events,
    sync_cursor, sync_device_config, sync_engine_state, sync_entity_metadata, sync_outbox,
    sync_pending_broker_patches, sync_table_state,
};
use crate::spending::deterministic_ids::preset_rule_deletion_id;
use crate::sync::broker_activity_patch::{
    apply_broker_activity_user_patch_tx, BrokerActivityPatchQueue,
    BrokerActivityUserPatchApplyOutcome,
};

use super::model::{
    SyncAppliedEventDB, SyncCursorDB, SyncDeviceConfigDB, SyncEngineStateDB, SyncEntityMetadataDB,
    SyncOutboxEventDB, SyncTableStateDB,
};
use super::outbox_models::{is_syncable_app_preference_key, is_syncable_spending_setting_key};
use wealthfolio_core::settings::{
    ACCOUNT_GROUP_ORDER_KEY, ACCOUNT_ORDER_KEY, GAIN_COLORS_KEY, INSIGHTS_OVERVIEW_LAYOUT_KEY,
};

/// Local-only device setting recording whether an awaiting restore is recovery
/// (`"true"` after recoverable trust reset with sync enabled) or first-time setup
/// (`"false"` after re-pairing), overriding legacy history heuristics cleanly.
pub(crate) const DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY: &str = "device_sync.pending_recovery";

/// Local-only device setting preserving evidence that this profile had local
/// sync edits or deletions before a local sync session reset or portable backup
/// import wiped `sync_outbox` and `sync_entity_metadata`, so subsequent restores
/// still request consent.
pub(crate) const DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY: &str = "device_sync.has_local_edits";

fn enum_to_db<T: serde::Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?.trim_matches('"').to_string())
}

fn enum_from_db<T: serde::de::DeserializeOwned>(value: &str) -> Result<T> {
    Ok(serde_json::from_str(&format!("\"{}\"", value))?)
}

fn validate_sync_table(table: &str) -> Result<()> {
    if APP_SYNC_TABLES.contains(&table) {
        return Ok(());
    }
    Err(Error::Database(DatabaseError::Internal(format!(
        "Unsupported sync table '{}'",
        table
    ))))
}

fn canonical_sync_table_set(tables: Vec<String>) -> Result<Vec<String>> {
    if tables.is_empty() {
        return Ok(APP_SYNC_TABLES.iter().map(|t| t.to_string()).collect());
    }

    let requested = tables.into_iter().collect::<HashSet<_>>();
    for table in &requested {
        validate_sync_table(table)?;
    }

    Ok(APP_SYNC_TABLES
        .iter()
        .filter(|table| requested.contains::<str>(*table))
        .map(|table| table.to_string())
        .collect())
}

#[derive(Clone)]
struct PayloadColumnCatalog {
    writable: HashSet<String>,
    readonly: HashSet<String>,
}

fn payload_column_catalog_cache() -> &'static Mutex<HashMap<String, PayloadColumnCatalog>> {
    static CACHE: OnceLock<Mutex<HashMap<String, PayloadColumnCatalog>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn escape_sqlite_str(value: &str) -> String {
    value.replace('\'', "''")
}

/// A unique path for a short-lived snapshot file, in the private scratch
/// directory beside the application database rather than the shared system temp
/// directory.
fn snapshot_scratch_path(conn: &mut SqliteConnection, purpose: &str) -> Result<std::path::PathBuf> {
    #[derive(QueryableByName)]
    struct MainDatabaseFile {
        #[diesel(sql_type = diesel::sql_types::Text)]
        file: String,
    }

    let main_file: String =
        diesel::sql_query("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .get_result::<MainDatabaseFile>(conn)
            .map(|row| row.file)
            .map_err(StorageError::from)?;

    let dir = crate::db::scratch_dir_beside(std::path::Path::new(&main_file))?;
    Ok(dir.join(format!("wf_snapshot_{}_{}.db", purpose, Uuid::now_v7())))
}

fn quote_identifier(value: &str) -> String {
    format!("`{}`", value.replace('`', "``"))
}

#[derive(diesel::QueryableByName)]
struct PragmaTableInfoRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    name: String,
}

#[derive(diesel::QueryableByName)]
struct PragmaTableXInfoRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    name: String,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    hidden: i32,
}

#[derive(diesel::QueryableByName)]
struct TableRowCountResult {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    count: i64,
}

#[derive(diesel::QueryableByName)]
struct TextIdRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    id: String,
}

#[derive(diesel::QueryableByName)]
struct ForeignKeyCheckRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    table: String,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
    rowid: Option<i64>,
    #[diesel(sql_type = diesel::sql_types::Text)]
    parent: String,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    fkid: i32,
}

#[derive(diesel::QueryableByName)]
struct PortfolioAccountForeignKeyContext {
    #[diesel(sql_type = diesel::sql_types::Text)]
    portfolio_id: String,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    portfolio_name: Option<String>,
    #[diesel(sql_type = diesel::sql_types::Text)]
    account_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncRowFilter {
    SnapshotHoldings,
    SnapshotPositions,
    NonCalculatedHoldings,
    NonCalculatedPositions,
    SyncableSettings,
    UserModifiedSyncableSettings,
    ManualQuotes,
    UserImportTemplates,
    UserTaxonomies,
    SyncableTaxonomyCategories,
    UserModifiedTaxonomyCategories,
    UserModifiedBudgetGroups,
    UserModifiedBudgetGroupAssignments,
    UserModifiedEventTypes,
    BudgetGroupAssignmentsWithExistingDependencies,
    BudgetTargetsWithExistingDependencies,
    BudgetRolloverSettingsWithExistingDependencies,
    UnresolvedOutboxRows,
    ValidPortfolioAccounts,
    RowsWithExistingActivity,
}

impl SyncRowFilter {
    fn sql(self) -> &'static str {
        match self {
            Self::SnapshotHoldings => {
                "account_id IN (SELECT id FROM accounts) AND source IN ('MANUAL_ENTRY', 'CSV_IMPORT', 'BROKER_IMPORTED')"
            }
            Self::SnapshotPositions => {
                "snapshot_id IN (
                    SELECT id FROM holdings_snapshots
                    WHERE account_id IN (SELECT id FROM accounts)
                      AND source IN ('MANUAL_ENTRY', 'CSV_IMPORT', 'BROKER_IMPORTED')
                )"
            }
            Self::NonCalculatedHoldings => {
                "source IN ('MANUAL_ENTRY', 'CSV_IMPORT', 'BROKER_IMPORTED')"
            }
            Self::NonCalculatedPositions => {
                "snapshot_id IN (
                    SELECT id FROM holdings_snapshots
                    WHERE source IN ('MANUAL_ENTRY', 'CSV_IMPORT', 'BROKER_IMPORTED')
                )"
            }
            Self::SyncableSettings => {
                static FILTER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| format!("setting_key IN ('spending.enabled', 'spending.excluded_category_ids', '{}', '{}', '{}', '{}', '{}')", INSIGHTS_OVERVIEW_LAYOUT_KEY, GAIN_COLORS_KEY, ACCOUNT_ORDER_KEY, ACCOUNT_GROUP_ORDER_KEY, wealthfolio_spending::category_merge::SETTING_KEY_CATEGORY_MERGES));
                FILTER.as_str()
            }
            Self::UserModifiedSyncableSettings => {
                static FILTER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                    format!(
                        "(({}) AND NOT (setting_key = 'spending.enabled' AND LOWER(TRIM(setting_value)) = 'true')) \
                         OR (setting_key = '{}' AND LOWER(TRIM(setting_value)) = 'true')",
                        SyncRowFilter::SyncableSettings.sql(),
                        DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY,
                    )
                });
                FILTER.as_str()
            }
            Self::ManualQuotes => "UPPER(TRIM(source)) = 'MANUAL'",
            Self::UserImportTemplates => "UPPER(TRIM(scope)) != 'SYSTEM'",
            Self::UserTaxonomies => "is_system = 0",
            // Include complete spending, income, and savings category lists (including built-ins)
            // alongside custom groups and user taxonomies so renames, moves, and deletions survive restore.
            Self::SyncableTaxonomyCategories => {
                "taxonomy_id = 'custom_groups' \
                 OR taxonomy_id IN (SELECT id FROM taxonomies WHERE is_system = 0) \
                 OR taxonomy_id IN ('spending_categories', 'income_sources', 'savings_categories')"
            }
            // Untouched migration-seeded `cat_` categories have `updated_at == created_at`.
            // Deletions of seeded categories are caught separately via `sync_outbox` and `sync_entity_metadata`.
            Self::UserModifiedTaxonomyCategories => {
                "taxonomy_id = 'custom_groups' \
                 OR taxonomy_id IN (SELECT id FROM taxonomies WHERE is_system = 0) \
                 OR (taxonomy_id IN ('spending_categories', 'income_sources', 'savings_categories') \
                     AND (id NOT LIKE 'cat_%' OR updated_at != created_at))"
            }
            Self::UserModifiedBudgetGroups | Self::UserModifiedBudgetGroupAssignments => {
                "is_system = 0 OR updated_at != created_at"
            }
            Self::UserModifiedEventTypes => "key IS NULL OR updated_at != created_at",
            Self::BudgetGroupAssignmentsWithExistingDependencies => {
                "group_id IN (SELECT id FROM budget_groups) \
                 AND EXISTS (
                     SELECT 1 FROM taxonomy_categories AS tc
                     WHERE tc.taxonomy_id = budget_group_assignments.taxonomy_id
                       AND tc.id = budget_group_assignments.category_id
                 )"
            }
            Self::BudgetTargetsWithExistingDependencies => {
                "(target_type = 'category' \
                    AND taxonomy_id IS NOT NULL \
                    AND category_id IS NOT NULL \
                    AND EXISTS (
                        SELECT 1 FROM taxonomy_categories AS tc
                        WHERE tc.taxonomy_id = budget_targets.taxonomy_id
                          AND tc.id = budget_targets.category_id
                    )) \
                 OR (target_type = 'group_buffer' \
                    AND group_id IN (SELECT id FROM budget_groups))"
            }
            Self::BudgetRolloverSettingsWithExistingDependencies => {
                "(target_type = 'category' \
                    AND taxonomy_id IS NOT NULL \
                    AND category_id IS NOT NULL \
                    AND EXISTS (
                        SELECT 1 FROM taxonomy_categories AS tc
                        WHERE tc.taxonomy_id = budget_rollover_settings.taxonomy_id
                          AND tc.id = budget_rollover_settings.category_id
                    )) \
                 OR (target_type = 'group' \
                    AND group_id IN (SELECT id FROM budget_groups))"
            }
            Self::UnresolvedOutboxRows => {
                "(status = 'pending' AND sent = 0) \
                 OR (status = 'dead' AND (last_error_code IS NULL OR last_error_code != 'dismissed'))"
            }
            Self::ValidPortfolioAccounts => {
                "account_id IN (SELECT id FROM accounts) AND portfolio_id IN (SELECT id FROM portfolios)"
            }
            Self::RowsWithExistingActivity => "activity_id IN (SELECT id FROM activities)",
        }
    }
}

struct SyncTableFilterSpec {
    table: &'static str,
    filter: SyncRowFilter,
}

const OVERWRITE_RISK_UNFILTERED_TABLES: &[&str] = &[
    "accounts",
    "activities",
    "assets",
    "import_runs",
    "goals",
    "goal_plans",
    "goals_allocation",
    "portfolios",
    "portfolio_accounts",
    "allocation_targets",
    "allocation_target_weights",
    "allocation_target_constraints",
    "contribution_limits",
    "platforms",
    "spending_payees",
    "spending_payee_merges",
    "spending_subscriptions",
    "spending_events",
    "spending_categorization_rules",
    "spending_preset_rule_deletions",
    "activity_taxonomy_assignments",
    "spending_activity_splits",
    "spending_activity_events",
    "spending_activity_payees",
    "asset_taxonomy_assignments",
    "budget_targets",
    "budget_rollover_settings",
    "ai_threads",
    "ai_messages",
    "ai_thread_tags",
    "market_data_custom_providers",
    "addon_storage",
    "entity_images",
    "import_account_templates",
    "sync_entity_metadata",
    "sync_pending_broker_patches",
];

const PORTFOLIO_DATA_UNFILTERED_TABLES: &[&str] = &["accounts", "goals"];

const USER_MODIFIED_BUDGET_TABLES: &[SyncTableFilterSpec] = &[
    SyncTableFilterSpec {
        table: "budget_groups",
        filter: SyncRowFilter::UserModifiedBudgetGroups,
    },
    SyncTableFilterSpec {
        table: "budget_group_assignments",
        filter: SyncRowFilter::UserModifiedBudgetGroupAssignments,
    },
    SyncTableFilterSpec {
        table: "budget_targets",
        filter: SyncRowFilter::BudgetTargetsWithExistingDependencies,
    },
    SyncTableFilterSpec {
        table: "budget_rollover_settings",
        filter: SyncRowFilter::BudgetRolloverSettingsWithExistingDependencies,
    },
];

const OVERWRITE_RISK_FILTERED_TABLES: &[SyncTableFilterSpec] = &[
    SyncTableFilterSpec {
        table: "holdings_snapshots",
        filter: SyncRowFilter::NonCalculatedHoldings,
    },
    SyncTableFilterSpec {
        table: "snapshot_positions",
        filter: SyncRowFilter::NonCalculatedPositions,
    },
    SyncTableFilterSpec {
        table: "quotes",
        filter: SyncRowFilter::ManualQuotes,
    },
    SyncTableFilterSpec {
        table: "import_templates",
        filter: SyncRowFilter::UserImportTemplates,
    },
    SyncTableFilterSpec {
        table: "app_settings",
        filter: SyncRowFilter::UserModifiedSyncableSettings,
    },
    SyncTableFilterSpec {
        table: "budget_groups",
        filter: SyncRowFilter::UserModifiedBudgetGroups,
    },
    SyncTableFilterSpec {
        table: "budget_group_assignments",
        filter: SyncRowFilter::UserModifiedBudgetGroupAssignments,
    },
    SyncTableFilterSpec {
        table: "spending_event_types",
        filter: SyncRowFilter::UserModifiedEventTypes,
    },
    SyncTableFilterSpec {
        table: "taxonomies",
        filter: SyncRowFilter::UserTaxonomies,
    },
    SyncTableFilterSpec {
        table: "taxonomy_categories",
        filter: SyncRowFilter::UserModifiedTaxonomyCategories,
    },
    SyncTableFilterSpec {
        table: "sync_outbox",
        filter: SyncRowFilter::UnresolvedOutboxRows,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRestoreGuard {
    pub local_rows: i64,
    pub revision: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotRestoreOutcome {
    Restored,
    LocalDataChanged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncTableRowCount {
    pub table: String,
    pub rows: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncLocalDataSummary {
    pub total_rows: i64,
    pub non_empty_tables: Vec<SyncTableRowCount>,
}

fn load_table_columns(
    conn: &mut SqliteConnection,
    db_name: &str,
    table_name: &str,
) -> Result<Vec<String>> {
    let pragma_xinfo_sql = format!(
        "PRAGMA {}.table_xinfo('{}')",
        db_name,
        escape_sqlite_str(table_name)
    );
    let xinfo_result = diesel::sql_query(pragma_xinfo_sql)
        .load::<PragmaTableXInfoRow>(conn)
        .map_err(StorageError::from);
    if let Ok(rows) = xinfo_result {
        let columns = rows
            .into_iter()
            .filter(|row| row.hidden == 0)
            .map(|row| row.name)
            .collect::<Vec<_>>();
        return Ok(columns);
    }

    let pragma_info_sql = format!(
        "PRAGMA {}.table_info('{}')",
        db_name,
        escape_sqlite_str(table_name)
    );
    let columns = diesel::sql_query(pragma_info_sql)
        .load::<PragmaTableInfoRow>(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .map(|row| row.name)
        .collect::<Vec<_>>();
    Ok(columns)
}

fn load_payload_column_catalog(
    conn: &mut SqliteConnection,
    table_name: &str,
) -> Result<PayloadColumnCatalog> {
    let known_columns = {
        let cache = payload_column_catalog_cache().lock().map_err(|_| {
            Error::Database(DatabaseError::Internal(
                "Sync payload column cache is poisoned".to_string(),
            ))
        })?;
        cache.get(table_name).cloned()
    };
    if let Some(cached) = known_columns {
        return Ok(cached);
    }

    let pragma_xinfo_sql = format!(
        "PRAGMA main.table_xinfo('{}')",
        escape_sqlite_str(table_name)
    );
    let xinfo_result = diesel::sql_query(pragma_xinfo_sql)
        .load::<PragmaTableXInfoRow>(conn)
        .map_err(StorageError::from);

    let catalog = match xinfo_result {
        Ok(rows) => {
            let mut writable = HashSet::new();
            let mut readonly = HashSet::new();
            for row in rows {
                if row.hidden == 0 {
                    writable.insert(row.name);
                } else {
                    readonly.insert(row.name);
                }
            }
            PayloadColumnCatalog { writable, readonly }
        }
        Err(_) => PayloadColumnCatalog {
            writable: load_table_columns(conn, "main", table_name)?
                .into_iter()
                .collect::<HashSet<_>>(),
            readonly: HashSet::new(),
        },
    };

    let mut cache = payload_column_catalog_cache().lock().map_err(|_| {
        Error::Database(DatabaseError::Internal(
            "Sync payload column cache is poisoned".to_string(),
        ))
    })?;
    cache.insert(table_name.to_string(), catalog.clone());
    Ok(catalog)
}

fn payload_value_matches_entity_id(value: &serde_json::Value, entity_id: &str) -> bool {
    match value {
        serde_json::Value::String(v) => v == entity_id,
        serde_json::Value::Number(v) => v.to_string() == entity_id,
        serde_json::Value::Bool(v) => v.to_string() == entity_id,
        _ => false,
    }
}

/// Whether an image's id is the one its owner type, owner id and role give. A
/// row under another id would hold the slot: a replacement would break the
/// unique rule, and a reset would not find it. Only the owner id can contain a
/// colon, so no two slots give the same id.
fn synced_image_id_matches_slot(fields: &[(String, serde_json::Value)], image_id: &str) -> bool {
    let text = |name: &str| {
        fields
            .iter()
            .find(|(field, _)| field == name)
            .and_then(|(_, value)| value.as_str())
    };
    match (text("entity_type"), text("entity_id"), text("role")) {
        (Some(owner), Some(entity_id), Some(role)) => {
            !owner.contains(':')
                && !role.contains(':')
                && entity_image_id(owner, entity_id, role) == image_id
        }
        _ => false,
    }
}

fn normalize_payload_key_to_snake_case(key: &str) -> String {
    let mut normalized = String::with_capacity(key.len());
    let chars = key.chars().collect::<Vec<_>>();

    for (idx, ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let prev = idx.checked_sub(1).and_then(|i| chars.get(i));
            let next = chars.get(idx + 1);
            let prev_is_lower_or_digit =
                prev.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
            let prev_is_upper = prev.is_some_and(|c| c.is_ascii_uppercase());
            let next_is_lower = next.is_some_and(|c| c.is_ascii_lowercase());

            if !normalized.is_empty()
                && !normalized.ends_with('_')
                && (prev_is_lower_or_digit || (prev_is_upper && next_is_lower))
            {
                normalized.push('_');
            }
            normalized.push(ch.to_ascii_lowercase());
            continue;
        }

        if ch.is_ascii_alphanumeric() {
            normalized.push(*ch);
            continue;
        }

        if !normalized.is_empty() && !normalized.ends_with('_') {
            normalized.push('_');
        }
    }

    normalized.trim_matches('_').to_string()
}

enum PayloadColumnResolution {
    Writable(String),
    Readonly,
}

/// Column renames applied during sync replay for backward compatibility.
/// Old devices may still send payloads with the pre-rename column names.
fn apply_column_rename(table: &str, column: &str) -> Option<&'static str> {
    match (table, column) {
        ("goals", "is_achieved") => Some("status_lifecycle"),
        ("goals_allocation", "percent_allocation") => Some("share_percent"),
        ("import_account_templates", "import_type") => Some("context_kind"),
        _ => None,
    }
}

/// Value transformations applied during sync replay for backward compatibility.
/// Old payloads may send pre-rename enum values (e.g., "ACTIVITY" → "CSV_ACTIVITY").
fn apply_value_migration(table: &str, column: &str, value: serde_json::Value) -> serde_json::Value {
    match (table, column) {
        ("goals", "status_lifecycle") => migrate_legacy_goal_lifecycle_value(value),
        ("import_account_templates", "context_kind") => {
            if let Some(s) = value.as_str() {
                let migrated = wealthfolio_core::activities::normalize_context_kind_value(s);
                if migrated != s {
                    return serde_json::Value::String(migrated.to_string());
                }
            }
            value
        }
        ("accounts", "account_type") => {
            if let Some(s) = value.as_str() {
                if !matches!(s, "SECURITIES" | "CASH" | "CREDIT_CARD" | "CRYPTOCURRENCY") {
                    return serde_json::Value::String("SECURITIES".to_string());
                }
            }
            value
        }
        // Older builds stored a type override untrimmed; store it as every write does.
        ("activities", "activity_type_override") => match value {
            serde_json::Value::String(s) => stored_type_override(Some(&s))
                .map_or(serde_json::Value::Null, serde_json::Value::String),
            value => value,
        },
        _ => value,
    }
}

fn migrate_legacy_goal_lifecycle_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Bool(true) => serde_json::Value::String("achieved".to_string()),
        serde_json::Value::Bool(false) | serde_json::Value::Null => {
            serde_json::Value::String("active".to_string())
        }
        serde_json::Value::Number(n) if n.as_i64() == Some(1) || n.as_f64() == Some(1.0) => {
            serde_json::Value::String("achieved".to_string())
        }
        serde_json::Value::Number(n) if n.as_i64() == Some(0) || n.as_f64() == Some(0.0) => {
            serde_json::Value::String("active".to_string())
        }
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => serde_json::Value::String("achieved".to_string()),
            "false" | "0" => serde_json::Value::String("active".to_string()),
            _ => serde_json::Value::String(s),
        },
        value => value,
    }
}

fn resolve_payload_column(
    raw_key: &str,
    catalog: &PayloadColumnCatalog,
    table_name: &str,
) -> Option<PayloadColumnResolution> {
    if catalog.writable.contains(raw_key) {
        return Some(PayloadColumnResolution::Writable(raw_key.to_string()));
    }
    if catalog.readonly.contains(raw_key) {
        return Some(PayloadColumnResolution::Readonly);
    }

    let normalized = normalize_payload_key_to_snake_case(raw_key);
    if normalized != raw_key {
        if catalog.writable.contains(&normalized) {
            return Some(PayloadColumnResolution::Writable(normalized.clone()));
        }
        if catalog.readonly.contains(&normalized) {
            return Some(PayloadColumnResolution::Readonly);
        }
    }

    // Check for known column renames (backward compat with older sync payloads)
    let check = if normalized != raw_key {
        &normalized
    } else {
        raw_key
    };
    if let Some(renamed) = apply_column_rename(table_name, check) {
        if catalog.writable.contains(renamed) {
            return Some(PayloadColumnResolution::Writable(renamed.to_string()));
        }
    }

    None
}

fn normalize_payload_fields(
    conn: &mut SqliteConnection,
    table_name: &str,
    fields: Vec<(String, serde_json::Value)>,
) -> Result<Vec<(String, serde_json::Value)>> {
    let catalog = load_payload_column_catalog(conn, table_name)?;
    let mut normalized_fields = Vec::with_capacity(fields.len());
    let mut seen_columns: HashMap<String, serde_json::Value> = HashMap::new();

    for (raw_key, value) in fields {
        let resolution =
            resolve_payload_column(&raw_key, &catalog, table_name).ok_or_else(|| {
                Error::Database(DatabaseError::Internal(format!(
                    "Sync payload column '{}' is not valid for table '{}'",
                    raw_key, table_name
                )))
            })?;

        let column = match resolution {
            PayloadColumnResolution::Writable(column) => column,
            PayloadColumnResolution::Readonly => continue,
        };

        let value = apply_value_migration(table_name, &column, value);
        if let Some(existing_value) = seen_columns.get(&column) {
            if existing_value != &value {
                return Err(Error::Database(DatabaseError::Internal(format!(
                    "Sync payload maps multiple values to column '{}' for table '{}'",
                    column, table_name
                ))));
            }
            continue;
        }

        seen_columns.insert(column.clone(), value.clone());
        normalized_fields.push((column, value));
    }

    Ok(normalized_fields)
}

/// A quote's timestamp is a UTC instant and its day that instant's UTC date
/// (engine rules R3.2, R6.1): the portfolio engine reads the timestamp,
/// repositories and change tracking the day, and local writes store both as
/// below. A synced row is rewritten the same way, whatever day it carries.
/// Returns false when the timestamp cannot be read; a row without one is left
/// to the table's constraints.
fn normalize_synced_quote_time(fields: &mut Vec<(String, serde_json::Value)>) -> bool {
    let Some(timestamp) = fields
        .iter_mut()
        .find(|(column, _)| column == "timestamp")
        .map(|(_, value)| value)
    else {
        return true;
    };
    let Some((instant, day)) = timestamp.as_str().and_then(canonical_quote_time) else {
        return false;
    };
    *timestamp = serde_json::Value::String(instant);
    let day = serde_json::Value::String(day);
    match fields.iter_mut().find(|(column, _)| column == "day") {
        Some((_, value)) => *value = day,
        None => fields.push(("day".to_string(), day)),
    }
    true
}

/// A quote timestamp as a UTC instant, and its UTC date. An RFC 3339 instant
/// at UTC is kept as written; one at another offset, or a naive one (read as
/// UTC), is written as local writes write it.
fn canonical_quote_time(timestamp: &str) -> Option<(String, String)> {
    let (instant, text) = match DateTime::parse_from_rfc3339(timestamp) {
        Ok(instant) if instant.offset().local_minus_utc() == 0 => {
            (instant.with_timezone(&Utc), timestamp.to_string())
        }
        Ok(instant) => {
            let instant = instant.with_timezone(&Utc);
            (instant, instant.to_rfc3339())
        }
        Err(_) => {
            let instant = chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| {
                    chrono::NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%d %H:%M:%S%.f")
                })
                .ok()?
                .and_utc();
            (instant, instant.to_rfc3339())
        }
    };
    Some((text, instant.format("%Y-%m-%d").to_string()))
}

/// Applies `canonical_quote_time` to quotes a snapshot restore copied, and
/// drops those whose timestamp cannot be read (R6.1). Rewritten rows are set
/// aside and put back, so days that trade places never collide on the way;
/// a row landing on a day another quote holds is dropped: the row already
/// there is kept, else the lowest id.
fn normalize_restored_quotes(conn: &mut SqliteConnection) -> Result<()> {
    #[derive(QueryableByName)]
    struct QuoteTime {
        #[diesel(sql_type = diesel::sql_types::Text)]
        id: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        day: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        timestamp: String,
    }
    let run = |conn: &mut SqliteConnection, sql: &str| {
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(|err| restore_sql_error("normalize", "quotes", err))
    };
    let rows = diesel::sql_query("SELECT id, day, timestamp FROM quotes")
        .load::<QuoteTime>(conn)
        .map_err(|err| restore_sql_error("normalize", "quotes", err))?;
    run(
        conn,
        "CREATE TEMP TABLE _quote_times (id TEXT PRIMARY KEY, day TEXT, timestamp TEXT)",
    )?;
    let mut unreadable = 0usize;
    let mut rewritten = 0usize;
    for row in rows {
        let (timestamp, day) = match canonical_quote_time(&row.timestamp) {
            Some((timestamp, day)) if timestamp == row.timestamp && day == row.day => continue,
            Some(canonical) => canonical,
            None => {
                unreadable += 1;
                (String::new(), String::new())
            }
        };
        rewritten += 1;
        diesel::sql_query("INSERT INTO _quote_times (id, day, timestamp) VALUES (?, ?, ?)")
            .bind::<diesel::sql_types::Text, _>(&row.id)
            .bind::<diesel::sql_types::Text, _>(day)
            .bind::<diesel::sql_types::Text, _>(timestamp)
            .execute(conn)
            .map_err(|err| restore_sql_error("normalize", "quotes", err))?;
    }
    run(
        conn,
        "CREATE TEMP TABLE _moved_quotes AS \
         SELECT * FROM quotes WHERE id IN (SELECT id FROM _quote_times WHERE day <> '')",
    )?;
    run(
        conn,
        "DELETE FROM quotes WHERE id IN (SELECT id FROM _quote_times)",
    )?;
    run(
        conn,
        "UPDATE _moved_quotes SET \
         day = (SELECT day FROM _quote_times t WHERE t.id = _moved_quotes.id), \
         timestamp = (SELECT timestamp FROM _quote_times t WHERE t.id = _moved_quotes.id)",
    )?;
    let restored = run(
        conn,
        "INSERT OR IGNORE INTO quotes SELECT * FROM _moved_quotes ORDER BY id",
    )?;
    run(conn, "DROP TABLE _moved_quotes")?;
    run(conn, "DROP TABLE _quote_times")?;
    if unreadable > 0 {
        log::warn!("Snapshot restore skipped {unreadable} quotes with an unreadable timestamp");
    }
    let colliding = rewritten - unreadable - restored;
    if colliding > 0 {
        log::warn!(
            "Snapshot restore skipped {colliding} quotes whose day another quote of the same asset and source holds"
        );
    }
    Ok(())
}

/// Stores the type overrides a snapshot restore copied as every write stores
/// them (`stored_type_override`): a snapshot exported by an older client may
/// hold blank or untrimmed ones.
fn normalize_restored_type_overrides(conn: &mut SqliteConnection) -> Result<()> {
    let overrides = activities::table
        .filter(activities::activity_type_override.is_not_null())
        .select((activities::id, activities::activity_type_override))
        .load::<(String, Option<String>)>(conn)
        .map_err(|err| restore_sql_error("normalize", "activities", err))?;
    for (id, value) in overrides {
        let stored = stored_type_override(value.as_deref());
        if stored != value {
            diesel::update(activities::table.find(id))
                .set(activities::activity_type_override.eq(stored))
                .execute(conn)
                .map_err(|err| restore_sql_error("normalize", "activities", err))?;
        }
    }
    Ok(())
}

/// Whether another quote holds the asset, day and source of a synced quote
/// (rules R6.1): the row already there is kept.
fn synced_quote_day_is_taken(
    conn: &mut SqliteConnection,
    fields: &[(String, serde_json::Value)],
    id: &str,
) -> Result<bool> {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(column, _)| column == name)
            .and_then(|(_, value)| value.as_str())
    };
    let (Some(asset_id), Some(day), Some(source)) =
        (field("asset_id"), field("day"), field("source"))
    else {
        return Ok(false);
    };
    let taken = diesel::sql_query(
        "SELECT count(*) AS count FROM quotes \
         WHERE asset_id = ? AND day = ? AND source = ? AND id <> ?",
    )
    .bind::<diesel::sql_types::Text, _>(asset_id)
    .bind::<diesel::sql_types::Text, _>(day)
    .bind::<diesel::sql_types::Text, _>(source)
    .bind::<diesel::sql_types::Text, _>(id)
    .get_result::<Count>(conn)
    .map_err(StorageError::from)?;
    Ok(taken.count > 0)
}

/// This device's id for a broker account another device synced under its own
/// id. Each device's broker sync creates its own account, and those creates
/// don't sync, so an edit made on another device names an id this device
/// doesn't have. Matched on the broker account id alone, as broker sync
/// matches accounts. None when this device holds the synced id, the account
/// isn't a broker account, or this device holds no copy or more than one.
fn local_id_of_synced_broker_account(
    conn: &mut SqliteConnection,
    payload: &serde_json::Value,
    id: &str,
) -> Result<Option<String>> {
    #[derive(QueryableByName)]
    struct LocalId {
        #[diesel(sql_type = diesel::sql_types::Text)]
        id: String,
    }
    let Some(provider_account_id) = payload
        .get("provider_account_id")
        .and_then(|value| value.as_str())
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(None);
    };
    let meta_str = payload.get("meta").and_then(|value| value.as_str());
    if wealthfolio_core::accounts::is_explicit_rebind_for_broker_id(meta_str, provider_account_id) {
        return Ok(None);
    }
    let mut copies = diesel::sql_query(
        "SELECT id FROM accounts \
         WHERE provider_account_id = ? \
           AND NOT EXISTS (SELECT 1 FROM accounts WHERE id = ?) \
         LIMIT 2",
    )
    .bind::<diesel::sql_types::Text, _>(provider_account_id)
    .bind::<diesel::sql_types::Text, _>(id)
    .load::<LocalId>(conn)
    .map_err(StorageError::from)?;
    if copies.len() == 1 {
        return Ok(copies.pop().map(|copy| copy.id));
    }
    Ok(None)
}

/// The account a replayed account event wrote: this device's one copy of a
/// broker account takes another device's edit under this device's id.
fn replayed_account_id_tx(
    conn: &mut SqliteConnection,
    entity_id: &str,
    payload: &serde_json::Value,
) -> Result<String> {
    Ok(local_id_of_synced_broker_account(conn, payload, entity_id)?
        .unwrap_or_else(|| entity_id.to_string()))
}

/// Whether a synced account would be a second copy of a broker account this
/// device already holds under another id. Reached only when this device holds
/// more than one copy, so replay can't tell which one the edit is for;
/// one copy takes the edit under this device's id instead.
fn synced_account_copies_a_broker_account(
    conn: &mut SqliteConnection,
    fields: &[(String, serde_json::Value)],
    id: &str,
) -> Result<bool> {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    let Some(provider_account_id) = fields
        .iter()
        .find(|(column, _)| column == "provider_account_id")
        .and_then(|(_, value)| value.as_str())
        .filter(|value| !value.trim().is_empty())
    else {
        return Ok(false);
    };
    let meta_str = fields
        .iter()
        .find(|(column, _)| column == "meta")
        .and_then(|(_, value)| value.as_str());
    if wealthfolio_core::accounts::is_explicit_rebind_for_broker_id(meta_str, provider_account_id) {
        return Ok(false);
    }
    let copies = diesel::sql_query(
        "SELECT count(*) AS count FROM accounts \
         WHERE provider_account_id = ? \
           AND NOT EXISTS (SELECT 1 FROM accounts WHERE id = ?)",
    )
    .bind::<diesel::sql_types::Text, _>(provider_account_id)
    .bind::<diesel::sql_types::Text, _>(id)
    .get_result::<Count>(conn)
    .map_err(StorageError::from)?;
    Ok(copies.count > 0)
}

fn normalized_opt_text(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn account_binding_from_fields(
    fields: &[(String, serde_json::Value)],
) -> (Option<String>, Option<String>) {
    let field_str = |name: &str| {
        fields
            .iter()
            .find(|(column, _)| column == name)
            .and_then(|(_, value)| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    (field_str("provider"), field_str("provider_account_id"))
}

fn load_account_binding_tx(
    conn: &mut SqliteConnection,
    account_id_value: &str,
) -> Result<Option<(Option<String>, Option<String>)>> {
    use crate::schema::accounts;

    let row = accounts::table
        .find(account_id_value)
        .select((accounts::provider, accounts::provider_account_id))
        .first::<(Option<String>, Option<String>)>(conn)
        .optional()
        .map_err(StorageError::from)?;

    Ok(row.map(|(prov, broker_id)| (normalized_opt_text(prov), normalized_opt_text(broker_id))))
}

fn clear_broker_sync_state_for_account_tx(
    conn: &mut SqliteConnection,
    account_id_value: &str,
) -> Result<()> {
    use crate::schema::brokers_sync_state;

    diesel::delete(
        brokers_sync_state::table.filter(brokers_sync_state::account_id.eq(account_id_value)),
    )
    .execute(conn)
    .map_err(StorageError::from)?;
    Ok(())
}

fn account_has_local_data_or_references_tx(
    conn: &mut SqliteConnection,
    account_id_value: &str,
) -> Result<bool> {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }

    let total = diesel::sql_query(
        "SELECT ( \
            (SELECT count(*) FROM activities WHERE account_id = ?) + \
            (SELECT count(*) FROM holdings_snapshots WHERE account_id = ?) + \
            (SELECT count(*) FROM portfolio_accounts WHERE account_id = ?) + \
            (SELECT count(*) FROM goals_allocation WHERE account_id = ?) + \
            (SELECT count(*) FROM allocation_targets WHERE scope_type = 'account' AND scope_id = ?) + \
            (SELECT count(*) FROM allocation_target_constraints WHERE subject_type = 'account' AND subject_id = ?) + \
            (SELECT count(*) FROM import_account_templates WHERE account_id = ?) + \
            (SELECT count(*) FROM import_runs WHERE account_id = ?) + \
            (SELECT count(*) FROM spending_categorization_rules WHERE account_id = ?) \
        ) AS count",
    )
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .bind::<diesel::sql_types::Text, _>(account_id_value)
    .get_result::<Count>(conn)
    .map_err(StorageError::from)?;

    if total.count > 0 {
        return Ok(true);
    }

    let limit_account_lists: Vec<Option<String>> = crate::schema::contribution_limits::table
        .select(crate::schema::contribution_limits::account_ids)
        .load(conn)
        .map_err(StorageError::from)?;
    let referenced_in_limits = limit_account_lists
        .iter()
        .flatten()
        .any(|csv| csv.split(',').any(|value| value.trim() == account_id_value));

    Ok(referenced_in_limits)
}

/// Enforces the single-owner invariant for `(provider, provider_account_id)` during
/// Device Sync replay when an account rebind competes with concurrent broker discovery
/// or another device's binding on a different local account.
fn reconcile_synced_account_binding_tx(
    conn: &mut SqliteConnection,
    incoming_account_id: &str,
    incoming_event_id: &str,
    incoming_client_timestamp: &str,
    fields: &mut Vec<(String, serde_json::Value)>,
) -> Result<()> {
    #[derive(QueryableByName)]
    struct ConflictingAccount {
        #[diesel(sql_type = diesel::sql_types::Text)]
        id: String,
    }

    let (incoming_provider, Some(incoming_broker_id)) = account_binding_from_fields(fields) else {
        return Ok(());
    };

    let conflicts: Vec<ConflictingAccount> = match incoming_provider.as_deref() {
        Some(provider_name) => diesel::sql_query(
            "SELECT id FROM accounts \
             WHERE id <> ? \
               AND (provider = ? OR provider IS NULL) \
               AND provider_account_id = ?",
        )
        .bind::<diesel::sql_types::Text, _>(incoming_account_id)
        .bind::<diesel::sql_types::Text, _>(provider_name)
        .bind::<diesel::sql_types::Text, _>(&incoming_broker_id)
        .load::<ConflictingAccount>(conn)
        .map_err(StorageError::from)?,
        None => diesel::sql_query(
            "SELECT id FROM accounts \
             WHERE id <> ? \
               AND provider_account_id = ?",
        )
        .bind::<diesel::sql_types::Text, _>(incoming_account_id)
        .bind::<diesel::sql_types::Text, _>(&incoming_broker_id)
        .load::<ConflictingAccount>(conn)
        .map_err(StorageError::from)?,
    };

    if conflicts.is_empty() {
        return Ok(());
    }

    let account_entity_db = enum_to_db(&SyncEntity::Account)?;
    let derived_id = incoming_provider.as_deref().map(|provider_name| {
        crate::accounts::broker_account_row_id(provider_name, &incoming_broker_id)
    });

    let mut evaluated = Vec::with_capacity(conflicts.len());
    let mut incoming_lost_binding = false;

    for conflict in conflicts {
        let other_meta = load_entity_metadata_tx(conn, &account_entity_db, &conflict.id)?;
        let is_unmodified_derived =
            derived_id.as_deref() == Some(conflict.id.as_str()) && other_meta.is_none();

        if is_unmodified_derived {
            evaluated.push((conflict.id, true));
            continue;
        }

        let incoming_wins = match other_meta {
            Some(meta) => should_apply_lww(
                &meta.last_client_timestamp,
                &meta.last_event_id,
                incoming_client_timestamp,
                incoming_event_id,
            ),
            None => true,
        };

        if !incoming_wins {
            incoming_lost_binding = true;
        }
        evaluated.push((conflict.id, false));
    }

    if incoming_lost_binding {
        if let Some((_, value)) = fields
            .iter_mut()
            .find(|(column, _)| column == "provider_account_id")
        {
            *value = serde_json::Value::Null;
        } else {
            fields.push(("provider_account_id".to_string(), serde_json::Value::Null));
        }
        return Ok(());
    }

    for (conflict_id, is_unmodified_derived) in evaluated {
        clear_broker_sync_state_for_account_tx(conn, &conflict_id)?;
        if is_unmodified_derived {
            if account_has_local_data_or_references_tx(conn, &conflict_id)? {
                diesel::sql_query(
                    "UPDATE accounts SET provider_account_id = NULL, is_archived = 1 WHERE id = ?",
                )
                .bind::<diesel::sql_types::Text, _>(&conflict_id)
                .execute(conn)
                .map_err(StorageError::from)?;
            } else {
                crate::accounts::delete_account_references(conn, &conflict_id)?;
                diesel::sql_query("DELETE FROM accounts WHERE id = ?")
                    .bind::<diesel::sql_types::Text, _>(&conflict_id)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            }
        } else {
            diesel::sql_query("UPDATE accounts SET provider_account_id = NULL WHERE id = ?")
                .bind::<diesel::sql_types::Text, _>(&conflict_id)
                .execute(conn)
                .map_err(StorageError::from)?;
        }
    }

    Ok(())
}

fn synced_snapshot_payload_is_safe(fields: &[(String, serde_json::Value)]) -> bool {
    let source = fields
        .iter()
        .find(|(column, _)| column == "source")
        .and_then(|(_, value)| value.as_str());
    if !matches!(source, Some("MANUAL_ENTRY" | "CSV_IMPORT")) {
        return false;
    }

    let Some(snapshot_date) = fields
        .iter()
        .find(|(column, _)| column == "snapshot_date")
        .and_then(|(_, value)| value.as_str())
    else {
        return false;
    };
    chrono::NaiveDate::parse_from_str(snapshot_date, "%Y-%m-%d")
        .is_ok_and(|date| date.format("%Y-%m-%d").to_string() == snapshot_date)
}

fn normalize_outbox_payload(payload: serde_json::Value) -> Result<serde_json::Value> {
    let serde_json::Value::Object(fields) = payload else {
        return Ok(payload);
    };

    let mut normalized = serde_json::Map::new();
    for (raw_key, value) in fields {
        let normalized_key = normalize_payload_key_to_snake_case(&raw_key);
        let column = if normalized_key.is_empty() {
            raw_key
        } else {
            normalized_key
        };

        if let Some(existing) = normalized.get(&column) {
            if existing != &value {
                return Err(Error::Database(DatabaseError::Internal(format!(
                    "Outbox payload maps multiple values to column '{}'",
                    column
                ))));
            }
            continue;
        }

        normalized.insert(column, value);
    }

    Ok(serde_json::Value::Object(normalized))
}

/// Per-table WHERE filters for snapshot export and restore.
/// During export: only rows matching the filter are copied to the snapshot.
/// During restore: only rows matching the filter are deleted before importing snapshot data,
/// so that unfiltered rows (e.g. system taxonomies) are preserved.
/// Tables not listed here are exported/restored unfiltered. Quotes include every
/// source so pairing preserves price history. Broker activities and import parents
/// are included too; incremental broker data sync remains unchanged.
const SYNC_TABLE_SNAPSHOT_COPY_FILTERS: &[SyncTableFilterSpec] = &[
    SyncTableFilterSpec {
        table: "holdings_snapshots",
        filter: SyncRowFilter::SnapshotHoldings,
    },
    SyncTableFilterSpec {
        table: "snapshot_positions",
        filter: SyncRowFilter::SnapshotPositions,
    },
    // Taxonomy rows are all seeded by migrations — no user-created taxonomies yet.
    // Export nothing; the table is in APP_SYNC_TABLES for future custom taxonomy support.
    SyncTableFilterSpec {
        table: "taxonomies",
        filter: SyncRowFilter::UserTaxonomies,
    },
    // Export complete spending, income, and savings category lists (including built-ins)
    // alongside custom groups and user taxonomies.
    SyncTableFilterSpec {
        table: "taxonomy_categories",
        filter: SyncRowFilter::SyncableTaxonomyCategories,
    },
    SyncTableFilterSpec {
        table: "activity_taxonomy_assignments",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    SyncTableFilterSpec {
        table: "spending_activity_events",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    SyncTableFilterSpec {
        table: "spending_activity_payees",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    // Only explicitly allowlisted settings participate in sync.
    SyncTableFilterSpec {
        table: "app_settings",
        filter: SyncRowFilter::SyncableSettings,
    },
    SyncTableFilterSpec {
        table: "budget_group_assignments",
        filter: SyncRowFilter::BudgetGroupAssignmentsWithExistingDependencies,
    },
    SyncTableFilterSpec {
        table: "budget_targets",
        filter: SyncRowFilter::BudgetTargetsWithExistingDependencies,
    },
    SyncTableFilterSpec {
        table: "budget_rollover_settings",
        filter: SyncRowFilter::BudgetRolloverSettingsWithExistingDependencies,
    },
    // Drop legacy orphan membership rows at snapshot boundaries. Portfolio
    // settings remains the user-facing repair surface for the source DB.
    SyncTableFilterSpec {
        table: "portfolio_accounts",
        filter: SyncRowFilter::ValidPortfolioAccounts,
    },
];

const SYNC_TABLE_SNAPSHOT_CLEAR_FILTERS: &[SyncTableFilterSpec] = &[
    SyncTableFilterSpec {
        table: "holdings_snapshots",
        filter: SyncRowFilter::SnapshotHoldings,
    },
    SyncTableFilterSpec {
        table: "snapshot_positions",
        filter: SyncRowFilter::SnapshotPositions,
    },
    SyncTableFilterSpec {
        table: "taxonomies",
        filter: SyncRowFilter::UserTaxonomies,
    },
    SyncTableFilterSpec {
        table: "taxonomy_categories",
        filter: SyncRowFilter::SyncableTaxonomyCategories,
    },
    SyncTableFilterSpec {
        table: "activity_taxonomy_assignments",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    SyncTableFilterSpec {
        table: "spending_activity_events",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    SyncTableFilterSpec {
        table: "spending_activity_payees",
        filter: SyncRowFilter::RowsWithExistingActivity,
    },
    SyncTableFilterSpec {
        table: "app_settings",
        filter: SyncRowFilter::SyncableSettings,
    },
];

fn snapshot_copy_filter_for_table(table: &str) -> Option<&'static str> {
    SYNC_TABLE_SNAPSHOT_COPY_FILTERS
        .iter()
        .find(|spec| spec.table == table)
        .map(|spec| spec.filter.sql())
}

fn snapshot_clear_filter_for_table(table: &str) -> Option<&'static str> {
    SYNC_TABLE_SNAPSHOT_CLEAR_FILTERS
        .iter()
        .find(|spec| spec.table == table)
        .map(|spec| spec.filter.sql())
}

fn delete_orphan_snapshot_rows(conn: &mut SqliteConnection) -> Result<()> {
    diesel::sql_query(
        "DELETE FROM snapshot_positions
         WHERE snapshot_id IN (
             SELECT id FROM holdings_snapshots
             WHERE account_id NOT IN (SELECT id FROM accounts)
         )",
    )
    .execute(conn)
    .map_err(StorageError::from)?;

    diesel::sql_query(
        "DELETE FROM holdings_snapshots
         WHERE account_id NOT IN (SELECT id FROM accounts)",
    )
    .execute(conn)
    .map_err(StorageError::from)?;

    Ok(())
}

fn reset_restore_dependent_read_models(
    conn: &mut SqliteConnection,
    table_set: &HashSet<String>,
) -> Result<()> {
    if table_set.contains("snapshot_positions")
        || table_set.contains("holdings_snapshots")
        || table_set.contains("assets")
    {
        diesel::sql_query("DELETE FROM snapshot_positions")
            .execute(conn)
            .map_err(StorageError::from)?;
    }

    if table_set.contains("accounts")
        || table_set.contains("assets")
        || table_set.contains("activities")
    {
        // Derived rows go, so everything is stale: the next run rebuilds it.
        for table in ["lot_disposals", "lots", "daily_account_valuation"] {
            diesel::sql_query(format!("DELETE FROM {}", quote_identifier(table)))
                .execute(conn)
                .map_err(StorageError::from)?;
        }
        diesel::sql_query(
            "INSERT INTO projection_state (scope, dirty_from, version) VALUES ('@all', '0001-01-01', 1) \
             ON CONFLICT (scope) DO UPDATE SET dirty_from = '0001-01-01', \
             version = projection_state.version + 1",
        )
        .execute(conn)
        .map_err(StorageError::from)?;
    }

    Ok(())
}

fn deserialize_snapshot_positions_payload(
    positions_json: &str,
    account_id: &str,
) -> HashMap<String, Position> {
    if positions_json.is_empty() || positions_json == "{}" {
        return HashMap::new();
    }

    match serde_json::from_str::<HashMap<String, Position>>(positions_json) {
        Ok(mut positions) => {
            for position in positions.values_mut() {
                if position.account_id.is_empty() {
                    position.account_id = account_id.to_string();
                }
            }
            positions
        }
        Err(err) => {
            log::warn!(
                "Leaving snapshot_positions empty because synced positions JSON could not be decoded (account {}): {}",
                account_id,
                err
            );
            HashMap::new()
        }
    }
}

fn rebuild_snapshot_positions_from_snapshot_row_tx(
    conn: &mut SqliteConnection,
    snapshot_id_value: &str,
) -> Result<()> {
    use crate::schema::assets::dsl as asset_dsl;
    use crate::schema::holdings_snapshots::dsl as snapshot_dsl;
    use crate::schema::snapshot_positions::dsl as position_dsl;

    let snapshot_row = snapshot_dsl::holdings_snapshots
        .select((snapshot_dsl::account_id, snapshot_dsl::positions))
        .filter(snapshot_dsl::id.eq(snapshot_id_value))
        .first::<(String, String)>(conn)
        .optional()
        .map_err(StorageError::from)?;

    diesel::delete(
        position_dsl::snapshot_positions.filter(position_dsl::snapshot_id.eq(snapshot_id_value)),
    )
    .execute(conn)
    .map_err(StorageError::from)?;

    let Some((account_id, positions_json)) = snapshot_row else {
        return Ok(());
    };

    let positions = deserialize_snapshot_positions_payload(&positions_json, &account_id);
    if positions.is_empty() {
        return Ok(());
    }

    let requested_asset_ids = positions
        .values()
        .map(|position| position.asset_id.clone())
        .collect::<HashSet<_>>();
    let requested_asset_ids_vec = requested_asset_ids.iter().cloned().collect::<Vec<_>>();
    let existing_asset_ids = asset_dsl::assets
        .select(asset_dsl::id)
        .filter(asset_dsl::id.eq_any(&requested_asset_ids_vec))
        .load::<String>(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .collect::<HashSet<_>>();

    if existing_asset_ids.len() != requested_asset_ids.len() {
        let missing = requested_asset_ids
            .difference(&existing_asset_ids)
            .cloned()
            .collect::<Vec<_>>();
        log::warn!(
            "Leaving snapshot_positions empty for snapshot {} because synced positions reference missing assets: {:?}",
            snapshot_id_value,
            missing
        );
        return Ok(());
    }

    for position in positions.values() {
        let insert_sql = format!(
            "INSERT INTO snapshot_positions (
                snapshot_id, asset_id, quantity, average_cost, total_cost_basis,
                currency, inception_date, is_alternative, contract_multiplier,
                created_at, last_updated
            ) VALUES (
                '{}', '{}', '{}', '{}', '{}',
                '{}', '{}', {}, '{}',
                '{}', '{}'
            )",
            escape_sqlite_str(snapshot_id_value),
            escape_sqlite_str(&position.asset_id),
            escape_sqlite_str(&position.quantity.round_dp(DECIMAL_PRECISION).to_string()),
            escape_sqlite_str(
                &position
                    .average_cost
                    .round_dp(DECIMAL_PRECISION)
                    .to_string()
            ),
            escape_sqlite_str(
                &position
                    .total_cost_basis
                    .round_dp(DECIMAL_PRECISION)
                    .to_string()
            ),
            escape_sqlite_str(&position.currency),
            escape_sqlite_str(&position.inception_date.to_rfc3339()),
            if position.is_alternative { 1 } else { 0 },
            escape_sqlite_str(&position.contract_multiplier.to_string()),
            escape_sqlite_str(&position.created_at.to_rfc3339()),
            escape_sqlite_str(&position.last_updated.to_rfc3339())
        );
        diesel::sql_query(insert_sql)
            .execute(conn)
            .map_err(StorageError::from)?;
    }

    Ok(())
}

fn entity_storage_mapping(entity: &SyncEntity) -> Option<(&'static str, &'static str)> {
    match entity {
        SyncEntity::Account => Some(("accounts", "id")),
        SyncEntity::Asset => Some(("assets", "id")),
        SyncEntity::Quote => Some(("quotes", "id")),
        SyncEntity::AssetTaxonomyAssignment => Some(("asset_taxonomy_assignments", "id")),
        SyncEntity::Activity => Some(("activities", "id")),
        // Broker activity user patches update an existing local broker row by provider identity.
        SyncEntity::BrokerActivityUserPatch => None,
        SyncEntity::ActivityImportProfile => Some(("import_account_templates", "id")),
        SyncEntity::ImportTemplate => Some(("import_templates", "id")),
        SyncEntity::Goal => Some(("goals", "id")),
        SyncEntity::GoalPlan => Some(("goal_plans", "goal_id")),
        SyncEntity::GoalsAllocation => Some(("goals_allocation", "id")),
        SyncEntity::AiThread => Some(("ai_threads", "id")),
        SyncEntity::AiMessage => Some(("ai_messages", "id")),
        SyncEntity::AiThreadTag => Some(("ai_thread_tags", "id")),
        SyncEntity::ContributionLimit | SyncEntity::ContributionLimitV2 => {
            Some(("contribution_limits", "id"))
        }
        SyncEntity::Platform => Some(("platforms", "id")),
        SyncEntity::Snapshot => Some(("holdings_snapshots", "id")),
        SyncEntity::CustomProvider => Some(("market_data_custom_providers", "id")),
        SyncEntity::ImportRun => Some(("import_runs", "id")),
        SyncEntity::Portfolio => Some(("portfolios", "id")),
        SyncEntity::PortfolioAccount => Some(("portfolio_accounts", "id")),
        SyncEntity::AllocationTarget => Some(("allocation_targets", "id")),
        SyncEntity::AllocationTargetWeight => Some(("allocation_target_weights", "id")),
        SyncEntity::AllocationTargetConstraint => Some(("allocation_target_constraints", "id")),
        SyncEntity::SpendingSetting | SyncEntity::AppPreference => {
            Some(("app_settings", "setting_key"))
        }
        // CustomTaxonomy uses bundle replay — handled by custom branch in apply_remote_event_lww_tx
        SyncEntity::CustomTaxonomy => None,
        // Spending module entities
        SyncEntity::ActivityTaxonomyAssignment => Some(("activity_taxonomy_assignments", "id")),
        SyncEntity::SpendingActivitySplit => Some(("spending_activity_splits", "id")),
        SyncEntity::SpendingActivityEvent => Some(("spending_activity_events", "activity_id")),
        SyncEntity::SpendingCategorizationRule => Some(("spending_categorization_rules", "id")),
        // Composite primary key; handled by custom branch in apply_remote_event_lww_tx.
        SyncEntity::SpendingPresetRuleDeletion => None,
        SyncEntity::SpendingEvent => Some(("spending_events", "id")),
        SyncEntity::SpendingEventType => Some(("spending_event_types", "id")),
        SyncEntity::SpendingPayee => Some(("spending_payees", "id")),
        SyncEntity::SpendingActivityPayee => Some(("spending_activity_payees", "activity_id")),
        SyncEntity::SpendingPayeeMerge => Some(("spending_payee_merges", "source_id")),
        SyncEntity::SpendingSubscription => Some(("spending_subscriptions", "id")),
        SyncEntity::BudgetGroup => Some(("budget_groups", "id")),
        SyncEntity::BudgetGroupAssignment => Some(("budget_group_assignments", "id")),
        SyncEntity::BudgetTarget => Some(("budget_targets", "id")),
        SyncEntity::BudgetRolloverSetting => Some(("budget_rollover_settings", "id")),
        // Composite primary key; handled by custom branch in apply_remote_event_lww_tx.
        SyncEntity::AddonStorage => None,
        // Translated to `EntityImage` before it is applied.
        SyncEntity::AssetLogo | SyncEntity::EntityImage => Some(("entity_images", "id")),
    }
}

/// Asset logos synced as `asset_logo` until they moved into `entity_images`.
/// An event written then can still be waiting in the cloud for a device that
/// has not caught up: it becomes the matching `entity_image` event before the
/// last-writer-wins check, so it meets the moved row and its rekeyed clock.
fn translate_legacy_asset_logo_event(
    asset_id: &str,
    payload: serde_json::Value,
) -> Result<(String, serde_json::Value)> {
    let serde_json::Value::Object(mut fields) = payload else {
        return Err(Error::Database(DatabaseError::Internal(
            "Sync payload must be a JSON object".to_string(),
        )));
    };
    if let Some(payload_asset_id) = fields.remove("asset_id") {
        if !payload_value_matches_entity_id(&payload_asset_id, asset_id) {
            return Err(Error::Database(DatabaseError::Internal(format!(
                "Sync payload PK 'asset_id' does not match entity_id '{asset_id}'"
            ))));
        }
    }
    let owner = EntityImageOwner::Asset;
    let role = owner.role();
    let id = entity_image_id(owner.as_str(), asset_id, role.as_str());
    fields.insert("id".to_string(), serde_json::Value::String(id.clone()));
    fields.insert(
        "entity_type".to_string(),
        serde_json::Value::String(owner.as_str().to_string()),
    );
    fields.insert(
        "entity_id".to_string(),
        serde_json::Value::String(asset_id.to_string()),
    );
    fields.insert(
        "role".to_string(),
        serde_json::Value::String(role.as_str().to_string()),
    );
    Ok((id, serde_json::Value::Object(fields)))
}

fn replay_apply_error(
    entity: SyncEntity,
    entity_id: &str,
    op: SyncOperation,
    event_id: &str,
    seq: i64,
    err: Error,
) -> Error {
    let table_context = entity_storage_mapping(&entity)
        .map(|(table, pk)| format!(" table={table} pk={pk}"))
        .unwrap_or_default();
    let message = format!(
        "Replay apply failed for entity={entity:?}{table_context} entity_id={entity_id} op={op:?} event_id={event_id} seq={seq}: {err}"
    );
    if is_foreign_key_error_message(&message) {
        Error::Database(DatabaseError::ForeignKeyViolation(message))
    } else {
        Error::Database(DatabaseError::Internal(message))
    }
}

fn is_foreign_key_error_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("foreign key")
}

fn collect_foreign_key_violations_tx<'a, I>(
    conn: &mut SqliteConnection,
    tables: I,
) -> Result<Vec<ForeignKeyCheckRow>>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut rows = Vec::new();
    for table in tables {
        let sql = format!("PRAGMA foreign_key_check({})", quote_identifier(table));
        rows.extend(
            diesel::sql_query(sql)
                .load::<ForeignKeyCheckRow>(conn)
                .map_err(StorageError::from)?,
        );
    }
    Ok(rows)
}

fn foreign_key_violation_details(rows: &[ForeignKeyCheckRow]) -> String {
    let details = rows
        .iter()
        .take(10)
        .map(|row| {
            format!(
                "table={} rowid={} parent={} fkid={}",
                row.table,
                row.rowid
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "NULL".to_string()),
                row.parent,
                row.fkid
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let suffix = if rows.len() > 10 {
        format!("; +{} more", rows.len() - 10)
    } else {
        String::new()
    };

    format!("{details}{suffix}")
}

fn ensure_no_foreign_key_violations_tx<'a, I>(conn: &mut SqliteConnection, tables: I) -> Result<()>
where
    I: IntoIterator<Item = &'a str>,
{
    let rows = collect_foreign_key_violations_tx(conn, tables)?;
    if rows.is_empty() {
        return Ok(());
    }

    Err(foreign_key_violation_error(&rows))
}

fn foreign_key_violation_error(rows: &[ForeignKeyCheckRow]) -> Error {
    Error::Database(DatabaseError::ForeignKeyViolation(format!(
        "Replay batch foreign key check failed: {}",
        foreign_key_violation_details(rows)
    )))
}

type RemoteReplayEvent = (
    SyncEntity,
    String,
    SyncOperation,
    String,
    String,
    i64,
    serde_json::Value,
);

/// Why one replay attempt of a batch stopped.
enum ReplayAttemptError {
    /// Events that broke the attempt, by index, with the error to log. The
    /// batch drops them and replays the rest of the page from the start.
    Culprits(Vec<(usize, String)>),
    /// A failure no event in the page explains. The whole batch fails.
    Failed(Error),
}

impl From<diesel::result::Error> for ReplayAttemptError {
    fn from(err: diesel::result::Error) -> Self {
        Self::Failed(StorageError::from(err).into())
    }
}

/// The table a replayed event of this entity writes, and the column that holds
/// the event's entity ID. Taxonomy bundles write their categories outside the
/// generic mapping; each category row names its bundle by `taxonomy_id`.
fn replay_checked_table(entity: &SyncEntity) -> Option<(&'static str, &'static str)> {
    match entity {
        SyncEntity::CustomTaxonomy => Some(("taxonomy_categories", "taxonomy_id")),
        _ => entity_storage_mapping(entity),
    }
}

fn is_transient_sqlite_error(err: &Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("database is locked")
        || msg.contains("database table is locked")
        || msg.contains("sqlite_busy")
        || msg.contains("sqlite_locked")
        || msg.contains("disk i/o error")
        || msg.contains("database or disk is full")
        || msg.contains("no space left")
}

fn read_device_setting(conn: &mut SqliteConnection, key: &str) -> Result<Option<String>> {
    app_settings::table
        .filter(app_settings::setting_key.eq(key))
        .select(app_settings::setting_value)
        .first::<String>(conn)
        .optional()
        .map_err(|e| Error::from(StorageError::from(e)))
}

fn upsert_device_setting(conn: &mut SqliteConnection, key: &str, value: &str) -> Result<()> {
    diesel::insert_into(app_settings::table)
        .values((
            app_settings::setting_key.eq(key),
            app_settings::setting_value.eq(value),
        ))
        .on_conflict(app_settings::setting_key)
        .do_update()
        .set(app_settings::setting_value.eq(value))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

fn delete_device_setting(conn: &mut SqliteConnection, key: &str) -> Result<()> {
    diesel::delete(app_settings::table.filter(app_settings::setting_key.eq(key)))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

/// Applies the page's events in order, except the skipped ones, then checks
/// foreign keys. Runs inside a savepoint, so an error rolls back this attempt.
fn apply_replay_attempt_tx(
    conn: &mut SqliteConnection,
    pending: &BrokerActivityPatchQueue,
    events: &[RemoteReplayEvent],
    skipped: &[bool],
    fk_check_tables: &[&str],
) -> std::result::Result<usize, ReplayAttemptError> {
    // Events whose write this attempt applied; only they can own a bad row.
    let mut wrote = vec![false; events.len()];
    for (index, (entity, entity_id, op, event_id, client_timestamp, seq, payload)) in
        events.iter().enumerate()
    {
        if skipped[index] {
            continue;
        }
        match apply_remote_event_lww_tx(
            conn,
            pending,
            *entity,
            entity_id.clone(),
            *op,
            event_id.clone(),
            client_timestamp.clone(),
            *seq,
            payload.clone(),
        ) {
            Ok(applied) => wrote[index] = applied,
            Err(err) => {
                if is_transient_sqlite_error(&err) {
                    return Err(ReplayAttemptError::Failed(err));
                }
                let err = replay_apply_error(*entity, entity_id, *op, event_id, *seq, err);
                if entity.requires_atomic_replay(payload) {
                    return Err(ReplayAttemptError::Failed(err));
                }
                return Err(ReplayAttemptError::Culprits(vec![(index, err.to_string())]));
            }
        }
    }

    let written_accounts = events
        .iter()
        .zip(&wrote)
        .filter(|((entity, ..), wrote)| **wrote && *entity == SyncEntity::Account)
        .map(|((_, entity_id, .., payload), _)| replayed_account_id_tx(conn, entity_id, payload))
        .collect::<Result<Vec<_>>>()
        .map_err(ReplayAttemptError::Failed)?;
    let written_accounts = written_accounts
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    clear_missing_account_platforms_tx(conn, &written_accounts)
        .map_err(ReplayAttemptError::Failed)?;

    let violations = collect_foreign_key_violations_tx(conn, fk_check_tables.iter().copied())
        .map_err(ReplayAttemptError::Failed)?;
    if violations.is_empty() {
        return Ok(wrote.iter().filter(|wrote| **wrote).count());
    }
    match foreign_key_culprits_tx(conn, &violations, events, &wrote)
        .map_err(ReplayAttemptError::Failed)?
    {
        Some(culprits)
            if culprits.iter().any(|(index, _)| {
                let (entity, _, _, _, _, _, payload) = &events[*index];
                entity.requires_atomic_replay(payload)
            }) =>
        {
            Err(ReplayAttemptError::Failed(foreign_key_violation_error(
                &violations,
            )))
        }
        Some(culprits) => Err(ReplayAttemptError::Culprits(culprits)),
        None => Err(ReplayAttemptError::Failed(foreign_key_violation_error(
            &violations,
        ))),
    }
}

/// A synced account can name an institution this device does not have:
/// Connect platforms are created per device and never synced. Such an account
/// keeps its row and loses only the link, instead of being dead-lettered.
/// Runs after the whole page, so an institution created later in the same page
/// still links. Nothing is sent: a later edit of the account on this device
/// sends it without an institution, which clears the link on other devices too
/// (accepted).
///
/// A broker account this device already has under another id keeps its link,
/// so the foreign key check still refuses it. Saving it would add a second copy
/// of the account, and broker sync would fill both.
fn clear_missing_account_platforms_tx(
    conn: &mut SqliteConnection,
    account_ids: &[&str],
) -> Result<()> {
    for chunk in account_ids.chunks(500) {
        let ids = chunk
            .iter()
            .map(|id| format!("'{}'", escape_sqlite_str(id)))
            .collect::<Vec<_>>()
            .join(", ");
        diesel::sql_query(format!(
            "UPDATE accounts SET platform_id = NULL
             WHERE id IN ({ids})
               AND platform_id IS NOT NULL
               AND platform_id NOT IN (SELECT id FROM platforms)
               AND NOT EXISTS (
                   SELECT 1 FROM accounts AS other
                   WHERE other.id <> accounts.id
                     AND other.provider IS accounts.provider
                     AND other.provider_account_id = accounts.provider_account_id
                     AND TRIM(other.provider_account_id) <> ''
               )"
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    }
    Ok(())
}

/// Checks the one foreign key of a replayed account. Other accounts are not
/// checked: one that was already broken must not refuse this change.
fn ensure_account_platform_exists_tx(conn: &mut SqliteConnection, account_id: &str) -> Result<()> {
    use crate::schema::{accounts, platforms};

    let linked = accounts::table
        .find(account_id)
        .select(accounts::platform_id)
        .first::<Option<String>>(conn)
        .optional()
        .map_err(StorageError::from)?
        .flatten();
    let Some(platform_id) = linked else {
        return Ok(());
    };
    let found = platforms::table
        .find(&platform_id)
        .select(platforms::id)
        .first::<String>(conn)
        .optional()
        .map_err(StorageError::from)?;
    if found.is_some() {
        return Ok(());
    }
    Err(Error::Database(DatabaseError::ForeignKeyViolation(
        format!("Account foreign key check failed: no platform '{platform_id}'"),
    )))
}

/// Maps each violating row to the last event in the page that wrote it in this
/// attempt. An event that last-writer-wins skipped did not write the row, so it
/// is never blamed. Returns `None` when a violation has no such event, for
/// example a row that was already orphaned before the batch.
fn foreign_key_culprits_tx(
    conn: &mut SqliteConnection,
    violations: &[ForeignKeyCheckRow],
    events: &[RemoteReplayEvent],
    wrote: &[bool],
) -> Result<Option<Vec<(usize, String)>>> {
    let mut culprits: Vec<(usize, String)> = Vec::new();
    for violation in violations {
        let Some(rowid) = violation.rowid else {
            return Ok(None);
        };
        let Some((_, id_column)) = events
            .iter()
            .filter_map(|(entity, ..)| replay_checked_table(entity))
            .find(|(table, _)| *table == violation.table)
        else {
            return Ok(None);
        };
        let sql = format!(
            "SELECT CAST({} AS TEXT) AS id FROM {} WHERE rowid = {}",
            quote_identifier(id_column),
            quote_identifier(&violation.table),
            rowid
        );
        let Some(row) = diesel::sql_query(sql)
            .get_result::<TextIdRow>(conn)
            .optional()
            .map_err(StorageError::from)?
        else {
            return Ok(None);
        };
        let culprit = events
            .iter()
            .enumerate()
            .rev()
            .find(|(index, (entity, entity_id, op, ..))| {
                wrote[*index]
                    && matches!(op, SyncOperation::Create | SyncOperation::Update)
                    && *entity_id == row.id
                    && replay_checked_table(entity)
                        .is_some_and(|(table, _)| table == violation.table)
            })
            .map(|(index, _)| index);
        let Some(index) = culprit else {
            return Ok(None);
        };
        if !culprits.iter().any(|(existing, _)| *existing == index) {
            let err = foreign_key_violation_error(std::slice::from_ref(violation));
            culprits.push((index, err.to_string()));
        }
    }
    Ok(Some(culprits))
}

fn portfolio_account_foreign_key_message_tx(
    conn: &mut SqliteConnection,
    row: &ForeignKeyCheckRow,
) -> Option<String> {
    if row.table != "portfolio_accounts" || row.parent != "accounts" {
        return None;
    }

    let rowid = row.rowid?;
    let sql = format!(
        "SELECT pa.portfolio_id, p.name AS portfolio_name, pa.account_id \
         FROM portfolio_accounts pa \
         LEFT JOIN portfolios p ON p.id = pa.portfolio_id \
         WHERE pa.rowid = {}",
        rowid
    );
    let context = diesel::sql_query(sql)
        .get_result::<PortfolioAccountForeignKeyContext>(conn)
        .ok()?;
    let portfolio_name = context
        .portfolio_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(context.portfolio_id.as_str());

    Some(format!(
        "Portfolio \"{}\" contains a deleted account link (account_id={}). Open Settings > Portfolios, edit the portfolio, then save.",
        portfolio_name, context.account_id
    ))
}

fn snapshot_upload_integrity_error_tx(
    conn: &mut SqliteConnection,
    rows: &[ForeignKeyCheckRow],
) -> Error {
    let mut portfolio_messages = Vec::new();
    for row in rows {
        if let Some(message) = portfolio_account_foreign_key_message_tx(conn, row) {
            if !portfolio_messages.contains(&message) {
                portfolio_messages.push(message);
            }
        }
    }

    if !portfolio_messages.is_empty() {
        return Error::Database(DatabaseError::ForeignKeyViolation(
            portfolio_messages.join(" "),
        ));
    }

    Error::Database(DatabaseError::ForeignKeyViolation(format!(
        "Local data has foreign key violations. Fix data health issues before syncing: {}",
        foreign_key_violation_details(rows)
    )))
}

fn should_ignore_snapshot_upload_fk_violation(row: &ForeignKeyCheckRow) -> bool {
    row.table == "portfolio_accounts" && row.parent == "portfolios"
}

fn json_value_to_sql_literal(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "NULL".to_string(),
        serde_json::Value::Bool(v) => {
            if *v {
                "1".to_string()
            } else {
                "0".to_string()
            }
        }
        serde_json::Value::Number(v) => v.to_string(),
        serde_json::Value::String(v) => format!("'{}'", escape_sqlite_str(v)),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            format!(
                "'{}'",
                escape_sqlite_str(&serde_json::to_string(value).unwrap_or_default())
            )
        }
    }
}

fn restore_sql_error(phase: &str, table: &str, err: diesel::result::Error) -> Error {
    let core_error: Error = StorageError::from(err).into();
    let message = format!("Snapshot restore {phase} failed for table={table}: {core_error}");
    if is_foreign_key_error_message(&message) {
        Error::Database(DatabaseError::ForeignKeyViolation(message))
    } else {
        Error::Database(DatabaseError::Internal(message))
    }
}

#[derive(Debug, Clone)]
pub struct OutboxWriteRequest {
    pub event_id: Option<String>,
    pub entity: SyncEntity,
    pub entity_id: String,
    pub op: SyncOperation,
    pub client_timestamp: String,
    pub payload: serde_json::Value,
    pub payload_key_version: i32,
}

impl OutboxWriteRequest {
    pub fn new(
        entity: SyncEntity,
        entity_id: impl Into<String>,
        op: SyncOperation,
        payload: serde_json::Value,
    ) -> Self {
        Self {
            event_id: None,
            entity,
            entity_id: entity_id.into(),
            op,
            client_timestamp: Utc::now().to_rfc3339(),
            payload,
            // 0 means "resolve from local sync_device_config"; explicit callers can override.
            payload_key_version: 0,
        }
    }
}

fn resolve_payload_key_version(conn: &mut SqliteConnection, requested_version: i32) -> Result<i32> {
    if requested_version > 0 {
        return Ok(requested_version);
    }

    let maybe_row = sync_device_config::table
        .filter(sync_device_config::trust_state.eq("trusted"))
        .filter(sync_device_config::key_version.is_not_null())
        .order(sync_device_config::last_bootstrap_at.desc())
        .first::<SyncDeviceConfigDB>(conn)
        .optional()
        .map_err(StorageError::from)?;

    Ok(maybe_row
        .and_then(|row| row.key_version)
        .unwrap_or(1)
        .max(1))
}

fn resolve_local_device_id(conn: &mut SqliteConnection) -> Option<String> {
    sync_device_config::table
        .filter(sync_device_config::trust_state.eq("trusted"))
        .order(sync_device_config::last_bootstrap_at.desc())
        .select(sync_device_config::device_id)
        .first::<String>(conn)
        .optional()
        .unwrap_or(None)
}

fn upsert_entity_metadata_tx(
    conn: &mut SqliteConnection,
    entity: SyncEntity,
    entity_id: &str,
    event_id: &str,
    client_timestamp: &str,
    op: SyncOperation,
    seq: i64,
) -> Result<()> {
    let entity_db = enum_to_db(&entity)?;
    let op_db = enum_to_db(&op)?;
    diesel::insert_into(sync_entity_metadata::table)
        .values(SyncEntityMetadataDB {
            entity: entity_db,
            entity_id: entity_id.to_string(),
            last_event_id: event_id.to_string(),
            last_client_timestamp: client_timestamp.to_string(),
            last_op: op_db.clone(),
            last_seq: seq,
        })
        .on_conflict((
            sync_entity_metadata::entity,
            sync_entity_metadata::entity_id,
        ))
        .do_update()
        .set((
            sync_entity_metadata::last_event_id.eq(event_id.to_string()),
            sync_entity_metadata::last_client_timestamp.eq(client_timestamp.to_string()),
            sync_entity_metadata::last_op.eq(op_db),
            sync_entity_metadata::last_seq.eq(seq),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

fn upsert_entity_metadata_preserving_seq_tx(
    conn: &mut SqliteConnection,
    entity: SyncEntity,
    entity_id: &str,
    event_id: &str,
    client_timestamp: &str,
    op: SyncOperation,
) -> Result<()> {
    let entity_db = enum_to_db(&entity)?;
    let op_db = enum_to_db(&op)?;
    diesel::insert_into(sync_entity_metadata::table)
        .values(SyncEntityMetadataDB {
            entity: entity_db,
            entity_id: entity_id.to_string(),
            last_event_id: event_id.to_string(),
            last_client_timestamp: client_timestamp.to_string(),
            last_op: op_db.clone(),
            last_seq: 0,
        })
        .on_conflict((
            sync_entity_metadata::entity,
            sync_entity_metadata::entity_id,
        ))
        .do_update()
        .set((
            sync_entity_metadata::last_event_id.eq(event_id.to_string()),
            sync_entity_metadata::last_client_timestamp.eq(client_timestamp.to_string()),
            sync_entity_metadata::last_op.eq(op_db),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

pub(crate) fn stamp_category_merge_write(
    conn: &mut SqliteConnection,
    entity: SyncEntity,
    id: &str,
    event_id: &str,
    timestamp: &str,
    seq: i64,
    op: SyncOperation,
) -> Result<()> {
    if let Some(meta) = load_entity_metadata_tx(conn, &enum_to_db(&entity)?, id)? {
        if !should_apply_lww(
            &meta.last_client_timestamp,
            &meta.last_event_id,
            timestamp,
            event_id,
        ) {
            return Ok(());
        }
    }
    upsert_entity_metadata_tx(conn, entity, id, event_id, timestamp, op, seq)
}

fn causal_client_timestamp_tx(
    conn: &mut SqliteConnection,
    entity: SyncEntity,
    entity_id: &str,
    candidate: &str,
) -> Result<String> {
    let mut best = DateTime::parse_from_rfc3339(candidate)
        .map(|dt| dt.with_timezone(&Utc))
        .ok();
    let Some(mut best_dt) = best.take() else {
        return Ok(candidate.to_string());
    };

    let entities_to_check: Vec<SyncEntity> = if entity == SyncEntity::ContributionLimitV2 {
        vec![entity, entity.conflict_entity()]
    } else {
        vec![entity]
    };

    let mut bumped = false;
    for check_entity in entities_to_check {
        let entity_db = enum_to_db(&check_entity)?;
        let existing_ts = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq(&entity_db))
            .filter(sync_entity_metadata::entity_id.eq(entity_id))
            .select(sync_entity_metadata::last_client_timestamp)
            .first::<String>(conn)
            .optional()
            .map_err(StorageError::from)?;
        if let Some(existing_str) = existing_ts {
            if let Ok(existing_dt) = DateTime::parse_from_rfc3339(&existing_str) {
                let existing_utc = existing_dt.with_timezone(&Utc);
                if best_dt.timestamp_millis() <= existing_utc.timestamp_millis() {
                    best_dt = existing_utc + Duration::milliseconds(1);
                    bumped = true;
                }
            }
        }
    }

    if bumped {
        Ok(best_dt.to_rfc3339())
    } else {
        Ok(candidate.to_string())
    }
}

pub(in crate::sync::app_sync) fn insert_outbox_event(
    conn: &mut SqliteConnection,
    request: OutboxWriteRequest,
) -> Result<String> {
    let OutboxWriteRequest {
        event_id,
        entity,
        entity_id,
        op,
        client_timestamp,
        payload,
        payload_key_version,
    } = request;

    let event_id = event_id.unwrap_or_else(|| Uuid::now_v7().to_string());
    let semantic_merge = entity == SyncEntity::CustomTaxonomy
        && payload.get("merge_operation").and_then(|v| v.as_bool()) == Some(true);
    let client_timestamp = if semantic_merge {
        client_timestamp
    } else {
        causal_client_timestamp_tx(conn, entity, &entity_id, &client_timestamp)?
    };
    let payload = serde_json::to_string(&normalize_outbox_payload(payload)?)?;
    let now = Utc::now().to_rfc3339();

    let payload_key_version = resolve_payload_key_version(conn, payload_key_version)?;
    let device_id = resolve_local_device_id(conn);

    let row = SyncOutboxEventDB {
        event_id: event_id.clone(),
        entity: enum_to_db(&entity)?,
        entity_id: entity_id.clone(),
        op: enum_to_db(&op)?,
        client_timestamp: client_timestamp.clone(),
        payload,
        payload_key_version,
        sent: 0,
        status: enum_to_db(&SyncOutboxStatus::Pending)?,
        retry_count: 0,
        next_retry_at: None,
        last_error: None,
        last_error_code: None,
        device_id,
        created_at: now,
    };

    diesel::insert_into(sync_outbox::table)
        .values(&row)
        .execute(conn)
        .map_err(StorageError::from)?;

    if !semantic_merge {
        upsert_entity_metadata_preserving_seq_tx(
            conn,
            entity,
            &entity_id,
            &event_id,
            &client_timestamp,
            op,
        )?;
    }

    if entity == SyncEntity::ContributionLimitV2 {
        upsert_entity_metadata_preserving_seq_tx(
            conn,
            entity.conflict_entity(),
            &entity_id,
            &event_id,
            &client_timestamp,
            op,
        )?;
    }

    Ok(event_id)
}

fn to_outbox_event(row: SyncOutboxEventDB) -> Result<SyncOutboxEvent> {
    Ok(SyncOutboxEvent {
        event_id: row.event_id,
        entity: enum_from_db(&row.entity)?,
        entity_id: row.entity_id,
        op: enum_from_db(&row.op)?,
        client_timestamp: row.client_timestamp,
        payload: row.payload,
        payload_key_version: row.payload_key_version,
        sent: row.sent != 0,
        status: enum_from_db(&row.status)?,
        retry_count: row.retry_count,
        next_retry_at: row.next_retry_at,
        last_error: row.last_error,
        last_error_code: row.last_error_code,
        created_at: row.created_at,
    })
}

fn to_entity_metadata(row: SyncEntityMetadataDB) -> Result<SyncEntityMetadata> {
    Ok(SyncEntityMetadata {
        entity: enum_from_db(&row.entity)?,
        entity_id: row.entity_id,
        last_event_id: row.last_event_id,
        last_client_timestamp: row.last_client_timestamp,
        last_op: enum_from_db(&row.last_op)?,
        last_seq: row.last_seq,
    })
}

/// Build an upsert SQL statement from a JSON object and execute it.
/// `conflict_keys` are the columns used in `ON CONFLICT(...)`.
fn upsert_json_row(
    conn: &mut SqliteConnection,
    table: &str,
    conflict_keys: &[&str],
    row: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let fields: Vec<(&String, &serde_json::Value)> = row.iter().collect();
    if fields.is_empty() {
        return Ok(());
    }

    let columns = fields
        .iter()
        .map(|(k, _)| quote_identifier(k))
        .collect::<Vec<_>>()
        .join(", ");
    let values = fields
        .iter()
        .map(|(_, v)| json_value_to_sql_literal(v))
        .collect::<Vec<_>>()
        .join(", ");
    let upserts = fields
        .iter()
        .map(|(k, _)| {
            let q = quote_identifier(k);
            format!("{q}=excluded.{q}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let conflict = conflict_keys
        .iter()
        .map(|k| quote_identifier(k))
        .collect::<Vec<_>>()
        .join(", ");

    let sql = format!(
        "INSERT INTO {table_q} ({columns}) VALUES ({values}) ON CONFLICT({conflict}) DO UPDATE SET {upserts}",
        table_q = quote_identifier(table),
    );
    diesel::sql_query(sql)
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

fn load_entity_metadata_tx(
    conn: &mut SqliteConnection,
    entity_db: &str,
    entity_id: &str,
) -> Result<Option<SyncEntityMetadataDB>> {
    let row = sync_entity_metadata::table
        .find((entity_db.to_string(), entity_id.to_string()))
        .first::<SyncEntityMetadataDB>(conn)
        .optional()
        .map_err(StorageError::from)?;
    Ok(row)
}

fn should_apply_against_metadata(
    entity: SyncEntity,
    meta: &SyncEntityMetadataDB,
    op: SyncOperation,
    client_timestamp: &str,
    event_id: &str,
) -> Result<bool> {
    let previous_op = enum_from_db::<SyncOperation>(&meta.last_op)?;
    // Entities whose IDs come from natural keys: a delete is just another write
    // to a key that can be legitimately re-used, NOT a permanent tombstone. Every
    // op (create/update/delete) competes on timestamp+event_id. The delete-wins /
    // tombstone branches below would otherwise let a stale delete clobber a newer
    // value and permanently swallow any later re-create of a deleted key.
    // Reset restores seeded budget-group UUIDs. Custom group deletes keep
    // permanent tombstones, just as other one-time identities do.
    if entity.reuses_entity_ids()
        || (entity == SyncEntity::BudgetGroup
            && wealthfolio_spending::budget::service::is_default_group_id(&meta.entity_id))
    {
        Ok(should_apply_lww(
            &meta.last_client_timestamp,
            &meta.last_event_id,
            client_timestamp,
            event_id,
        ))
    } else if op == SyncOperation::Delete && previous_op != SyncOperation::Delete {
        Ok(true)
    } else if previous_op == SyncOperation::Delete
        && matches!(op, SyncOperation::Create | SyncOperation::Update)
    {
        Ok(false)
    } else {
        Ok(should_apply_lww(
            &meta.last_client_timestamp,
            &meta.last_event_id,
            client_timestamp,
            event_id,
        ))
    }
}

/// Only an app older than the rules' payee columns omits them. Its write is
/// the whole rule as that app knows it, so the omitted columns become null:
/// keeping a stored condition under its text match type would fail the
/// table's check, and keeping a stored payee would leave devices different.
fn fill_omitted_rule_payee_fields(fields: &mut Vec<(String, serde_json::Value)>) {
    for column in ["payee_id", "match_payee_id"] {
        if !fields.iter().any(|(key, _)| key == column) {
            fields.push((column.to_string(), serde_json::Value::Null));
        }
    }
}

/// An app older than the description leaves it out of a CSV create. Once
/// updated, its migration copies the note into the description of its own row,
/// so copy it the same way here. This relies on current apps always sending the
/// field in a create, null when there is none: one that left it out would have
/// its note copied here but not on its own device.
fn fill_omitted_csv_description(fields: &mut Vec<(String, serde_json::Value)>) {
    let text = |column: &str| {
        fields
            .iter()
            .find(|(key, _)| key == column)
            .and_then(|(_, value)| value.as_str())
    };
    if fields.iter().any(|(key, _)| key == "description") || text("source_system") != Some("CSV") {
        return;
    }
    // SQLite's TRIM, which the migration uses, removes only spaces.
    let note = text("notes").filter(|note| !note.trim_matches(' ').is_empty());
    if let Some(note) = note.map(str::to_string) {
        fields.push(("description".to_string(), serde_json::Value::String(note)));
    }
}

fn validate_spending_decimal_field(
    entity: &SyncEntity,
    fields: &[(String, serde_json::Value)],
) -> Result<()> {
    let field_name = match entity {
        SyncEntity::BudgetTarget => Some("amount"),
        SyncEntity::SpendingSubscription => Some("expected_amount"),
        SyncEntity::BudgetRolloverSetting => Some("starting_balance"),
        _ => None,
    };

    let Some(field_name) = field_name else {
        return Ok(());
    };
    let Some((_, value)) = fields.iter().find(|(key, _)| key == field_name) else {
        return Ok(());
    };
    let Some(amount) = value.as_str() else {
        return Err(Error::Database(DatabaseError::Internal(format!(
            "{} sync payload field '{}' must be a decimal string",
            enum_to_db(entity)?,
            field_name
        ))));
    };

    amount.parse::<Decimal>().map(|_| ()).map_err(|_| {
        Error::Database(DatabaseError::Internal(format!(
            "{} sync payload field '{}' is not a valid decimal",
            enum_to_db(entity).unwrap_or_else(|_| "spending".to_string()),
            field_name
        )))
    })
}

fn is_syncable_system_taxonomy_id(taxonomy_id: &str) -> bool {
    matches!(
        taxonomy_id,
        "custom_groups" | "spending_categories" | "income_sources" | "savings_categories"
    )
}

fn sql_string_list(values: &[String]) -> String {
    values
        .iter()
        .map(|value| format!("'{}'", escape_sqlite_str(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn tombstone_spending_children_for_removed_categories(
    conn: &mut SqliteConnection,
    taxonomy_id: &str,
    category_clause: &str,
    event_id: &str,
    client_timestamp: &str,
    seq: i64,
) -> Result<()> {
    for (entity, table_name) in [
        (
            SyncEntity::ActivityTaxonomyAssignment,
            "activity_taxonomy_assignments",
        ),
        (
            SyncEntity::BudgetGroupAssignment,
            "budget_group_assignments",
        ),
        (SyncEntity::BudgetTarget, "budget_targets"),
        (
            SyncEntity::BudgetRolloverSetting,
            "budget_rollover_settings",
        ),
    ] {
        let sql = format!(
            "SELECT id FROM {} WHERE taxonomy_id = '{}' {}",
            quote_identifier(table_name),
            escape_sqlite_str(taxonomy_id),
            category_clause
        );
        let rows = diesel::sql_query(sql)
            .load::<TextIdRow>(conn)
            .map_err(StorageError::from)?;
        for row in rows {
            // Never lower a newer watermark: under last-writer-wins a removal
            // stamped earlier (another device's clock) would let a delayed write
            // through here that the device which removed the category rejects.
            let entity_db = enum_to_db(&entity)?;
            if let Some(meta) = load_entity_metadata_tx(conn, &entity_db, &row.id)? {
                if !should_apply_lww(
                    &meta.last_client_timestamp,
                    &meta.last_event_id,
                    client_timestamp,
                    event_id,
                ) {
                    continue;
                }
            }
            upsert_entity_metadata_tx(
                conn,
                entity,
                &row.id,
                event_id,
                client_timestamp,
                SyncOperation::Delete,
                seq,
            )?;
        }
    }
    Ok(())
}

fn preset_rule_delete_kind(payload_json: &serde_json::Value) -> Option<&str> {
    payload_json
        .get("preset_delete_kind")
        .or_else(|| payload_json.get("presetDeleteKind"))
        .and_then(serde_json::Value::as_str)
}

fn preset_rule_identity_from_payload(payload_json: &serde_json::Value) -> Option<(String, String)> {
    let preset_id = payload_json
        .get("preset_id")
        .or_else(|| payload_json.get("presetId"))
        .and_then(serde_json::Value::as_str)?;
    let rule_key = payload_json
        .get("preset_rule_key")
        .or_else(|| payload_json.get("presetRuleKey"))
        .and_then(serde_json::Value::as_str)?;
    Some((preset_id.to_string(), rule_key.to_string()))
}

fn preset_rule_payload_str<'a>(
    payload_json: &'a serde_json::Value,
    snake_case: &str,
    camel_case: &str,
) -> Option<&'a str> {
    payload_json
        .get(snake_case)
        .or_else(|| payload_json.get(camel_case))
        .and_then(serde_json::Value::as_str)
}

fn upsert_preset_rule_deletion_tx(
    conn: &mut SqliteConnection,
    preset_id: &str,
    preset_rule_key: &str,
    rule_id: &str,
    deleted_at: &str,
) -> Result<()> {
    diesel::insert_into(spending_preset_rule_deletions::table)
        .values((
            spending_preset_rule_deletions::preset_id.eq(preset_id),
            spending_preset_rule_deletions::preset_rule_key.eq(preset_rule_key),
            spending_preset_rule_deletions::rule_id.eq(rule_id),
            spending_preset_rule_deletions::deleted_at.eq(deleted_at),
        ))
        .on_conflict((
            spending_preset_rule_deletions::preset_id,
            spending_preset_rule_deletions::preset_rule_key,
        ))
        .do_update()
        .set((
            spending_preset_rule_deletions::rule_id.eq(rule_id),
            spending_preset_rule_deletions::deleted_at.eq(deleted_at),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

fn tombstone_remote_preset_rule_delete(
    conn: &mut SqliteConnection,
    rule_id: &str,
    payload_json: &serde_json::Value,
    deleted_at: &str,
) -> Result<()> {
    if preset_rule_delete_kind(payload_json) != Some("rule") {
        return Ok(());
    }
    let Some((preset_id, rule_key)) = preset_rule_identity_from_payload(payload_json) else {
        return Ok(());
    };
    upsert_preset_rule_deletion_tx(conn, &preset_id, &rule_key, rule_id, deleted_at)
}

fn apply_spending_preset_rule_deletion_event(
    conn: &mut SqliteConnection,
    entity_id: &str,
    op: SyncOperation,
    payload_json: &serde_json::Value,
    client_timestamp: &str,
) -> Result<()> {
    let Some((preset_id, rule_key)) = preset_rule_identity_from_payload(payload_json) else {
        return Err(Error::Database(DatabaseError::Internal(
            "spending_preset_rule_deletion payload must include preset_id/preset_rule_key"
                .to_string(),
        )));
    };
    let expected_entity_id = preset_rule_deletion_id(&preset_id, &rule_key);
    if expected_entity_id != entity_id {
        return Err(Error::Database(DatabaseError::Internal(format!(
            "spending_preset_rule_deletion entity_id '{}' does not match payload key '{}'",
            entity_id, expected_entity_id
        ))));
    }

    match op {
        SyncOperation::Delete => {
            diesel::delete(
                spending_preset_rule_deletions::table
                    .filter(spending_preset_rule_deletions::preset_id.eq(&preset_id))
                    .filter(spending_preset_rule_deletions::preset_rule_key.eq(&rule_key)),
            )
            .execute(conn)
            .map_err(StorageError::from)?;
        }
        SyncOperation::Create | SyncOperation::Update => {
            let rule_id =
                preset_rule_payload_str(payload_json, "rule_id", "ruleId").ok_or_else(|| {
                    Error::Database(DatabaseError::Internal(
                        "spending_preset_rule_deletion payload must include rule_id".to_string(),
                    ))
                })?;
            let deleted_at = preset_rule_payload_str(payload_json, "deleted_at", "deletedAt")
                .unwrap_or(client_timestamp);
            upsert_preset_rule_deletion_tx(conn, &preset_id, &rule_key, rule_id, deleted_at)?;
        }
    }

    Ok(())
}

fn addon_storage_identity_from_payload(
    payload_json: &serde_json::Value,
) -> Option<(String, String)> {
    let addon_id = payload_json
        .get("addon_id")
        .or_else(|| payload_json.get("addonId"))
        .and_then(serde_json::Value::as_str)?;
    let key = payload_json
        .get("key")
        .and_then(serde_json::Value::as_str)?;
    Some((addon_id.to_string(), key.to_string()))
}

fn apply_addon_storage_event(
    conn: &mut SqliteConnection,
    entity_id: &str,
    op: SyncOperation,
    payload_json: &serde_json::Value,
    _client_timestamp: &str,
) -> Result<()> {
    let Some((addon_id, key)) = addon_storage_identity_from_payload(payload_json) else {
        return Err(Error::Database(DatabaseError::Internal(
            "addon_storage payload must include addon_id/key".to_string(),
        )));
    };
    let expected_entity_id = addon_storage_id(&addon_id, &key);
    if expected_entity_id != entity_id {
        return Err(Error::Database(DatabaseError::Internal(format!(
            "addon_storage entity_id '{}' does not match payload key '{}'",
            entity_id, expected_entity_id
        ))));
    }

    match op {
        SyncOperation::Delete => {
            diesel::delete(
                addon_storage::table
                    .filter(addon_storage::addon_id.eq(&addon_id))
                    .filter(addon_storage::key.eq(&key)),
            )
            .execute(conn)
            .map_err(StorageError::from)?;
        }
        SyncOperation::Create | SyncOperation::Update => {
            let value = payload_json
                .get("value")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    Error::Database(DatabaseError::Internal(
                        "addon_storage payload must include value".to_string(),
                    ))
                })?;
            diesel::replace_into(addon_storage::table)
                .values((
                    addon_storage::addon_id.eq(&addon_id),
                    addon_storage::key.eq(&key),
                    addon_storage::value.eq(value),
                ))
                .execute(conn)
                .map_err(StorageError::from)?;
        }
    }

    Ok(())
}

/// Convert a serializable DB model to a JSON object with snake_case keys
/// suitable for SQL upsert. Returns None if serialization fails.
fn model_to_sql_fields<T: serde::Serialize>(
    model: &T,
) -> Result<serde_json::Map<String, serde_json::Value>> {
    let value = serde_json::to_value(model)?;
    let obj = value.as_object().ok_or_else(|| {
        Error::Database(DatabaseError::Internal(
            "Expected JSON object from model serialization".to_string(),
        ))
    })?;

    // The DB models use #[serde(rename_all = "camelCase")], so we need to
    // convert keys back to snake_case for the DB columns.
    let mut fields = serde_json::Map::new();
    for (key, val) in obj {
        let snake = normalize_payload_key_to_snake_case(key);
        let col = if snake.is_empty() { key.clone() } else { snake };
        fields.insert(col, val.clone());
    }
    Ok(fields)
}

/// Apply a custom taxonomy bundle event (create/update/delete).
/// For create/update: upserts taxonomy row, upserts each category, deletes stale categories.
/// For delete: deletes custom taxonomy rows, or only categories for seeded system taxonomies.
fn apply_custom_taxonomy_event(
    conn: &mut SqliteConnection,
    taxonomy_id: &str,
    op: SyncOperation,
    payload_json: &serde_json::Value,
    event_id: &str,
    client_timestamp: &str,
    seq: i64,
) -> Result<()> {
    match op {
        SyncOperation::Delete => {
            tombstone_spending_children_for_removed_categories(
                conn,
                taxonomy_id,
                "",
                event_id,
                client_timestamp,
                seq,
            )?;
            let sql = if is_syncable_system_taxonomy_id(taxonomy_id) {
                format!(
                    "DELETE FROM \"taxonomy_categories\" WHERE \"taxonomy_id\" = '{}'",
                    escape_sqlite_str(taxonomy_id)
                )
            } else {
                format!(
                    "DELETE FROM \"taxonomies\" WHERE \"id\" = '{}'",
                    escape_sqlite_str(taxonomy_id)
                )
            };
            diesel::sql_query(sql)
                .execute(conn)
                .map_err(StorageError::from)?;
        }
        SyncOperation::Create | SyncOperation::Update => {
            let bundle: crate::taxonomies::CustomTaxonomyPayload =
                serde_json::from_value(payload_json.clone()).map_err(|e| {
                    Error::Database(DatabaseError::Internal(format!(
                        "Invalid custom_taxonomy payload: {}",
                        e
                    )))
                })?;

            // Reject most system taxonomy payloads; these seeded taxonomies allow user categories.
            if bundle.taxonomy.is_system != 0
                && !is_syncable_system_taxonomy_id(&bundle.taxonomy.id)
            {
                return Err(Error::Database(DatabaseError::Internal(
                    "Cannot sync system taxonomy".to_string(),
                )));
            }

            // Validate payload taxonomy ID matches event entity_id
            if bundle.taxonomy.id != taxonomy_id {
                return Err(Error::Database(DatabaseError::Internal(format!(
                    "custom_taxonomy payload id '{}' does not match entity_id '{}'",
                    bundle.taxonomy.id, taxonomy_id
                ))));
            }

            // Validate all categories belong to this taxonomy
            for cat in &bundle.categories {
                if cat.taxonomy_id != taxonomy_id {
                    return Err(Error::Database(DatabaseError::Internal(format!(
                        "custom_taxonomy category '{}' has taxonomy_id '{}', expected '{}'",
                        cat.id, cat.taxonomy_id, taxonomy_id
                    ))));
                }
            }

            // Upsert taxonomy row only for custom taxonomies; seeded system taxonomies are local.
            if !is_syncable_system_taxonomy_id(taxonomy_id) {
                let tax_fields = model_to_sql_fields(&bundle.taxonomy)?;
                upsert_json_row(conn, "taxonomies", &["id"], &tax_fields)?;
            }

            // Upsert each category
            let redirects = crate::taxonomies::sync::category_merge_redirects(conn)?;
            let mut incoming_cat_ids: Vec<String> = Vec::new();
            for cat in &bundle.categories {
                if redirects
                    .iter()
                    .any(|r| r.taxonomy_id == taxonomy_id && r.source_id == cat.id)
                {
                    continue;
                }
                incoming_cat_ids.push(cat.id.clone());
                let cat_fields = model_to_sql_fields(cat)?;
                upsert_json_row(
                    conn,
                    "taxonomy_categories",
                    &["taxonomy_id", "id"],
                    &cat_fields,
                )?;
            }

            // Delete local categories that are NOT in the incoming payload.
            // A stale bundle may predate a later merge destination. Those
            // identities cannot be deleted through ordinary category deletion;
            // retain them when an older device omits them from its category list.
            for redirect in &redirects {
                if redirect.taxonomy_id == taxonomy_id {
                    incoming_cat_ids.push(
                        crate::spending::category_merge::redirected_category(
                            &redirects,
                            taxonomy_id,
                            &redirect.source_id,
                        )?
                        .to_string(),
                    );
                }
            }
            // This cascades their assignments via FK ON DELETE CASCADE.
            if incoming_cat_ids.is_empty() {
                tombstone_spending_children_for_removed_categories(
                    conn,
                    taxonomy_id,
                    "",
                    event_id,
                    client_timestamp,
                    seq,
                )?;
                let sql = format!(
                    "DELETE FROM \"taxonomy_categories\" WHERE \"taxonomy_id\" = '{}'",
                    escape_sqlite_str(taxonomy_id)
                );
                diesel::sql_query(sql)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            } else {
                let placeholders = sql_string_list(&incoming_cat_ids);
                let category_clause = format!("AND category_id NOT IN ({})", placeholders);
                tombstone_spending_children_for_removed_categories(
                    conn,
                    taxonomy_id,
                    &category_clause,
                    event_id,
                    client_timestamp,
                    seq,
                )?;
                let sql = format!(
                    "DELETE FROM \"taxonomy_categories\" WHERE \"taxonomy_id\" = '{}' AND \"id\" NOT IN ({})",
                    escape_sqlite_str(taxonomy_id),
                    placeholders
                );
                diesel::sql_query(sql)
                    .execute(conn)
                    .map_err(StorageError::from)?;
            }
        }
    }

    // Mark both tables as touched
    let now = Utc::now().to_rfc3339();
    for table in &["taxonomies", "taxonomy_categories"] {
        diesel::insert_into(sync_table_state::table)
            .values(SyncTableStateDB {
                table_name: table.to_string(),
                enabled: 1,
                last_snapshot_restore_at: None,
                last_incremental_apply_at: Some(now.clone()),
            })
            .on_conflict(sync_table_state::table_name)
            .do_update()
            .set((
                sync_table_state::enabled.eq(1),
                sync_table_state::last_incremental_apply_at.eq(Some(now.clone())),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;
    }

    Ok(())
}

/// Validate the versioned row, then leave only ordinary fields for the row clock.
fn take_contribution_limit_settings(
    conn: &mut SqliteConnection,
    entity_id: &str,
    payload: &mut serde_json::Value,
) -> Result<(bool, Option<String>)> {
    let object = payload.as_object().ok_or_else(|| {
        Error::Validation(ValidationError::InvalidInput(
            "Contribution limit payload must be an object".into(),
        ))
    })?;
    let fields = normalize_payload_fields(
        conn,
        "contribution_limits",
        object
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )?;
    if fields
        .iter()
        .any(|(key, value)| key == "id" && !payload_value_matches_entity_id(value, entity_id))
    {
        return Err(Error::Validation(ValidationError::InvalidInput(
            "Contribution limit payload id does not match entity id".into(),
        )));
    }
    let recurring = fields
        .iter()
        .find(|(key, _)| key == "is_recurring")
        .and_then(|(_, value)| value.as_bool())
        .ok_or_else(|| {
            Error::Validation(ValidationError::InvalidInput(
                "Contribution limit recurrence must be a boolean".into(),
            ))
        })?;
    let invalid_exclusions = || {
        Error::Validation(ValidationError::InvalidInput(
            "Contribution limit exclusions must be null or a JSON array of activity ids".into(),
        ))
    };
    let excluded = match fields
        .iter()
        .find(|(key, _)| key == "excluded_activity_ids")
        .map(|(_, value)| value)
    {
        Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(ids)) => {
            serde_json::from_str::<Vec<String>>(ids).map_err(|_| invalid_exclusions())?;
            Some(ids.clone())
        }
        _ => return Err(invalid_exclusions()),
    };
    *payload = serde_json::Value::Object(
        fields
            .into_iter()
            .filter(|(key, _)| key != "is_recurring" && key != "excluded_activity_ids")
            .collect(),
    );
    Ok((recurring, excluded))
}

fn mark_table_incremental_applied_tx(conn: &mut SqliteConnection, table_name: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    diesel::insert_into(sync_table_state::table)
        .values(SyncTableStateDB {
            table_name: table_name.to_string(),
            enabled: 1,
            last_snapshot_restore_at: None,
            last_incremental_apply_at: Some(now.clone()),
        })
        .on_conflict(sync_table_state::table_name)
        .do_update()
        .set((
            sync_table_state::enabled.eq(1),
            sync_table_state::last_incremental_apply_at.eq(Some(now)),
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_remote_event_lww_tx(
    conn: &mut SqliteConnection,
    pending: &BrokerActivityPatchQueue,
    entity: SyncEntity,
    entity_id_value: String,
    op: SyncOperation,
    event_id_value: String,
    client_timestamp_value: String,
    seq_value: i64,
    payload_json: serde_json::Value,
) -> Result<bool> {
    let (entity, mut entity_id_value, mut payload_json) = if entity == SyncEntity::AssetLogo {
        let (id, payload) = translate_legacy_asset_logo_event(&entity_id_value, payload_json)?;
        (SyncEntity::EntityImage, id, payload)
    } else {
        (entity, entity_id_value, payload_json)
    };
    let wire_entity = entity;
    let entity = entity.conflict_entity();
    let already_applied = sync_applied_events::table
        .find(&event_id_value)
        .first::<SyncAppliedEventDB>(conn)
        .optional()
        .map_err(StorageError::from)?
        .is_some();
    if already_applied {
        return Ok(false);
    }

    // Another device's edit to its copy of a broker account applies to this
    // device's copy, and competes with this device's edits under its id.
    // An account this device deleted stays deleted, so a late edit to it doesn't
    // reach the copy broker sync made since. A payload naming another account is
    // left for the id check below to refuse.
    if entity == SyncEntity::Account && op != SyncOperation::Delete {
        let deleted_here = load_entity_metadata_tx(conn, &enum_to_db(&entity)?, &entity_id_value)?
            .map(|meta| enum_from_db::<SyncOperation>(&meta.last_op))
            .transpose()?
            == Some(SyncOperation::Delete);
        let names_event_account = payload_json
            .get("id")
            .is_none_or(|id| payload_value_matches_entity_id(id, &entity_id_value));
        let local_id = if deleted_here || !names_event_account {
            None
        } else {
            local_id_of_synced_broker_account(conn, &payload_json, &entity_id_value)?
        };
        if let Some(local_id) = local_id {
            if let Some(payload_id) = payload_json.get_mut("id") {
                *payload_id = serde_json::Value::String(local_id.clone());
            }
            entity_id_value = local_id;
        }
    }

    let entity_db = enum_to_db(&wire_entity)?;
    let metadata_row = load_entity_metadata_tx(conn, &enum_to_db(&entity)?, &entity_id_value)?;

    let (semantic_merge, merge_changed) = if entity == SyncEntity::CustomTaxonomy
        && op != SyncOperation::Delete
    {
        let bundle: crate::taxonomies::CustomTaxonomyPayload =
            serde_json::from_value(payload_json.clone()).map_err(|e| {
                Error::Database(DatabaseError::Internal(format!(
                    "Invalid custom_taxonomy payload: {e}"
                )))
            })?;
        if bundle.taxonomy.id != entity_id_value
            || bundle
                .categories
                .iter()
                .any(|c| c.taxonomy_id != entity_id_value)
        {
            return Err(
                ValidationError::InvalidInput("Category merge taxonomy mismatch".into()).into(),
            );
        }
        let changed = crate::spending::category_merge::apply_merge_receipts(
            conn,
            &entity_id_value,
            &bundle.category_merges,
            &event_id_value,
            &client_timestamp_value,
            seq_value,
        )?;
        if changed {
            for table in [
                "taxonomy_categories",
                "activity_taxonomy_assignments",
                "spending_activity_splits",
                "spending_categorization_rules",
                "budget_targets",
                "budget_group_assignments",
                "app_settings",
            ] {
                mark_table_incremental_applied_tx(conn, table)?;
            }
        }
        (bundle.merge_operation, changed)
    } else {
        (false, false)
    };

    let budget_context_applies = entity != SyncEntity::BudgetTarget
        || crate::spending::category_merge::budget_write_context_applies(
            conn,
            &entity_id_value,
            &mut payload_json,
        )?;

    let versioned_settings = if wire_entity == SyncEntity::ContributionLimitV2
        && op != SyncOperation::Delete
    {
        let value = take_contribution_limit_settings(conn, &entity_id_value, &mut payload_json)?;
        let deleted = metadata_row
            .as_ref()
            .map(|meta| enum_from_db::<SyncOperation>(&meta.last_op))
            .transpose()?
            == Some(SyncOperation::Delete);
        let settings_metadata = load_entity_metadata_tx(conn, &entity_db, &entity_id_value)?;
        let applies = !deleted
            && match settings_metadata.as_ref() {
                Some(meta) => should_apply_against_metadata(
                    wire_entity,
                    meta,
                    op,
                    &client_timestamp_value,
                    &event_id_value,
                )?,
                None => true,
            };
        applies.then_some(value)
    } else {
        None
    };

    let mut should_apply = !semantic_merge
        && budget_context_applies
        && match metadata_row.as_ref() {
            Some(meta) => should_apply_against_metadata(
                entity,
                meta,
                op,
                &client_timestamp_value,
                &event_id_value,
            )?,
            None => true,
        };

    let mut record_applied_event = true;
    if should_apply {
        let mut applied_entity_change = true;
        if entity == SyncEntity::CustomTaxonomy {
            apply_custom_taxonomy_event(
                conn,
                &entity_id_value,
                op,
                &payload_json,
                &event_id_value,
                &client_timestamp_value,
                seq_value,
            )?;
        } else if entity == SyncEntity::BrokerActivityUserPatch {
            match op {
                SyncOperation::Create | SyncOperation::Update => {
                    match apply_broker_activity_user_patch_tx(
                        conn,
                        pending,
                        &entity_id_value,
                        &event_id_value,
                        &payload_json,
                        &client_timestamp_value,
                        seq_value,
                        op,
                    )? {
                        BrokerActivityUserPatchApplyOutcome::Applied => {
                            mark_table_incremental_applied_tx(conn, "activities")?;
                        }
                        BrokerActivityUserPatchApplyOutcome::MissingTarget => {
                            applied_entity_change = false;
                            record_applied_event = false;
                        }
                    }
                }
                SyncOperation::Delete => {
                    applied_entity_change = false;
                }
            }
        } else if entity == SyncEntity::SpendingSetting
            && !is_syncable_spending_setting_key(&entity_id_value)
        {
            log::warn!(
                "Skipping unsupported synced spending setting '{}'",
                entity_id_value
            );
            applied_entity_change = false;
        } else if entity == SyncEntity::AppPreference
            && !is_syncable_app_preference_key(&entity_id_value)
        {
            log::warn!(
                "Skipping unsupported synced app preference '{}'",
                entity_id_value
            );
            applied_entity_change = false;
        } else if entity == SyncEntity::SpendingPresetRuleDeletion {
            apply_spending_preset_rule_deletion_event(
                conn,
                &entity_id_value,
                op,
                &payload_json,
                &client_timestamp_value,
            )?;
            mark_table_incremental_applied_tx(conn, "spending_preset_rule_deletions")?;
        } else if entity == SyncEntity::AddonStorage {
            apply_addon_storage_event(
                conn,
                &entity_id_value,
                op,
                &payload_json,
                &client_timestamp_value,
            )?;
            mark_table_incremental_applied_tx(conn, "addon_storage")?;
        } else if let Some((table_name, pk_name)) = entity_storage_mapping(&entity) {
            match op {
                SyncOperation::Delete => {
                    if entity == SyncEntity::Account {
                        crate::accounts::delete_account_references(conn, &entity_id_value)?;
                    }
                    if entity == SyncEntity::SpendingCategorizationRule {
                        tombstone_remote_preset_rule_delete(
                            conn,
                            &entity_id_value,
                            &payload_json,
                            &client_timestamp_value,
                        )?;
                    }
                    let sql = format!(
                        "DELETE FROM {} WHERE {} = '{}'",
                        quote_identifier(table_name),
                        quote_identifier(pk_name),
                        escape_sqlite_str(&entity_id_value)
                    );
                    diesel::sql_query(sql)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }
                SyncOperation::Create | SyncOperation::Update => {
                    let payload_obj = payload_json.as_object().ok_or_else(|| {
                        Error::Database(DatabaseError::Internal(
                            "Sync payload must be a JSON object".to_string(),
                        ))
                    })?;

                    let fields: Vec<(String, serde_json::Value)> = payload_obj
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    let mut fields = normalize_payload_fields(conn, table_name, fields)?;
                    if entity == SyncEntity::Quote && !normalize_synced_quote_time(&mut fields) {
                        log::warn!(
                            "Skipping synced quote '{}' with an unreadable timestamp",
                            entity_id_value
                        );
                        applied_entity_change = false;
                    } else if entity == SyncEntity::Quote
                        && synced_quote_day_is_taken(conn, &fields, &entity_id_value)?
                    {
                        log::warn!(
                            "Skipping synced quote '{}': another quote of its asset and source holds its day",
                            entity_id_value
                        );
                        applied_entity_change = false;
                    }
                    if entity == SyncEntity::Account
                        && synced_account_copies_a_broker_account(conn, &fields, &entity_id_value)?
                    {
                        log::warn!(
                            "Skipping a synced account: this device holds more than one copy of its broker account"
                        );
                        applied_entity_change = false;
                    }
                    if entity == SyncEntity::Snapshot && !synced_snapshot_payload_is_safe(&fields) {
                        log::warn!(
                            "Skipping synced snapshot '{}' with an unsupported source or malformed date",
                            entity_id_value
                        );
                        applied_entity_change = false;
                    }
                    if let Some((_, payload_pk)) = fields.iter().find(|(k, _)| k == pk_name) {
                        if !payload_value_matches_entity_id(payload_pk, &entity_id_value) {
                            return Err(Error::Database(DatabaseError::Internal(format!(
                                "Sync payload PK '{}' does not match entity_id '{}'",
                                pk_name, entity_id_value
                            ))));
                        }
                    } else {
                        fields.push((
                            pk_name.to_string(),
                            serde_json::Value::String(entity_id_value.clone()),
                        ));
                    }
                    if entity == SyncEntity::EntityImage
                        && !synced_image_id_matches_slot(&fields, &entity_id_value)
                    {
                        return Err(Error::Database(DatabaseError::Internal(format!(
                            "Synced image '{entity_id_value}' does not match its slot"
                        ))));
                    }
                    validate_spending_decimal_field(&entity, &fields)?;
                    if entity == SyncEntity::SpendingCategorizationRule {
                        fill_omitted_rule_payee_fields(&mut fields);
                    }
                    if !crate::spending::category_merge::normalize_synced_reference(
                        conn,
                        entity,
                        &mut fields,
                    )? {
                        applied_entity_change = false;
                    }

                    let existing_account_binding =
                        if entity == SyncEntity::Account && applied_entity_change {
                            let existing = load_account_binding_tx(conn, &entity_id_value)?;
                            reconcile_synced_account_binding_tx(
                                conn,
                                &entity_id_value,
                                &event_id_value,
                                &client_timestamp_value,
                                &mut fields,
                            )?;
                            existing
                        } else {
                            None
                        };
                    let final_account_binding = (entity == SyncEntity::Account
                        && applied_entity_change)
                        .then(|| account_binding_from_fields(&fields));

                    let upserts = fields
                        .iter()
                        .map(|(k, _)| {
                            let quoted = quote_identifier(k);
                            format!("{quoted}=excluded.{quoted}")
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    // Added after `upserts`, so a row already here keeps its own.
                    // An older app's edit can arrive first, while its create waits
                    // to be retried, so an update that inserts gets it too.
                    if entity == SyncEntity::Activity {
                        fill_omitted_csv_description(&mut fields);
                    }
                    let columns = fields
                        .iter()
                        .map(|(k, _)| quote_identifier(k))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let values = fields
                        .iter()
                        .map(|(_, v)| json_value_to_sql_literal(v))
                        .collect::<Vec<_>>()
                        .join(", ");

                    let sql = format!(
                        "INSERT INTO {} ({columns}) VALUES ({values}) \
                         ON CONFLICT({}) DO UPDATE SET {upserts}",
                        quote_identifier(table_name),
                        quote_identifier(pk_name)
                    );
                    if applied_entity_change {
                        diesel::sql_query(sql)
                            .execute(conn)
                            .map_err(StorageError::from)?;
                    }

                    if applied_entity_change && entity == SyncEntity::Account {
                        if let (Some(previous), Some(current)) =
                            (existing_account_binding, final_account_binding)
                        {
                            if previous != current {
                                clear_broker_sync_state_for_account_tx(conn, &entity_id_value)?;
                            }
                        }
                    }

                    if applied_entity_change && matches!(entity, SyncEntity::Snapshot) {
                        rebuild_snapshot_positions_from_snapshot_row_tx(conn, &entity_id_value)?;
                        mark_table_incremental_applied_tx(conn, "snapshot_positions")?;
                    }
                }
            }

            mark_table_incremental_applied_tx(conn, table_name)?;
        }

        if applied_entity_change {
            upsert_entity_metadata_tx(
                conn,
                entity,
                &entity_id_value,
                &event_id_value,
                &client_timestamp_value,
                op,
                seq_value,
            )?;
            if wire_entity == SyncEntity::ContributionLimitV2 && op == SyncOperation::Delete {
                upsert_entity_metadata_tx(
                    conn,
                    wire_entity,
                    &entity_id_value,
                    &event_id_value,
                    &client_timestamp_value,
                    op,
                    seq_value,
                )?;
            }
        } else {
            should_apply = false;
        }
    }

    if let Some((recurring, excluded)) = versioned_settings {
        let affected =
            diesel::update(crate::schema::contribution_limits::table.find(&entity_id_value))
                .set((
                    crate::schema::contribution_limits::is_recurring.eq(recurring),
                    crate::schema::contribution_limits::excluded_activity_ids.eq(excluded),
                ))
                .execute(conn)
                .map_err(StorageError::from)?;
        if affected > 0 {
            upsert_entity_metadata_tx(
                conn,
                wire_entity,
                &entity_id_value,
                &event_id_value,
                &client_timestamp_value,
                op,
                seq_value,
            )?;
            mark_table_incremental_applied_tx(conn, "contribution_limits")?;
            should_apply = true;
        }
    }

    if record_applied_event {
        diesel::insert_into(sync_applied_events::table)
            .values(SyncAppliedEventDB {
                event_id: event_id_value,
                seq: seq_value,
                entity: entity_db,
                entity_id: entity_id_value,
                applied_at: Utc::now().to_rfc3339(),
            })
            .on_conflict(sync_applied_events::event_id)
            .do_nothing()
            .execute(conn)
            .map_err(StorageError::from)?;
    }

    Ok(should_apply || merge_changed)
}

pub struct AppSyncRepository {
    pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl AppSyncRepository {
    pub fn new(
        pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        writer: WriteHandle,
    ) -> Self {
        Self { pool, writer }
    }

    pub fn get_cursor(&self) -> Result<i64> {
        let mut conn = get_connection(&self.pool)?;
        let row = sync_cursor::table
            .find(1)
            .first::<SyncCursorDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(row.map(|r| r.cursor).unwrap_or(0))
    }

    pub fn get_portfolio_generation(&self) -> Result<Option<i32>> {
        let mut conn = get_connection(&self.pool)?;
        let row = sync_cursor::table
            .find(1)
            .first::<SyncCursorDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(row.and_then(|r| r.portfolio_generation))
    }

    pub async fn set_portfolio_generation(&self, generation: Option<i32>) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                let row = SyncCursorDB {
                    id: 1,
                    cursor: 0,
                    updated_at: now.clone(),
                    portfolio_generation: generation,
                };

                diesel::insert_into(sync_cursor::table)
                    .values(&row)
                    .on_conflict(sync_cursor::id)
                    .do_update()
                    .set((
                        sync_cursor::portfolio_generation.eq(generation),
                        sync_cursor::updated_at.eq(now),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    pub async fn set_cursor(&self, cursor_value: i64) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                let row = SyncCursorDB {
                    id: 1,
                    cursor: cursor_value,
                    updated_at: now.clone(),
                    portfolio_generation: None,
                };

                diesel::insert_into(sync_cursor::table)
                    .values(&row)
                    .on_conflict(sync_cursor::id)
                    .do_update()
                    .set((
                        sync_cursor::cursor.eq(cursor_value),
                        sync_cursor::updated_at.eq(now),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    pub fn get_engine_status(&self) -> Result<SyncEngineStatus> {
        let mut conn = get_connection(&self.pool)?;
        let cursor = sync_cursor::table
            .find(1)
            .first::<SyncCursorDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?
            .map(|row| row.cursor)
            .unwrap_or(0);
        let engine = sync_engine_state::table
            .find(1)
            .first::<SyncEngineStateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        let pending_status = enum_to_db(&SyncOutboxStatus::Pending)?;
        let dead_status = enum_to_db(&SyncOutboxStatus::Dead)?;
        let waiting_to_send: i64 = sync_outbox::table
            .filter(
                sync_outbox::status
                    .eq(&pending_status)
                    .and(sync_outbox::sent.eq(0)),
            )
            .count()
            .get_result(&mut conn)
            .map_err(StorageError::from)?;
        let unresolved_outgoing: i64 = sync_outbox::table
            .filter(sync_outbox::status.eq(&dead_status))
            .filter(
                sync_outbox::last_error_code
                    .is_null()
                    .or(sync_outbox::last_error_code.ne("dismissed")),
            )
            .count()
            .get_result(&mut conn)
            .map_err(StorageError::from)?;

        let paused = read_device_setting(&mut conn, DEVICE_SYNC_PAUSED_SETTING_KEY)?
            .is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let portfolio_sync_enabled = Self::resolve_portfolio_sync_enabled_tx(&mut conn)?;
        let last_successful_check_at =
            read_device_setting(&mut conn, DEVICE_SYNC_LAST_CHECK_SETTING_KEY)?;
        let last_cycle_status = engine.as_ref().and_then(|s| s.last_cycle_status.clone());
        let update_needed = last_cycle_status.as_deref() == Some("update_required");

        Ok(SyncEngineStatus {
            cursor,
            last_push_at: engine.as_ref().and_then(|s| s.last_push_at.clone()),
            last_pull_at: engine.as_ref().and_then(|s| s.last_pull_at.clone()),
            last_error: engine.as_ref().and_then(|s| s.last_error.clone()),
            consecutive_failures: engine.as_ref().map(|s| s.consecutive_failures).unwrap_or(0),
            next_retry_at: engine.as_ref().and_then(|s| s.next_retry_at.clone()),
            last_cycle_status,
            last_cycle_duration_ms: engine.and_then(|s| s.last_cycle_duration_ms),
            last_successful_check_at,
            waiting_to_send,
            unresolved_outgoing,
            update_needed,
            paused,
            portfolio_sync_enabled,
        })
    }

    fn resolve_portfolio_sync_enabled_tx(conn: &mut SqliteConnection) -> Result<bool> {
        if let Some(explicit) =
            read_device_setting(conn, DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY)?
        {
            return Ok(explicit.eq_ignore_ascii_case("true"));
        }

        // Preserve portfolio sync consent for installations upgraded from versions
        // predating the explicit `device_sync.portfolio_sync_enabled` setting.
        let has_bootstrap_config: i64 = sync_device_config::table
            .filter(sync_device_config::last_bootstrap_at.is_not_null())
            .count()
            .get_result(conn)
            .map_err(StorageError::from)?;
        if has_bootstrap_config > 0 {
            return Ok(true);
        }

        let has_cursor_progress = sync_cursor::table
            .find(1)
            .first::<SyncCursorDB>(conn)
            .optional()
            .map_err(StorageError::from)?
            .is_some_and(|row| row.cursor > 0);
        if has_cursor_progress {
            return Ok(true);
        }

        let has_engine_activity = sync_engine_state::table
            .find(1)
            .first::<SyncEngineStateDB>(conn)
            .optional()
            .map_err(StorageError::from)?
            .is_some_and(|row| row.last_push_at.is_some() || row.last_pull_at.is_some());
        if has_engine_activity {
            return Ok(true);
        }

        if read_device_setting(conn, DEVICE_SYNC_PAUSED_SETTING_KEY)?.is_some() {
            return Ok(true);
        }

        Ok(false)
    }

    pub fn is_portfolio_sync_enabled(&self) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        Self::resolve_portfolio_sync_enabled_tx(&mut conn)
    }

    pub async fn set_portfolio_sync_enabled(&self, enabled: bool) -> Result<()> {
        let value = if enabled { "true" } else { "false" }.to_string();
        self.writer
            .exec(move |conn| {
                upsert_device_setting(conn, DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY, &value)
            })
            .await
    }

    pub fn is_sync_paused(&self) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        Ok(
            read_device_setting(&mut conn, DEVICE_SYNC_PAUSED_SETTING_KEY)?
                .is_some_and(|v| v.eq_ignore_ascii_case("true")),
        )
    }

    pub async fn set_sync_paused(&self, paused: bool) -> Result<()> {
        let value = if paused { "true" } else { "false" }.to_string();
        self.writer
            .exec(move |conn| upsert_device_setting(conn, DEVICE_SYNC_PAUSED_SETTING_KEY, &value))
            .await
    }

    pub async fn retry_unresolved_outgoing(&self) -> Result<usize> {
        self.writer
            .exec(move |conn| {
                let dead_status = enum_to_db(&SyncOutboxStatus::Dead)?;
                let pending_status = enum_to_db(&SyncOutboxStatus::Pending)?;
                let updated = diesel::update(
                    sync_outbox::table
                        .filter(sync_outbox::status.eq(dead_status))
                        .filter(
                            sync_outbox::last_error_code
                                .is_null()
                                .or(sync_outbox::last_error_code
                                    .ne("dismissed")
                                    .and(sync_outbox::last_error_code.ne("permanent"))),
                        ),
                )
                .set((
                    sync_outbox::status.eq(pending_status),
                    sync_outbox::retry_count.eq(0),
                    sync_outbox::next_retry_at.eq::<Option<String>>(None),
                    sync_outbox::last_error.eq::<Option<String>>(None),
                    sync_outbox::last_error_code.eq::<Option<String>>(None),
                ))
                .execute(conn)
                .map_err(StorageError::from)?;
                Ok(updated)
            })
            .await
    }

    pub async fn dismiss_unresolved(&self) -> Result<usize> {
        self.writer
            .exec(move |conn| {
                let dead_status = enum_to_db(&SyncOutboxStatus::Dead)?;
                let marked =
                    diesel::update(sync_outbox::table.filter(sync_outbox::status.eq(dead_status)))
                        .set(sync_outbox::last_error_code.eq(Some("dismissed".to_string())))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                Ok(marked)
            })
            .await
    }

    pub fn needs_bootstrap(&self, device_id: &str) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        let config = sync_device_config::table
            .find(device_id)
            .first::<SyncDeviceConfigDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        let stale_cursor_detected = sync_engine_state::table
            .find(1)
            .first::<SyncEngineStateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?
            .and_then(|row| row.last_cycle_status)
            .is_some_and(|status| status == "stale_cursor");

        Ok(match config {
            None => true,
            Some(row) => row.last_bootstrap_at.is_none() || stale_cursor_detected,
        })
    }

    /// Returns `true` when this device is recovering an established sync stream
    /// (prior bootstrap, stale cursor, recoverable trust reset, or legacy sync
    /// history) rather than performing first-time setup.
    pub fn is_recovery_restore(&self, device_id: &str) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        if let Some(explicit_recovery) =
            read_device_setting(&mut conn, DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY)?
        {
            if explicit_recovery.eq_ignore_ascii_case("true") {
                return Ok(true);
            }
            if explicit_recovery.eq_ignore_ascii_case("false") {
                return Ok(false);
            }
        }

        let has_device_bootstrap = sync_device_config::table
            .find(device_id)
            .first::<SyncDeviceConfigDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?
            .is_some_and(|row| row.last_bootstrap_at.is_some());
        if has_device_bootstrap {
            return Ok(true);
        }

        let engine_state = sync_engine_state::table
            .find(1)
            .first::<SyncEngineStateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        if engine_state
            .as_ref()
            .and_then(|row| row.last_cycle_status.as_deref())
            == Some("stale_cursor")
        {
            return Ok(true);
        }

        // Established or legacy profiles may lack `last_bootstrap_at` on the
        // current device row while already holding sync cursor/engine history
        // (even after explicit `portfolio_sync_enabled` is materialized).
        let has_any_bootstrap: i64 = sync_device_config::table
            .filter(sync_device_config::last_bootstrap_at.is_not_null())
            .count()
            .get_result(&mut conn)
            .map_err(StorageError::from)?;
        if has_any_bootstrap > 0 {
            return Ok(true);
        }
        let has_cursor_progress = sync_cursor::table
            .find(1)
            .first::<SyncCursorDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?
            .is_some_and(|row| row.cursor > 0);
        if has_cursor_progress {
            return Ok(true);
        }
        if engine_state
            .as_ref()
            .is_some_and(|row| row.last_push_at.is_some() || row.last_pull_at.is_some())
        {
            return Ok(true);
        }
        if read_device_setting(&mut conn, DEVICE_SYNC_PAUSED_SETTING_KEY)?.is_some() {
            return Ok(true);
        }

        Ok(false)
    }

    pub fn get_local_sync_data_summary(&self) -> Result<SyncLocalDataSummary> {
        let mut conn = get_connection(&self.pool)?;
        let mut total_rows = 0_i64;
        let mut non_empty_tables = Vec::new();

        for table in APP_SYNC_TABLES {
            let table_ident = quote_identifier(table);
            let count_sql = match snapshot_copy_filter_for_table(table) {
                Some(where_clause) => {
                    format!("SELECT COUNT(*) AS count FROM {table_ident} WHERE {where_clause}")
                }
                None => format!("SELECT COUNT(*) AS count FROM {table_ident}"),
            };
            let row = diesel::sql_query(count_sql)
                .get_result::<TableRowCountResult>(&mut conn)
                .map_err(StorageError::from)?;
            total_rows += row.count;
            if row.count > 0 {
                non_empty_tables.push(SyncTableRowCount {
                    table: table.to_string(),
                    rows: row.count,
                });
            }
        }

        non_empty_tables.sort_by(|a, b| b.rows.cmp(&a.rows).then_with(|| a.table.cmp(&b.table)));

        Ok(SyncLocalDataSummary {
            total_rows,
            non_empty_tables,
        })
    }

    fn summarize_local_tables_tx(
        conn: &mut SqliteConnection,
        unfiltered: &[&str],
        filtered: &[SyncTableFilterSpec],
    ) -> Result<SyncLocalDataSummary> {
        let mut total_rows = 0_i64;
        let mut non_empty_tables = Vec::new();

        let mut record_table = |table: &str, filter: Option<SyncRowFilter>| -> Result<()> {
            let table_ident = quote_identifier(table);
            let count_sql = match filter.map(SyncRowFilter::sql) {
                Some(filter) => {
                    format!("SELECT COUNT(*) AS count FROM {table_ident} WHERE {filter}")
                }
                None => format!("SELECT COUNT(*) AS count FROM {table_ident}"),
            };
            let row = diesel::sql_query(count_sql)
                .get_result::<TableRowCountResult>(conn)
                .map_err(StorageError::from)?;
            total_rows += row.count;
            if row.count > 0 {
                non_empty_tables.push(SyncTableRowCount {
                    table: table.to_string(),
                    rows: row.count,
                });
            }
            Ok(())
        };

        for table in unfiltered {
            record_table(table, None)?;
        }
        for spec in filtered {
            record_table(spec.table, Some(spec.filter))?;
        }

        non_empty_tables.sort_by(|a, b| b.rows.cmp(&a.rows).then_with(|| a.table.cmp(&b.table)));

        Ok(SyncLocalDataSummary {
            total_rows,
            non_empty_tables,
        })
    }

    fn summarize_local_tables(
        &self,
        unfiltered: &[&str],
        filtered: &[SyncTableFilterSpec],
    ) -> Result<SyncLocalDataSummary> {
        let mut conn = get_connection(&self.pool)?;
        Self::summarize_local_tables_tx(&mut conn, unfiltered, filtered)
    }

    fn compute_local_restore_revision_tx(conn: &mut SqliteConnection) -> Result<String> {
        #[derive(diesel::QueryableByName)]
        struct FingerprintRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            row_repr: String,
        }

        let mut hasher = Sha256::new();

        let mut hash_table = |table: &str, where_clause: Option<&str>| -> Result<()> {
            let columns: Vec<String> = load_table_columns(conn, "main", table)?
                .into_iter()
                .filter(|col| !(table == "entity_images" && col == "data"))
                .collect();
            if columns.is_empty() {
                return Ok(());
            }
            hasher.update(b"TABLE:");
            hasher.update(table.as_bytes());
            hasher.update(b"\n");

            let table_ident = quote_identifier(table);
            let cols_expr = columns
                .iter()
                .map(|col| format!("quote({})", quote_identifier(col)))
                .collect::<Vec<_>>()
                .join(" || ',' || ");
            let sql = match where_clause {
                Some(filter) => format!(
                    "SELECT ({cols_expr}) AS row_repr FROM {table_ident} WHERE {filter} ORDER BY rowid"
                ),
                None => {
                    format!("SELECT ({cols_expr}) AS row_repr FROM {table_ident} ORDER BY rowid")
                }
            };
            let rows = diesel::sql_query(sql)
                .load_iter::<FingerprintRow, diesel::connection::DefaultLoadingMode>(conn)
                .map_err(StorageError::from)?;
            for row in rows {
                let row = row.map_err(StorageError::from)?;
                hasher.update(row.row_repr.as_bytes());
                hasher.update(b"\n");
            }
            Ok(())
        };

        // Hash all synced user-data tables, excluding derived CALCULATED portfolio
        // projections, background provider quotes, system import templates, and
        // non-syncable device settings so background work does not invalidate
        // pending restore consent.
        for table in APP_SYNC_TABLES {
            let filter = match *table {
                "holdings_snapshots" => Some(SyncRowFilter::NonCalculatedHoldings.sql()),
                "snapshot_positions" => Some(SyncRowFilter::NonCalculatedPositions.sql()),
                "quotes" => Some(SyncRowFilter::ManualQuotes.sql()),
                "import_templates" => Some(SyncRowFilter::UserImportTemplates.sql()),
                "app_settings" => Some(SyncRowFilter::SyncableSettings.sql()),
                "taxonomies" => Some(SyncRowFilter::UserTaxonomies.sql()),
                "taxonomy_categories" => Some(SyncRowFilter::SyncableTaxonomyCategories.sql()),
                _ => None,
            };
            hash_table(table, filter)?;
        }

        // Hash pending/unresolved outgoing state and deferred/LWW metadata that
        // replacement discards, ignoring already-sent/dismissed outbox rows so
        // routine outbox pruning does not invalidate consent.
        hash_table(
            "sync_outbox",
            Some(SyncRowFilter::UnresolvedOutboxRows.sql()),
        )?;
        hash_table("sync_pending_broker_patches", None)?;
        hash_table("sync_entity_metadata", None)?;

        Ok(hex::encode(hasher.finalize()))
    }

    pub fn get_local_sync_overwrite_risk_summary(&self) -> Result<SyncLocalDataSummary> {
        self.summarize_local_tables(
            OVERWRITE_RISK_UNFILTERED_TABLES,
            OVERWRITE_RISK_FILTERED_TABLES,
        )
    }

    /// Captures both the conservative overwrite-risk count and a deterministic
    /// local portfolio revision in a single read transaction so intervening writes
    /// during consent or backup are detected before destructive replacement.
    pub fn get_local_restore_guard(&self) -> Result<LocalRestoreGuard> {
        let mut conn = get_connection(&self.pool)?;
        conn.transaction::<LocalRestoreGuard, StorageError, _>(|tx| {
            let summary = Self::summarize_local_tables_tx(
                tx,
                OVERWRITE_RISK_UNFILTERED_TABLES,
                OVERWRITE_RISK_FILTERED_TABLES,
            )
            .map_err(StorageError::from)?;
            let revision =
                Self::compute_local_restore_revision_tx(tx).map_err(StorageError::from)?;
            Ok(LocalRestoreGuard {
                local_rows: summary.total_rows,
                revision,
            })
        })
        .map_err(Error::from)
    }

    /// Counts user portfolio records (including untouched broker-imported accounts)
    /// while ignoring migration-seeded system rows, so initial source confirmation can
    /// accurately identify a fresh empty device.
    pub fn get_local_portfolio_data_summary(&self) -> Result<SyncLocalDataSummary> {
        self.summarize_local_tables(
            PORTFOLIO_DATA_UNFILTERED_TABLES,
            USER_MODIFIED_BUDGET_TABLES,
        )
    }

    pub async fn upsert_device_config(
        &self,
        device_id_value: String,
        key_version_value: Option<i32>,
        trust_state_value: String,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let row = SyncDeviceConfigDB {
                    device_id: device_id_value.clone(),
                    key_version: key_version_value,
                    trust_state: trust_state_value.clone(),
                    last_bootstrap_at: None,
                    min_snapshot_created_at: None,
                };

                diesel::insert_into(sync_device_config::table)
                    .values(&row)
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set((
                        sync_device_config::key_version.eq(key_version_value),
                        sync_device_config::trust_state.eq(trust_state_value),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    /// Atomically disable portfolio replication consent and invalidate obsolete
    /// bootstrap markers BEFORE mutating credentials during re-pairing so a
    /// partial network failure mid-confirmation can never leave stale replication
    /// running under the new credentials. Local financial data and outbox are
    /// preserved untouched.
    pub async fn prepare_local_state_for_re_pair(&self) -> Result<()> {
        self.writer
            .exec(move |conn| {
                upsert_device_setting(conn, DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY, "false")?;
                // Mark that re-pairing returns this device to first-time setup rather
                // than recovery of an established cursor/stream.
                upsert_device_setting(conn, DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY, "false")?;
                diesel::update(sync_device_config::table)
                    .set((
                        sync_device_config::last_bootstrap_at.eq(None::<String>),
                        sync_device_config::min_snapshot_created_at.eq(None::<String>),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                diesel::update(sync_engine_state::table)
                    .set(sync_engine_state::last_cycle_status.eq(None::<String>))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    /// Mark a device as trusted while explicitly invalidating any obsolete
    /// `last_bootstrap_at` timestamp (e.g. after re-pairing a stale device on a
    /// new key epoch) without touching local financial data.
    pub async fn mark_device_trusted_awaiting_bootstrap(
        &self,
        device_id_value: String,
        key_version_value: Option<i32>,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let row = SyncDeviceConfigDB {
                    device_id: device_id_value.clone(),
                    key_version: key_version_value,
                    trust_state: "trusted".to_string(),
                    last_bootstrap_at: None,
                    min_snapshot_created_at: None,
                };

                diesel::insert_into(sync_device_config::table)
                    .values(&row)
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set((
                        sync_device_config::key_version.eq(key_version_value),
                        sync_device_config::trust_state.eq("trusted"),
                        sync_device_config::last_bootstrap_at.eq(None::<String>),
                        sync_device_config::min_snapshot_created_at.eq(None::<String>),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    /// Detach broker integration state while retaining accounts and financial rows.
    /// Only used after an explicitly confirmed Connect identity change.
    pub async fn clear_connect_binding_state(&self) -> Result<()> {
        self.reset_sync_session(true).await
    }

    /// Read a profile-local setting excluded from Device Sync.
    pub fn get_local_device_setting(&self, key: &str) -> Result<Option<String>> {
        let mut conn = get_connection(&self.pool)?;
        read_device_setting(&mut conn, key)
    }

    /// Upsert a profile-local setting excluded from Device Sync.
    pub async fn set_local_device_setting(&self, key: String, value: String) -> Result<()> {
        self.writer
            .exec(move |conn| upsert_device_setting(conn, &key, &value))
            .await
    }

    /// Delete a profile-local setting excluded from Device Sync.
    pub async fn delete_local_device_setting(&self, key: String) -> Result<()> {
        self.writer
            .exec(move |conn| delete_device_setting(conn, &key))
            .await
    }

    pub async fn reset_local_sync_session(&self) -> Result<()> {
        self.reset_sync_session(false).await
    }

    /// Reset the local sync cursor and control-plane tables after a recoverable
    /// device trust reset (new key epoch) while preserving the user's
    /// `portfolio_sync_enabled` consent and keeping initial bootstrap pending.
    pub async fn reset_local_sync_session_for_trusted_epoch(
        &self,
        device_id_value: String,
        key_version_value: i32,
    ) -> Result<()> {
        let sync_state = self.writer.sync_state();
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                // Materialize inferred pre-B1 consent before clearing cursors/bootstrap rows.
                let effective_consent = Self::resolve_portfolio_sync_enabled_tx(conn)?;
                Self::reset_sync_session_in_tx(conn, false, true, &now, None)?;
                if effective_consent {
                    upsert_device_setting(conn, DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY, "true")?;
                    upsert_device_setting(conn, DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY, "true")?;
                }
                sync_state.broker_activity_patches.clear();

                diesel::insert_into(sync_device_config::table)
                    .values(SyncDeviceConfigDB {
                        device_id: device_id_value.clone(),
                        key_version: Some(key_version_value),
                        trust_state: "trusted".to_string(),
                        last_bootstrap_at: None,
                        min_snapshot_created_at: None,
                    })
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set((
                        sync_device_config::key_version.eq(Some(key_version_value)),
                        sync_device_config::trust_state.eq("trusted"),
                        sync_device_config::last_bootstrap_at.eq(None::<String>),
                        sync_device_config::min_snapshot_created_at.eq(None::<String>),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    fn reset_sync_session_in_tx(
        conn: &mut diesel::SqliteConnection,
        detach_connect: bool,
        preserve_consent: bool,
        now: &str,
        portfolio_generation: Option<i32>,
    ) -> Result<()> {
        if detach_connect {
            diesel::sql_query("DELETE FROM brokers_sync_state")
                .execute(conn)
                .map_err(StorageError::from)?;
            diesel::sql_query("UPDATE accounts SET provider=NULL, provider_account_id=NULL WHERE provider IS NOT NULL OR provider_account_id IS NOT NULL")
                .execute(conn)
                .map_err(StorageError::from)?;
            diesel::delete(
                app_settings::table
                    .filter(app_settings::setting_key.like("household_share_config:%")),
            )
            .execute(conn)
            .map_err(StorageError::from)?;
            diesel::sql_query("INSERT INTO app_settings(setting_key, setting_value) VALUES ('sync_enabled','false') ON CONFLICT(setting_key) DO UPDATE SET setting_value='false'")
                .execute(conn)
                .map_err(StorageError::from)?;
        }

        // Preserve evidence of prior local edits/deletions (e.g. deleted seeded
        // defaults on an otherwise empty profile) before clearing sync control
        // tables, so a subsequent restore still prompts for consent.
        let prior_user_sync_state = Self::summarize_local_tables_tx(
            conn,
            &["sync_entity_metadata", "sync_pending_broker_patches"],
            &[SyncTableFilterSpec {
                table: "sync_outbox",
                filter: SyncRowFilter::UnresolvedOutboxRows,
            }],
        )?;
        if prior_user_sync_state.total_rows > 0 {
            upsert_device_setting(conn, DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY, "true")?;
        }

        diesel::delete(sync_outbox::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        diesel::delete(sync_entity_metadata::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        diesel::delete(sync_applied_events::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        diesel::delete(sync_pending_broker_patches::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        diesel::delete(sync_table_state::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        diesel::delete(sync_device_config::table)
            .execute(conn)
            .map_err(StorageError::from)?;
        if preserve_consent {
            diesel::delete(crate::schema::app_settings::table.filter(
                crate::schema::app_settings::setting_key.eq_any([
                    DEVICE_SYNC_PAUSED_SETTING_KEY,
                    DEVICE_SYNC_LAST_CHECK_SETTING_KEY,
                    DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY,
                ]),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;
        } else {
            diesel::delete(crate::schema::app_settings::table.filter(
                crate::schema::app_settings::setting_key.eq_any([
                    DEVICE_SYNC_PAUSED_SETTING_KEY,
                    DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY,
                    DEVICE_SYNC_LAST_CHECK_SETTING_KEY,
                    DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY,
                ]),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;
        }

        diesel::insert_into(sync_cursor::table)
            .values(SyncCursorDB {
                id: 1,
                cursor: 0,
                updated_at: now.to_string(),
                portfolio_generation,
            })
            .on_conflict(sync_cursor::id)
            .do_update()
            .set((
                sync_cursor::cursor.eq(0),
                sync_cursor::updated_at.eq(now),
                sync_cursor::portfolio_generation.eq(portfolio_generation),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;

        diesel::insert_into(sync_engine_state::table)
            .values(SyncEngineStateDB {
                id: 1,
                lock_version: 0,
                last_push_at: None,
                last_pull_at: None,
                last_error: None,
                consecutive_failures: 0,
                next_retry_at: None,
                last_cycle_status: None,
                last_cycle_duration_ms: None,
            })
            .on_conflict(sync_engine_state::id)
            .do_update()
            .set((
                sync_engine_state::lock_version.eq(0),
                sync_engine_state::last_push_at.eq::<Option<String>>(None),
                sync_engine_state::last_pull_at.eq::<Option<String>>(None),
                sync_engine_state::last_error.eq::<Option<String>>(None),
                sync_engine_state::consecutive_failures.eq(0),
                sync_engine_state::next_retry_at.eq::<Option<String>>(None),
                sync_engine_state::last_cycle_status.eq::<Option<String>>(None),
                sync_engine_state::last_cycle_duration_ms.eq::<Option<i64>>(None),
            ))
            .execute(conn)
            .map_err(StorageError::from)?;

        Ok(())
    }

    async fn reset_sync_session(&self, detach_connect: bool) -> Result<()> {
        let sync_state = self.writer.sync_state();
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                Self::reset_sync_session_in_tx(conn, detach_connect, false, &now, None)?;
                sync_state.broker_activity_patches.clear();
                Ok(())
            })
            .await
    }

    pub async fn reset_and_mark_bootstrap_complete(
        &self,
        device_id_value: String,
        key_version_value: Option<i32>,
    ) -> Result<()> {
        self.reset_and_mark_bootstrap_complete_with_generation(
            device_id_value,
            key_version_value,
            None,
        )
        .await
    }

    pub async fn reset_and_mark_bootstrap_complete_with_generation(
        &self,
        device_id_value: String,
        key_version_value: Option<i32>,
        portfolio_generation_value: Option<i32>,
    ) -> Result<()> {
        let sync_state = self.writer.sync_state();
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                Self::reset_sync_session_in_tx(
                    conn,
                    false,
                    true,
                    &now,
                    portfolio_generation_value,
                )?;
                sync_state.broker_activity_patches.clear();

                diesel::insert_into(sync_device_config::table)
                    .values(SyncDeviceConfigDB {
                        device_id: device_id_value.clone(),
                        key_version: key_version_value,
                        trust_state: "trusted".to_string(),
                        last_bootstrap_at: Some(now.clone()),
                        min_snapshot_created_at: None,
                    })
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set((
                        sync_device_config::key_version.eq(key_version_value),
                        sync_device_config::trust_state.eq("trusted"),
                        sync_device_config::last_bootstrap_at.eq(Some(now.clone())),
                        sync_device_config::min_snapshot_created_at.eq(None::<String>),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    /// Complete empty-stream initial snapshot bootstrap without deleting local
    /// outbox edits created after the exported snapshot transaction.
    pub async fn complete_initial_snapshot_bootstrap(
        &self,
        device_id_value: String,
        key_version_value: Option<i32>,
        portfolio_generation_value: Option<i32>,
        exported_max_outbox_rowid: i64,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();

                // Remove only outbox rows already reflected in the exported snapshot image.
                // Any concurrent user edit or broker import written after export (rowid > max)
                // remains queued so the first sync cycle pushes it cleanly.
                diesel::sql_query("DELETE FROM sync_outbox WHERE rowid <= ?1")
                    .bind::<diesel::sql_types::BigInt, _>(exported_max_outbox_rowid)
                    .execute(conn)
                    .map_err(StorageError::from)?;

                diesel::delete(
                    crate::schema::app_settings::table.filter(
                        crate::schema::app_settings::setting_key
                            .eq(DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY),
                    ),
                )
                .execute(conn)
                .map_err(StorageError::from)?;

                diesel::insert_into(sync_cursor::table)
                    .values(SyncCursorDB {
                        id: 1,
                        cursor: 0,
                        updated_at: now.clone(),
                        portfolio_generation: portfolio_generation_value,
                    })
                    .on_conflict(sync_cursor::id)
                    .do_update()
                    .set((
                        sync_cursor::cursor.eq(0),
                        sync_cursor::updated_at.eq(&now),
                        sync_cursor::portfolio_generation.eq(portfolio_generation_value),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: 0,
                        last_push_at: None,
                        last_pull_at: None,
                        last_error: None,
                        consecutive_failures: 0,
                        next_retry_at: None,
                        last_cycle_status: None,
                        last_cycle_duration_ms: None,
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set((
                        sync_engine_state::last_error.eq::<Option<String>>(None),
                        sync_engine_state::consecutive_failures.eq(0),
                        sync_engine_state::next_retry_at.eq::<Option<String>>(None),
                        sync_engine_state::last_cycle_status.eq::<Option<String>>(None),
                        sync_engine_state::last_cycle_duration_ms.eq::<Option<i64>>(None),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                diesel::insert_into(sync_device_config::table)
                    .values(SyncDeviceConfigDB {
                        device_id: device_id_value.clone(),
                        key_version: key_version_value,
                        trust_state: "trusted".to_string(),
                        last_bootstrap_at: Some(now.clone()),
                        min_snapshot_created_at: None,
                    })
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set((
                        sync_device_config::key_version.eq(key_version_value),
                        sync_device_config::trust_state.eq("trusted"),
                        sync_device_config::last_bootstrap_at.eq(Some(now.clone())),
                        sync_device_config::min_snapshot_created_at.eq(None::<String>),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(())
            })
            .await
    }

    /// Persist the bootstrap freshness gate for a device.
    /// Uses upsert so the gate is stored even if no device_config row exists yet.
    pub async fn set_min_snapshot_created_at(
        &self,
        device_id_value: String,
        value: String,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                diesel::insert_into(sync_device_config::table)
                    .values(SyncDeviceConfigDB {
                        device_id: device_id_value.clone(),
                        key_version: None,
                        trust_state: "untrusted".to_string(),
                        last_bootstrap_at: None,
                        min_snapshot_created_at: Some(value.clone()),
                    })
                    .on_conflict(sync_device_config::device_id)
                    .do_update()
                    .set(sync_device_config::min_snapshot_created_at.eq(Some(&value)))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    /// Read the bootstrap freshness gate for a device.
    pub fn get_min_snapshot_created_at(&self, device_id_value: &str) -> Result<Option<String>> {
        let mut conn = get_connection(&self.pool)?;
        let row = sync_device_config::table
            .filter(sync_device_config::device_id.eq(device_id_value))
            .select(sync_device_config::min_snapshot_created_at)
            .first::<Option<String>>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(row.flatten())
    }

    /// Clear the bootstrap freshness gate for ALL devices.
    /// Used during logout/reset/reinitialize flows.
    pub async fn clear_all_min_snapshot_created_at(&self) -> Result<()> {
        self.writer
            .exec(move |conn| {
                diesel::update(sync_device_config::table)
                    .set(sync_device_config::min_snapshot_created_at.eq(None::<String>))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    /// Clear the bootstrap freshness gate for a device.
    pub async fn clear_min_snapshot_created_at(&self, device_id_value: String) -> Result<()> {
        self.writer
            .exec(move |conn| {
                diesel::update(
                    sync_device_config::table
                        .filter(sync_device_config::device_id.eq(&device_id_value)),
                )
                .set(sync_device_config::min_snapshot_created_at.eq(None::<String>))
                .execute(conn)
                .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub fn list_pending_outbox(&self, limit_value: i64) -> Result<Vec<SyncOutboxEvent>> {
        let mut conn = get_connection(&self.pool)?;
        let now = Utc::now().to_rfc3339();
        let pending_status = enum_to_db(&SyncOutboxStatus::Pending)?;
        log::debug!(
            "[OutboxQuery] status_filter={}, sent_filter=0, now={}, limit={}",
            pending_status,
            now,
            limit_value
        );

        let rows = sync_outbox::table
            .filter(
                sync_outbox::status
                    .eq(pending_status)
                    .and(sync_outbox::sent.eq(0)),
            )
            .filter(
                sync_outbox::next_retry_at
                    .is_null()
                    .or(sync_outbox::next_retry_at.le(now)),
            )
            .order(sync_outbox::created_at.asc())
            .limit(limit_value)
            .load::<SyncOutboxEventDB>(&mut conn)
            .map_err(StorageError::from)?;

        log::debug!("[OutboxQuery] Found {} pending outbox events", rows.len());
        rows.into_iter().map(to_outbox_event).collect()
    }

    pub fn next_outbox_retry_at(&self) -> Result<Option<String>> {
        let mut conn = get_connection(&self.pool)?;
        let pending_status = enum_to_db(&SyncOutboxStatus::Pending)?;
        let retry_at = sync_outbox::table
            .filter(
                sync_outbox::status
                    .eq(pending_status)
                    .and(sync_outbox::sent.eq(0)),
            )
            .select(diesel::dsl::min(sync_outbox::next_retry_at))
            .first::<Option<String>>(&mut conn)
            .map_err(StorageError::from)?;
        Ok(retry_at)
    }

    pub fn known_outbox_event_ids(&self, event_ids: &[String]) -> Result<HashSet<String>> {
        if event_ids.is_empty() {
            return Ok(HashSet::new());
        }
        let mut conn = get_connection(&self.pool)?;
        let mut found = HashSet::new();
        for chunk in event_ids.chunks(500) {
            let rows = sync_outbox::table
                .filter(sync_outbox::event_id.eq_any(chunk))
                .select(sync_outbox::event_id)
                .load::<String>(&mut conn)
                .map_err(StorageError::from)?;
            found.extend(rows);
        }
        Ok(found)
    }

    pub async fn mark_outbox_sent(&self, event_ids: Vec<String>) -> Result<()> {
        if event_ids.is_empty() {
            return Ok(());
        }

        self.writer
            .exec(move |conn| {
                diesel::update(sync_outbox::table.filter(sync_outbox::event_id.eq_any(event_ids)))
                    .set((
                        sync_outbox::sent.eq(1),
                        sync_outbox::status.eq(enum_to_db(&SyncOutboxStatus::Sent)?),
                        sync_outbox::next_retry_at.eq::<Option<String>>(None),
                        sync_outbox::last_error.eq::<Option<String>>(None),
                        sync_outbox::last_error_code.eq::<Option<String>>(None),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn schedule_outbox_retry(
        &self,
        event_ids: Vec<String>,
        backoff_seconds: i64,
        last_error: Option<String>,
        last_error_code: Option<String>,
    ) -> Result<()> {
        if event_ids.is_empty() {
            return Ok(());
        }

        self.writer
            .exec(move |conn| {
                let retry_at = (Utc::now() + Duration::seconds(backoff_seconds)).to_rfc3339();
                let rows = sync_outbox::table
                    .filter(sync_outbox::event_id.eq_any(&event_ids))
                    .load::<SyncOutboxEventDB>(conn)
                    .map_err(StorageError::from)?;

                for row in rows {
                    diesel::update(sync_outbox::table.find(row.event_id))
                        .set((
                            sync_outbox::retry_count.eq(row.retry_count + 1),
                            sync_outbox::next_retry_at.eq(Some(retry_at.clone())),
                            sync_outbox::status.eq(enum_to_db(&SyncOutboxStatus::Pending)?),
                            sync_outbox::last_error.eq(last_error.clone()),
                            sync_outbox::last_error_code.eq(last_error_code.clone()),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }
                Ok(())
            })
            .await
    }

    pub async fn upsert_entity_metadata(&self, metadata: SyncEntityMetadata) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let row = SyncEntityMetadataDB {
                    entity: enum_to_db(&metadata.entity)?,
                    entity_id: metadata.entity_id.clone(),
                    last_event_id: metadata.last_event_id.clone(),
                    last_client_timestamp: metadata.last_client_timestamp.clone(),
                    last_op: enum_to_db(&metadata.last_op)?,
                    last_seq: metadata.last_seq,
                };

                diesel::insert_into(sync_entity_metadata::table)
                    .values(&row)
                    .on_conflict((
                        sync_entity_metadata::entity,
                        sync_entity_metadata::entity_id,
                    ))
                    .do_update()
                    .set((
                        sync_entity_metadata::last_event_id.eq(row.last_event_id.clone()),
                        sync_entity_metadata::last_client_timestamp
                            .eq(row.last_client_timestamp.clone()),
                        sync_entity_metadata::last_op.eq(row.last_op.clone()),
                        sync_entity_metadata::last_seq.eq(row.last_seq),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub fn get_entity_metadata(
        &self,
        entity: SyncEntity,
        entity_id_value: &str,
    ) -> Result<Option<SyncEntityMetadata>> {
        let mut conn = get_connection(&self.pool)?;
        let entity_value = enum_to_db(&entity)?;
        let row = sync_entity_metadata::table
            .find((entity_value, entity_id_value))
            .first::<SyncEntityMetadataDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        row.map(to_entity_metadata).transpose()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn apply_remote_event_lww(
        &self,
        entity: SyncEntity,
        entity_id_value: String,
        op: SyncOperation,
        event_id_value: String,
        client_timestamp_value: String,
        seq_value: i64,
        payload_json: serde_json::Value,
    ) -> Result<bool> {
        let sync_state = self.writer.sync_state();
        self.writer
            .exec(move |conn| {
                if entity == SyncEntity::Account {
                    // Checked below, after a missing institution is cleared.
                    diesel::sql_query("PRAGMA defer_foreign_keys = ON")
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }
                let account_payload = (entity == SyncEntity::Account).then(|| payload_json.clone());
                apply_remote_event_lww_tx(
                    conn,
                    &sync_state.broker_activity_patches,
                    entity,
                    entity_id_value.clone(),
                    op,
                    event_id_value.clone(),
                    client_timestamp_value,
                    seq_value,
                    payload_json,
                )
                .and_then(|applied| {
                    if let Some(payload) = account_payload.filter(|_| applied) {
                        let account_id = replayed_account_id_tx(conn, &entity_id_value, &payload)?;
                        clear_missing_account_platforms_tx(conn, &[account_id.as_str()])?;
                        // Fail here, not at the commit, where a failed check
                        // would leave the writer's transaction open.
                        ensure_account_platform_exists_tx(conn, &account_id)?;
                    }
                    Ok(applied)
                })
                .map_err(|err| {
                    replay_apply_error(
                        entity,
                        &entity_id_value,
                        op,
                        &event_id_value,
                        seq_value,
                        err,
                    )
                })
            })
            .await
    }

    pub async fn apply_remote_events_lww_batch(
        &self,
        events: Vec<(
            SyncEntity,
            String,
            SyncOperation,
            String,
            String,
            i64,
            serde_json::Value,
        )>,
    ) -> Result<usize> {
        if events.is_empty() {
            return Ok(0);
        }

        let sync_state = self.writer.sync_state();
        self.writer
            .exec(move |conn| {
                // Defer FK checks during batch replay — events may arrive
                // out of dependency order (e.g. activity before its account).
                // Note: writer actor wraps jobs in a transaction, and SQLite
                // ignores PRAGMA foreign_keys toggles inside active transactions.
                // defer_foreign_keys applies to the current transaction and lets
                // constraints validate at commit time.
                diesel::sql_query("PRAGMA defer_foreign_keys = ON")
                    .execute(conn)
                    .map_err(StorageError::from)?;

                let result = (|| -> Result<usize> {
                    let mut fk_check_tables = Vec::new();
                    for (entity, ..) in &events {
                        if let Some((table, _)) = replay_checked_table(entity) {
                            if !fk_check_tables.contains(&table) {
                                fk_check_tables.push(table);
                            }
                        }
                    }

                    // An event that fails, or that wrote a row failing the FK check,
                    // is dead-lettered and the rest of the page is replayed from the
                    // start, still in order: replaying it out of order could let a
                    // cascade miss rows it would otherwise remove. Each retry skips
                    // at least one more event, so the loop ends.
                    let pending = &sync_state.broker_activity_patches;
                    let mut skipped = vec![false; events.len()];
                    loop {
                        // A rolled-back attempt must not leave patches it queued.
                        let pending_before = pending.snapshot();
                        let attempt = conn.transaction(|conn| {
                            apply_replay_attempt_tx(
                                conn,
                                pending,
                                &events,
                                &skipped,
                                &fk_check_tables,
                            )
                        });
                        match attempt {
                            Ok(applied) => return Ok(applied),
                            Err(ReplayAttemptError::Culprits(culprits)) => {
                                pending.restore(pending_before);
                                for (index, error) in culprits {
                                    let (entity, entity_id, op, event_id, _, seq, _) =
                                        &events[index];
                                    log::warn!(
                                        "[DeviceSync] Skipping replay event after non-transient apply failure: entity={:?} entity_id={} op={:?} event_id={} seq={} error={}",
                                        entity,
                                        entity_id,
                                        op,
                                        event_id,
                                        seq,
                                        error
                                    );
                                    skipped[index] = true;
                                }
                            }
                            Err(ReplayAttemptError::Failed(err)) => {
                                pending.restore(pending_before);
                                return Err(err);
                            }
                        }
                    }
                })();

                let _ = diesel::sql_query("PRAGMA defer_foreign_keys = OFF").execute(conn);
                result
            })
            .await
    }

    pub async fn acquire_cycle_lock(&self) -> Result<i64> {
        self.writer
            .exec(move |conn| {
                let state = sync_engine_state::table
                    .find(1)
                    .first::<SyncEngineStateDB>(conn)
                    .optional()
                    .map_err(StorageError::from)?;

                let next_lock_version = state.map(|s| s.lock_version + 1).unwrap_or(1);
                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: next_lock_version,
                        last_push_at: None,
                        last_pull_at: None,
                        last_error: None,
                        consecutive_failures: 0,
                        next_retry_at: None,
                        last_cycle_status: None,
                        last_cycle_duration_ms: None,
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set(sync_engine_state::lock_version.eq(next_lock_version))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                Ok(next_lock_version)
            })
            .await
    }

    pub fn verify_cycle_lock(&self, expected_version: i64) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        let state = sync_engine_state::table
            .find(1)
            .first::<SyncEngineStateDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(state
            .map(|s| s.lock_version == expected_version)
            .unwrap_or(false))
    }

    pub async fn mark_push_completed(&self) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: 0,
                        last_push_at: Some(now.clone()),
                        last_pull_at: None,
                        last_error: None,
                        consecutive_failures: 0,
                        next_retry_at: None,
                        last_cycle_status: None,
                        last_cycle_duration_ms: None,
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set((
                        sync_engine_state::last_push_at.eq(Some(now)),
                        sync_engine_state::last_error.eq::<Option<String>>(None),
                        sync_engine_state::consecutive_failures.eq(0),
                        sync_engine_state::next_retry_at.eq::<Option<String>>(None),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn mark_pull_completed(&self) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: 0,
                        last_push_at: None,
                        last_pull_at: Some(now.clone()),
                        last_error: None,
                        consecutive_failures: 0,
                        next_retry_at: None,
                        last_cycle_status: None,
                        last_cycle_duration_ms: None,
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set((
                        sync_engine_state::last_pull_at.eq(Some(now)),
                        sync_engine_state::last_error.eq::<Option<String>>(None),
                        sync_engine_state::consecutive_failures.eq(0),
                        sync_engine_state::next_retry_at.eq::<Option<String>>(None),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn mark_engine_error(&self, error_message: String) -> Result<()> {
        self.writer
            .exec(move |conn| {
                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: 0,
                        last_push_at: None,
                        last_pull_at: None,
                        last_error: Some(error_message.clone()),
                        consecutive_failures: 1,
                        next_retry_at: None,
                        last_cycle_status: Some("error".to_string()),
                        last_cycle_duration_ms: None,
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set((
                        sync_engine_state::last_error.eq(Some(error_message)),
                        sync_engine_state::consecutive_failures
                            .eq(sync_engine_state::consecutive_failures + 1),
                        sync_engine_state::last_cycle_status.eq(Some("error")),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub fn has_applied_event(&self, event_id_value: &str) -> Result<bool> {
        let mut conn = get_connection(&self.pool)?;
        let existing = sync_applied_events::table
            .find(event_id_value)
            .first::<SyncAppliedEventDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(existing.is_some())
    }

    pub async fn mark_applied_event(
        &self,
        event_id_value: String,
        seq_value: i64,
        entity_value: SyncEntity,
        entity_id_value: String,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                let row = SyncAppliedEventDB {
                    event_id: event_id_value.clone(),
                    seq: seq_value,
                    entity: enum_to_db(&entity_value)?,
                    entity_id: entity_id_value,
                    applied_at: Utc::now().to_rfc3339(),
                };

                diesel::insert_into(sync_applied_events::table)
                    .values(&row)
                    .on_conflict(sync_applied_events::event_id)
                    .do_nothing()
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn prune_applied_events_up_to_seq(&self, seq_cutoff: i64) -> Result<usize> {
        self.writer
            .exec(move |conn| {
                let deleted = diesel::delete(
                    sync_applied_events::table.filter(sync_applied_events::seq.le(seq_cutoff)),
                )
                .execute(conn)
                .map_err(StorageError::from)?;
                Ok(deleted)
            })
            .await
    }

    pub async fn prune_sync_outbox(
        &self,
        sent_before: DateTime<Utc>,
        dead_before: DateTime<Utc>,
    ) -> Result<usize> {
        self.writer
            .exec(move |conn| {
                let sent_status = enum_to_db(&SyncOutboxStatus::Sent)?;
                let dead_status = enum_to_db(&SyncOutboxStatus::Dead)?;
                let sent_cutoff = sent_before.to_rfc3339();
                let dead_cutoff = dead_before.to_rfc3339();

                let sent_deleted = diesel::delete(
                    sync_outbox::table
                        .filter(sync_outbox::status.eq(sent_status))
                        .filter(sync_outbox::created_at.lt(sent_cutoff)),
                )
                .execute(conn)
                .map_err(StorageError::from)?;

                // Never silently prune unresolved outgoing Dead rows; only prune
                // Dead rows the user explicitly dismissed once older than dead_before.
                let dead_deleted = diesel::delete(
                    sync_outbox::table
                        .filter(sync_outbox::status.eq(dead_status))
                        .filter(sync_outbox::last_error_code.eq(Some("dismissed")))
                        .filter(sync_outbox::created_at.lt(dead_cutoff)),
                )
                .execute(conn)
                .map_err(StorageError::from)?;

                Ok(sent_deleted + dead_deleted)
            })
            .await
    }

    pub async fn mark_table_incremental_applied(&self, table_name_value: String) -> Result<()> {
        validate_sync_table(&table_name_value)?;
        self.writer
            .exec(move |conn| {
                let now = Utc::now().to_rfc3339();
                diesel::insert_into(sync_table_state::table)
                    .values(SyncTableStateDB {
                        table_name: table_name_value.clone(),
                        enabled: 1,
                        last_snapshot_restore_at: None,
                        last_incremental_apply_at: Some(now.clone()),
                    })
                    .on_conflict(sync_table_state::table_name)
                    .do_update()
                    .set((
                        sync_table_state::enabled.eq(1),
                        sync_table_state::last_incremental_apply_at.eq(Some(now)),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn mark_outbox_dead(
        &self,
        event_ids: Vec<String>,
        error_message: Option<String>,
        error_code: Option<String>,
    ) -> Result<()> {
        if event_ids.is_empty() {
            return Ok(());
        }

        self.writer
            .exec(move |conn| {
                diesel::update(sync_outbox::table.filter(sync_outbox::event_id.eq_any(event_ids)))
                    .set((
                        sync_outbox::status.eq(enum_to_db(&SyncOutboxStatus::Dead)?),
                        sync_outbox::last_error.eq(error_message),
                        sync_outbox::last_error_code.eq(error_code),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }

    pub async fn mark_cycle_outcome(
        &self,
        status_value: String,
        duration_ms_value: i64,
        next_retry_at_value: Option<String>,
    ) -> Result<()> {
        self.writer
            .exec(move |conn| {
                diesel::insert_into(sync_engine_state::table)
                    .values(SyncEngineStateDB {
                        id: 1,
                        lock_version: 0,
                        last_push_at: None,
                        last_pull_at: None,
                        last_error: None,
                        consecutive_failures: 0,
                        next_retry_at: next_retry_at_value.clone(),
                        last_cycle_status: Some(status_value.clone()),
                        last_cycle_duration_ms: Some(duration_ms_value),
                    })
                    .on_conflict(sync_engine_state::id)
                    .do_update()
                    .set((
                        sync_engine_state::last_cycle_status.eq(Some(status_value.clone())),
                        sync_engine_state::last_cycle_duration_ms.eq(Some(duration_ms_value)),
                        sync_engine_state::next_retry_at.eq(next_retry_at_value.clone()),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                if status_value == "ok" {
                    diesel::update(sync_engine_state::table.filter(sync_engine_state::id.eq(1)))
                        .set((
                            sync_engine_state::last_error.eq::<Option<String>>(None),
                            sync_engine_state::consecutive_failures.eq(0),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    let now = Utc::now().to_rfc3339();
                    upsert_device_setting(conn, DEVICE_SYNC_LAST_CHECK_SETTING_KEY, &now)?;
                }
                Ok(())
            })
            .await
    }

    pub async fn validate_snapshot_upload_integrity(&self, tables: Vec<String>) -> Result<()> {
        let pool = Arc::clone(&self.pool);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut conn = get_connection(&pool)?;
            let table_set = canonical_sync_table_set(tables)?;
            let rows = collect_foreign_key_violations_tx(
                &mut conn,
                table_set.iter().map(|table| table.as_str()),
            )?;
            let rows = rows
                .into_iter()
                .filter(|row| !should_ignore_snapshot_upload_fk_violation(row))
                .collect::<Vec<_>>();
            if rows.is_empty() {
                return Ok(());
            }

            Err(snapshot_upload_integrity_error_tx(&mut conn, &rows))
        })
        .await
        .map_err(|e| {
            Error::Database(DatabaseError::Internal(format!(
                "Snapshot upload integrity worker failed: {}",
                e
            )))
        })?
    }

    pub async fn export_snapshot_sqlite_image(&self, tables: Vec<String>) -> Result<Vec<u8>> {
        let (bytes, _) = self
            .export_snapshot_sqlite_image_with_cursor(tables)
            .await?;
        Ok(bytes)
    }

    /// Exports the synced tables AND full LWW metadata + pending broker patches
    /// while reading `sync_cursor` inside the same `IMMEDIATE` transaction so
    /// the snapshot bytes and their cursor anchor can never drift.
    pub async fn export_snapshot_sqlite_image_with_cursor(
        &self,
        tables: Vec<String>,
    ) -> Result<(Vec<u8>, i64)> {
        let (bytes, cursor, _) = self
            .export_snapshot_sqlite_image_with_cursor_and_generation(tables)
            .await?;
        Ok((bytes, cursor))
    }

    /// Exports the synced tables AND full LWW metadata + pending broker patches
    /// while reading both `sync_cursor.cursor` and `sync_cursor.portfolio_generation`
    /// inside the same `IMMEDIATE` transaction so the snapshot bytes, cursor anchor,
    /// and portfolio generation can never drift.
    pub async fn export_snapshot_sqlite_image_with_cursor_and_generation(
        &self,
        tables: Vec<String>,
    ) -> Result<(Vec<u8>, i64, Option<i32>)> {
        let (bytes, cursor, generation, _) = self
            .export_snapshot_sqlite_image_with_anchors(tables)
            .await?;
        Ok((bytes, cursor, generation))
    }

    /// Exports the synced tables AND captures `sync_cursor.cursor`,
    /// `sync_cursor.portfolio_generation`, and the maximum `sync_outbox.rowid`
    /// inside the exact same `IMMEDIATE` transaction so post-export outbox writes
    /// are never lost when completing initial snapshot bootstrap.
    pub async fn export_snapshot_sqlite_image_with_anchors(
        &self,
        tables: Vec<String>,
    ) -> Result<(Vec<u8>, i64, Option<i32>, i64)> {
        let pool = Arc::clone(&self.pool);
        tokio::task::spawn_blocking(move || -> Result<(Vec<u8>, i64, Option<i32>, i64)> {
            #[derive(QueryableByName)]
            struct MaxRowIdResult {
                #[diesel(sql_type = diesel::sql_types::BigInt)]
                max_rowid: i64,
            }

            let mut conn = get_connection(&pool)?;
            let table_set = if tables.is_empty() {
                APP_SYNC_TABLES
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
            } else {
                tables
            };
            for table in &table_set {
                validate_sync_table(table)?;
            }

            let snapshot_path = snapshot_scratch_path(&mut conn, "export")?;
            let escaped_path = escape_sqlite_str(&snapshot_path.to_string_lossy());
            let snapshot_alias = format!("snapshot_export_{}", Uuid::now_v7().simple());
            // `KEY ''` is required, not cosmetic: SQLCipher's default for an
            // attached database is to reuse the main database's key, so once the
            // main database is encrypted this export would silently be encrypted
            // with *this device's* key and uploaded in that form, while the
            // receiving device attaches it expecting plaintext. Snapshots stay
            // plaintext on the wire, which is what device sync's transport-level
            // E2EE already protects.
            let attach_sql = format!(
                "ATTACH DATABASE '{}' AS {} KEY ''",
                escaped_path, snapshot_alias
            );
            diesel::sql_query(attach_sql)
                .execute(&mut conn)
                .map_err(StorageError::from)?;

            let tx_result =
                conn.immediate_transaction::<(i64, Option<i32>, i64), StorageError, _>(|tx| {
                    let (cursor_anchor, generation_anchor) = sync_cursor::table
                        .find(1)
                        .select((sync_cursor::cursor, sync_cursor::portfolio_generation))
                        .first::<(i64, Option<i32>)>(tx)
                        .optional()
                        .map_err(StorageError::from)?
                        .unwrap_or((0, None));
                    let max_outbox_rowid = diesel::sql_query(
                        "SELECT COALESCE(MAX(rowid), 0) AS max_rowid FROM sync_outbox",
                    )
                    .get_result::<MaxRowIdResult>(tx)
                    .map_err(StorageError::from)?
                    .max_rowid;

                    for table in &table_set {
                        let table_ident = quote_identifier(table);
                        let filter = snapshot_copy_filter_for_table(table);
                        let copy_sql = match filter {
                            Some(where_clause) => format!(
                                "CREATE TABLE {snapshot_alias}.{table_ident} AS SELECT * FROM main.{table_ident} WHERE {where_clause}"
                            ),
                            None => format!(
                                "CREATE TABLE {snapshot_alias}.{table_ident} AS SELECT * FROM main.{table_ident}"
                            ),
                        };
                        diesel::sql_query(copy_sql)
                            .execute(tx)
                            .map_err(StorageError::from)?;
                    }
                    // Export LWW conflict metadata (tombstones + clocks) for all
                    // exported tables (full table when exporting all sync tables)
                    // so newly paired / re-bootstrapped devices converge identically.
                    let all_tables = table_set.len() >= APP_SYNC_TABLES.len();
                    let metadata_sql = if all_tables {
                        format!(
                            "CREATE TABLE {snapshot_alias}.sync_entity_metadata AS \
                             SELECT * FROM main.sync_entity_metadata"
                        )
                    } else {
                        let table_lookup: HashSet<&str> =
                            table_set.iter().map(String::as_str).collect();
                        let mut matching_entities: Vec<String> = Vec::new();
                        for entity in [
                            SyncEntity::Account,
                            SyncEntity::Asset,
                            SyncEntity::Quote,
                            SyncEntity::AssetTaxonomyAssignment,
                            SyncEntity::Activity,
                            SyncEntity::BrokerActivityUserPatch,
                            SyncEntity::ActivityImportProfile,
                            SyncEntity::ImportTemplate,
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
                        ] {
                            let table_match = match entity {
                                SyncEntity::BrokerActivityUserPatch => {
                                    table_lookup.contains("activities")
                                }
                                SyncEntity::CustomTaxonomy => table_lookup.contains("taxonomies"),
                                _ => entity_storage_mapping(&entity)
                                    .is_some_and(|(table, _)| table_lookup.contains(table)),
                            };
                            if table_match {
                                matching_entities.push(enum_to_db(&entity)?);
                            }
                        }
                        if matching_entities.is_empty() {
                            format!(
                                "CREATE TABLE {snapshot_alias}.sync_entity_metadata AS \
                                 SELECT * FROM main.sync_entity_metadata WHERE 1 = 0"
                            )
                        } else {
                            let list = sql_string_list(&matching_entities);
                            format!(
                                "CREATE TABLE {snapshot_alias}.sync_entity_metadata AS \
                                 SELECT * FROM main.sync_entity_metadata WHERE entity IN ({list})"
                            )
                        }
                    };
                    diesel::sql_query(metadata_sql)
                        .execute(tx)
                        .map_err(StorageError::from)?;
                    diesel::sql_query(format!(
                        "CREATE TABLE {snapshot_alias}.sync_pending_broker_patches AS \
                         SELECT * FROM main.sync_pending_broker_patches"
                    ))
                    .execute(tx)
                    .map_err(StorageError::from)?;
                    Ok((cursor_anchor, generation_anchor, max_outbox_rowid))
                });
            let detach_sql = format!("DETACH DATABASE {}", snapshot_alias);
            if let Err(err) = diesel::sql_query(detach_sql).execute(&mut conn) {
                log::warn!(
                    "Failed to detach snapshot export database '{}': {}",
                    snapshot_alias,
                    err
                );
            }
            let (cursor_anchor, generation_anchor, max_outbox_rowid) = match tx_result {
                Ok(anchors) => anchors,
                Err(err) => {
                    let _ = std::fs::remove_file(&snapshot_path);
                    return Err(Error::from(err));
                }
            };

            // Remove the snapshot on every exit path, not just the success one.
            let payload = std::fs::read(&snapshot_path);
            let _ = std::fs::remove_file(&snapshot_path);
            let payload = payload.map_err(|e| {
                Error::Database(DatabaseError::Internal(format!(
                    "Failed reading exported snapshot: {}",
                    e
                )))
            })?;
            Ok((payload, cursor_anchor, generation_anchor, max_outbox_rowid))
        })
        .await
        .map_err(|e| {
            Error::Database(DatabaseError::Internal(format!(
                "Snapshot export worker failed: {}",
                e
            )))
        })?
    }

    pub async fn restore_snapshot_tables_from_file(
        &self,
        snapshot_db_path: String,
        tables: Vec<String>,
        cursor_value: i64,
        device_id_value: String,
        key_version_value: Option<i32>,
    ) -> Result<()> {
        self.restore_snapshot_tables_from_file_with_generation(
            snapshot_db_path,
            tables,
            cursor_value,
            device_id_value,
            key_version_value,
            None,
        )
        .await
    }

    pub async fn restore_snapshot_tables_from_file_with_generation(
        &self,
        snapshot_db_path: String,
        tables: Vec<String>,
        cursor_value: i64,
        device_id_value: String,
        key_version_value: Option<i32>,
        portfolio_generation_value: Option<i32>,
    ) -> Result<()> {
        let _ = self
            .restore_snapshot_tables_from_file_guarded(
                snapshot_db_path,
                tables,
                cursor_value,
                device_id_value,
                key_version_value,
                portfolio_generation_value,
                None,
            )
            .await?;
        Ok(())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors restore_snapshot_tables_from_file_with_generation plus optional local revision guard"
    )]
    pub async fn restore_snapshot_tables_from_file_guarded(
        &self,
        snapshot_db_path: String,
        tables: Vec<String>,
        cursor_value: i64,
        device_id_value: String,
        key_version_value: Option<i32>,
        portfolio_generation_value: Option<i32>,
        expected_local_revision: Option<String>,
    ) -> Result<SnapshotRestoreOutcome> {
        let sync_state = self.writer.sync_state();
        self.writer
            .exec_raw(move |conn| {
                let table_set = canonical_sync_table_set(tables)?;
                let table_set_lookup = table_set.iter().cloned().collect::<HashSet<_>>();

                let now = Utc::now().to_rfc3339();
                let escaped_path = escape_sqlite_str(&snapshot_db_path);
                let snapshot_alias = format!("snapshot_{}", Uuid::new_v4().simple());
                // Downloaded snapshots are plaintext (see the export site), so
                // the attachment must say so explicitly rather than inheriting
                // the main database's key. Attach/detach outside the immediate
                // transaction so DETACH always releases the scratch file.
                let attach_sql = format!(
                    "ATTACH DATABASE '{}' AS {} KEY ''",
                    escaped_path, snapshot_alias
                );

                // APP_SYNC_TABLES is parent-first for inserts. Restore clears the
                // selected tables in reverse order, then inserts in canonical order.
                diesel::sql_query(attach_sql)
                    .execute(conn)
                    .map_err(StorageError::from)?;

                let restore_result: Result<SnapshotRestoreOutcome> = conn
                    .immediate_transaction::<SnapshotRestoreOutcome, StorageError, _>(|conn| {
                        let inner = (|| -> Result<SnapshotRestoreOutcome> {
                            if let Some(expected_revision) = expected_local_revision.as_deref() {
                                let current_revision =
                                    Self::compute_local_restore_revision_tx(conn)?;
                                if current_revision != expected_revision {
                                    return Ok(SnapshotRestoreOutcome::LocalDataChanged);
                                }
                            }

                            // Reset local control-plane state. The contribution-limit clocks
                            // carried by schema-5 snapshots are restored with their rows below.
                            diesel::delete(sync_outbox::table)
                                .execute(conn)
                                .map_err(StorageError::from)?;
                    diesel::delete(sync_entity_metadata::table)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    diesel::delete(sync_applied_events::table)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    diesel::delete(sync_pending_broker_patches::table)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    diesel::delete(sync_table_state::table)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    // Remove stale device config rows from previous enrollment cycles so
                    // resolve_payload_key_version never picks an outdated key_version.
                    diesel::delete(
                        sync_device_config::table
                            .filter(sync_device_config::device_id.ne(&device_id_value)),
                    )
                    .execute(conn)
                    .map_err(StorageError::from)?;

                    reset_restore_dependent_read_models(conn, &table_set_lookup)?;

                    struct RestorePlan {
                        table: String,
                        clear_sql: String,
                        copy_sql: String,
                    }

                    let mut restore_plans = Vec::new();
                    for table in &table_set {
                        let target_columns = load_table_columns(conn, "main", table)?;
                        let source_columns = load_table_columns(conn, &snapshot_alias, table)?;
                        if source_columns.is_empty() {
                            // Table is absent from the snapshot (e.g., snapshot was created by
                            // an older client before this table was introduced). Skip it — the
                            // local table retains whatever data it has, which is safer than
                            // clearing it to empty.
                            log::warn!(
                                "Snapshot does not contain table '{}' — skipping restore for this table",
                                table
                            );
                            continue;
                        }
                        let source_column_set =
                            source_columns.into_iter().collect::<HashSet<String>>();
                        let common_columns = target_columns
                            .into_iter()
                            .filter(|column| source_column_set.contains(column))
                            .collect::<Vec<_>>();
                        if common_columns.is_empty() {
                            return Err(Error::Database(DatabaseError::Internal(format!(
                                "Snapshot table '{}' has no compatible columns to restore",
                                table
                            ))));
                        }

                        let table_ident = quote_identifier(table);
                        let alias_ident = quote_identifier(&snapshot_alias);
                        let columns_sql = common_columns
                            .iter()
                            .map(|column| quote_identifier(column))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let copy_sql = match snapshot_copy_filter_for_table(table) {
                            Some(where_clause) => format!(
                                "INSERT INTO {table_ident} ({columns_sql}) SELECT {columns_sql} FROM {alias_ident}.{table_ident} WHERE {where_clause}"
                            ),
                            None => format!(
                                "INSERT INTO {table_ident} ({columns_sql}) SELECT {columns_sql} FROM {alias_ident}.{table_ident}"
                            ),
                        };
                        // For filtered tables, only delete rows matching the filter so
                        // unfiltered rows (e.g. system taxonomies) are preserved.
                        let clear_sql = match snapshot_clear_filter_for_table(table) {
                            Some(where_clause) => {
                                format!("DELETE FROM {table_ident} WHERE {where_clause}")
                            }
                            None => format!("DELETE FROM {table_ident}"),
                        };
                        restore_plans.push(RestorePlan {
                            table: table.clone(),
                            clear_sql,
                            copy_sql,
                        });
                    }

                    for plan in restore_plans.iter().rev() {
                        diesel::sql_query(&plan.clear_sql)
                            .execute(conn)
                            .map_err(|err| restore_sql_error("clear", &plan.table, err))?;
                        if plan.table == "holdings_snapshots" {
                            delete_orphan_snapshot_rows(conn)?;
                        }
                    }

                    for plan in &restore_plans {
                        diesel::sql_query(&plan.copy_sql)
                            .execute(conn)
                            .map_err(|err| restore_sql_error("copy", &plan.table, err))?;
                        if plan.table == "quotes" {
                            normalize_restored_quotes(conn)?;
                        }
                        if plan.table == "activities" {
                            normalize_restored_type_overrides(conn)?;
                        }

                        let state_row = SyncTableStateDB {
                            table_name: plan.table.clone(),
                            enabled: 1,
                            last_snapshot_restore_at: Some(now.clone()),
                            last_incremental_apply_at: None,
                        };
                        diesel::insert_into(sync_table_state::table)
                            .values(&state_row)
                            .on_conflict(sync_table_state::table_name)
                            .do_update()
                            .set((
                                sync_table_state::enabled.eq(1),
                                sync_table_state::last_snapshot_restore_at.eq(Some(now.clone())),
                            ))
                            .execute(conn)
                            .map_err(StorageError::from)?;
                    }
                    if !load_table_columns(conn, &snapshot_alias, "sync_entity_metadata")?
                        .is_empty()
                    {
                        diesel::sql_query(format!(
                            "INSERT OR REPLACE INTO main.sync_entity_metadata \
                             (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq) \
                             SELECT entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq \
                             FROM {snapshot_alias}.sync_entity_metadata"
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    }

                    if !load_table_columns(conn, &snapshot_alias, "sync_pending_broker_patches")?
                        .is_empty()
                    {
                        diesel::sql_query(format!(
                            "INSERT OR REPLACE INTO main.sync_pending_broker_patches \
                             (entity_id, event_id, payload, client_timestamp, seq, op, created_at) \
                             SELECT entity_id, event_id, payload, client_timestamp, seq, op, created_at \
                             FROM {snapshot_alias}.sync_pending_broker_patches"
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    }

                    // Replay any recorded merge redirects after restoring categories so
                    // retargeted sidecars and removed merge sources stay consistent.
                    for taxonomy in wealthfolio_core::taxonomies::TRANSACTION_CATEGORY_TAXONOMY_IDS {
                        crate::spending::category_merge::replay_redirects(conn, taxonomy)?;
                    }
                    for redirect in crate::taxonomies::sync::category_merge_redirects(conn)? {
                        diesel::delete(crate::schema::taxonomy_categories::table
                            .filter(crate::schema::taxonomy_categories::taxonomy_id.eq(&redirect.taxonomy_id))
                            .filter(crate::schema::taxonomy_categories::id.eq(&redirect.source_id)))
                            .execute(conn).map_err(StorageError::from)?;
                    }

                    ensure_no_foreign_key_violations_tx(
                        conn,
                        restore_plans.iter().map(|plan| plan.table.as_str()),
                    )?;

                    diesel::insert_into(sync_cursor::table)
                        .values(SyncCursorDB {
                            id: 1,
                            cursor: cursor_value,
                            updated_at: now.clone(),
                            portfolio_generation: portfolio_generation_value,
                        })
                        .on_conflict(sync_cursor::id)
                        .do_update()
                        .set((
                            sync_cursor::cursor.eq(cursor_value),
                            sync_cursor::updated_at.eq(now.clone()),
                            sync_cursor::portfolio_generation.eq(portfolio_generation_value),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;

                    diesel::insert_into(sync_device_config::table)
                        .values(SyncDeviceConfigDB {
                            device_id: device_id_value.clone(),
                            key_version: key_version_value,
                            trust_state: "trusted".to_string(),
                            last_bootstrap_at: Some(now.clone()),
                            min_snapshot_created_at: None,
                        })
                        .on_conflict(sync_device_config::device_id)
                        .do_update()
                        .set((
                            sync_device_config::key_version.eq(key_version_value),
                            sync_device_config::trust_state.eq("trusted"),
                            sync_device_config::last_bootstrap_at.eq(Some(now.clone())),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;

                    diesel::insert_into(sync_engine_state::table)
                        .values(SyncEngineStateDB {
                            id: 1,
                            lock_version: 0,
                            last_push_at: None,
                            last_pull_at: Some(now.clone()),
                            last_error: None,
                            consecutive_failures: 0,
                            next_retry_at: None,
                            last_cycle_status: Some("ok".to_string()),
                            last_cycle_duration_ms: None,
                        })
                        .on_conflict(sync_engine_state::id)
                        .do_update()
                        .set((
                            sync_engine_state::last_pull_at.eq(Some(now.clone())),
                            sync_engine_state::last_error.eq::<Option<String>>(None),
                            sync_engine_state::consecutive_failures.eq(0),
                            sync_engine_state::next_retry_at.eq::<Option<String>>(None),
                            sync_engine_state::last_cycle_status.eq(Some("ok")),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;

                    diesel::delete(crate::schema::app_settings::table.filter(
                        crate::schema::app_settings::setting_key.eq_any([
                            DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY,
                            DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY,
                        ]),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                    Ok(SnapshotRestoreOutcome::Restored)
                        })();
                        inner.map_err(StorageError::from)
                    })
                    .map_err(Error::from);

                let detach_sql = format!("DETACH DATABASE {}", snapshot_alias);
                if let Err(err) = diesel::sql_query(detach_sql).execute(conn) {
                    log::warn!(
                        "Failed to detach restored snapshot database '{}': {}",
                        snapshot_alias,
                        err
                    );
                }
                if matches!(restore_result, Ok(SnapshotRestoreOutcome::Restored)) {
                    sync_state.broker_activity_patches.clear();
                }
                restore_result
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::connection::SimpleConnection;
    use diesel::dsl::count_star;
    use diesel::Connection;
    use std::collections::BTreeSet;
    use tempfile::tempdir;

    use crate::activities::ActivityRepository;
    use crate::db::{
        create_pool, get_connection, init, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::goals::GoalRepository;
    use crate::schema::{
        accounts, activities, app_settings, assets, entity_images, goals, goals_allocation,
        import_account_templates, import_templates, platforms, spending_preset_rule_deletions,
        sync_applied_events, sync_device_config, sync_entity_metadata, sync_outbox, taxonomies,
        taxonomy_categories,
    };
    use crate::sync::broker_activity_patch::{
        broker_activity_identity, broker_activity_user_patch_entity_id,
    };
    use wealthfolio_core::accounts::account_types;
    use wealthfolio_core::activities::{ActivityRepositoryTrait, ActivityUpsert};
    use wealthfolio_core::goals::{GoalRepositoryTrait, GoalSummaryUpdate};

    #[test]
    fn synced_snapshot_payload_accepts_only_user_sources_and_canonical_dates() {
        let fields = |source: &str, date: &str| {
            vec![
                ("source".to_string(), serde_json::json!(source)),
                ("snapshot_date".to_string(), serde_json::json!(date)),
            ]
        };

        assert!(synced_snapshot_payload_is_safe(&fields(
            "MANUAL_ENTRY",
            "2026-08-05"
        )));
        assert!(synced_snapshot_payload_is_safe(&fields(
            "CSV_IMPORT",
            "2026-08-05"
        )));
        assert!(!synced_snapshot_payload_is_safe(&fields(
            "SYNTHETIC",
            "2026-08-05"
        )));
        assert!(!synced_snapshot_payload_is_safe(&fields(
            "BROKER_IMPORTED",
            "2026-08-05"
        )));
        assert!(!synced_snapshot_payload_is_safe(&fields(
            "CSV_IMPORT",
            "not-a-date"
        )));
    }

    fn setup_db() -> (
        Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        WriteHandle,
        TestDir,
    ) {
        // Ensure connect is "configured" so outbox writes work in tests
        std::env::set_var("CONNECT_API_URL", "http://test.local");

        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let writer = spawn_writer(pool.as_ref().clone()).expect("spawn writer");
        (pool, writer, dir)
    }

    #[tokio::test]
    async fn category_snapshot_restore_preserves_builtin_renames_moves_deletions_and_empty_lists() {
        #[derive(diesel::QueryableByName)]
        struct CatRow {
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
            parent_id: Option<String>,
            #[diesel(sql_type = diesel::sql_types::Text)]
            name: String,
        }
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (sender_pool, sender_writer, _sender_dir) = setup_db();
        let sender_repo = AppSyncRepository::new(sender_pool.clone(), sender_writer);

        {
            let mut conn = get_connection(&sender_pool).expect("sender conn");
            // Create a new custom parent AFTER migrations (higher rowid than seeded cat_food),
            // rename & reparent a built-in child under it, delete another built-in, and
            // intentionally empty savings_categories.
            conn.batch_execute(
                "INSERT INTO taxonomy_categories
                 (id, taxonomy_id, parent_id, name, key, color, description, sort_order, created_at, updated_at, icon)
                 VALUES
                 ('custom-parent-later', 'spending_categories', NULL, 'Living Essentials', 'living_essentials',
                  '#112233', NULL, 1, '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z', NULL);
                 UPDATE taxonomy_categories
                 SET name = 'Dining & Groceries', parent_id = 'custom-parent-later', updated_at = '2026-03-01T00:01:00Z'
                 WHERE taxonomy_id = 'spending_categories' AND id = 'cat_food';
                 DELETE FROM taxonomy_categories
                 WHERE taxonomy_id = 'income_sources' AND id = 'cat_income_gifts';
                 DELETE FROM taxonomy_categories
                 WHERE taxonomy_id = 'savings_categories';",
            )
            .expect("mutate sender categories");
        }

        let payload = sender_repo
            .export_snapshot_sqlite_image(vec![
                "budget_groups".to_string(),
                "taxonomy_categories".to_string(),
                "budget_group_assignments".to_string(),
            ])
            .await
            .expect("export category snapshot");
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("categories-snapshot.db");
        std::fs::write(&path, payload).expect("write snapshot");

        let (recv_pool, recv_writer, _recv_dir) = setup_db();
        let recv_repo = AppSyncRepository::new(recv_pool.clone(), recv_writer);

        // Restore twice to prove idempotency and self-referential FK safety when child rowid < parent rowid.
        for seq in [100_i64, 101_i64] {
            recv_repo
                .restore_snapshot_tables_from_file(
                    path.to_string_lossy().to_string(),
                    vec![
                        "budget_groups".to_string(),
                        "taxonomy_categories".to_string(),
                        "budget_group_assignments".to_string(),
                    ],
                    seq,
                    "device-cat-restore".to_string(),
                    Some(1),
                )
                .await
                .expect("restore category snapshot");
        }

        let mut recv_conn = get_connection(&recv_pool).expect("recv conn");
        let food: CatRow = diesel::sql_query(
            "SELECT parent_id, name FROM taxonomy_categories
             WHERE taxonomy_id = 'spending_categories' AND id = 'cat_food'",
        )
        .get_result(&mut recv_conn)
        .expect("cat_food restored");
        assert_eq!(food.name, "Dining & Groceries");
        assert_eq!(food.parent_id.as_deref(), Some("custom-parent-later"));

        let deleted_income: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM taxonomy_categories
             WHERE taxonomy_id = 'income_sources' AND id = 'cat_income_gifts'",
        )
        .get_result(&mut recv_conn)
        .expect("count deleted income");
        assert_eq!(deleted_income.c, 0);

        let savings_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM taxonomy_categories
             WHERE taxonomy_id = 'savings_categories'",
        )
        .get_result(&mut recv_conn)
        .expect("count savings categories");
        assert_eq!(
            savings_count.c, 0,
            "intentionally empty list must stay empty"
        );

        // Unrelated system reference taxonomies (e.g. GICS / asset classes) remain intact.
        let reference_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM taxonomy_categories
             WHERE taxonomy_id NOT IN ('spending_categories', 'income_sources', 'savings_categories', 'custom_groups')",
        )
        .get_result(&mut recv_conn)
        .expect("count reference taxonomy categories");
        assert!(reference_count.c > 0);
    }

    #[tokio::test]
    async fn contribution_limit_events_support_legacy_and_v2_settings_clients() {
        use crate::limits::ContributionLimitRepository;
        use wealthfolio_core::limits::{ContributionLimitRepositoryTrait, NewContributionLimit};

        let (pool, writer, _dir) = setup_db();
        let limits = ContributionLimitRepository::new(pool.clone(), writer.clone());
        let sync = AppSyncRepository::new(pool, writer);
        let (target_pool, target_writer, _target_dir) = setup_db();
        let target_limits =
            ContributionLimitRepository::new(target_pool.clone(), target_writer.clone());
        let target = AppSyncRepository::new(target_pool, target_writer);
        let mut legacy = SqliteConnection::establish(":memory:").unwrap();
        legacy
            .batch_execute(
                "CREATE TABLE old_contribution_limits (
            id TEXT PRIMARY KEY NOT NULL, group_name TEXT NOT NULL,
            contribution_year INTEGER NOT NULL, limit_amount DOUBLE NOT NULL,
            account_ids TEXT, created_at TIMESTAMP NOT NULL,
            updated_at TIMESTAMP NOT NULL, start_date TIMESTAMP, end_date TIMESTAMP
        );",
            )
            .unwrap();

        for is_recurring in [false, true] {
            let input = NewContributionLimit {
                id: None,
                group_name: "TFSA".into(),
                contribution_year: 2026,
                limit_amount: 7000.0,
                account_ids: None,
                start_date: None,
                end_date: None,
                is_recurring,
            };
            let limit = limits
                .create_contribution_limit(input.clone())
                .await
                .unwrap();
            limits
                .update_contribution_limit(
                    &limit.id,
                    NewContributionLimit {
                        limit_amount: 8000.0,
                        is_recurring: !is_recurring,
                        ..input
                    },
                )
                .await
                .unwrap();
            limits
                .set_activity_excluded(&limit.id, "activity-1", true)
                .await
                .unwrap();
        }

        let events = sync.list_pending_outbox(100).unwrap();
        assert_eq!(
            events.len(),
            12,
            "create, edit, and exclusion writes emit both compatible and versioned rows"
        );
        for (index, event) in events.iter().enumerate() {
            let payload: serde_json::Value = serde_json::from_str(&event.payload).unwrap();
            if event.entity == SyncEntity::ContributionLimit {
                assert!(payload.get("is_recurring").is_none());
                assert!(payload.get("excluded_activity_ids").is_none());
                // The legacy schema can apply the complete ordinary limit change.
                upsert_json_row(
                    &mut legacy,
                    "old_contribution_limits",
                    &["id"],
                    payload.as_object().unwrap(),
                )
                .unwrap();
            } else {
                assert_eq!(event.entity, SyncEntity::ContributionLimitV2);
                assert!(payload["is_recurring"].is_boolean());
                assert!(payload.get("excluded_activity_ids").is_some());
            }
            assert!(target
                .apply_remote_event_lww(
                    event.entity,
                    event.entity_id.clone(),
                    event.op,
                    event.event_id.clone(),
                    event.client_timestamp.clone(),
                    index as i64 + 1,
                    payload
                )
                .await
                .unwrap());
            if event.entity == SyncEntity::ContributionLimitV2 {
                let saved = target_limits
                    .get_contribution_limit(&event.entity_id)
                    .unwrap();
                let expected: serde_json::Value = serde_json::from_str(&event.payload).unwrap();
                assert_eq!(
                    saved.is_recurring,
                    expected["is_recurring"].as_bool().unwrap()
                );
                assert_eq!(
                    saved.limit_amount,
                    expected["limit_amount"].as_f64().unwrap()
                );
                let expected_ids: HashSet<String> = expected["excluded_activity_ids"]
                    .as_str()
                    .map(|ids| serde_json::from_str(ids).unwrap())
                    .unwrap_or_default();
                assert_eq!(
                    target_limits
                        .get_excluded_activity_ids(&event.entity_id)
                        .unwrap(),
                    expected_ids
                );
                assert_eq!(
                    target
                        .get_entity_metadata(event.entity, &event.entity_id)
                        .unwrap()
                        .unwrap()
                        .entity,
                    SyncEntity::ContributionLimitV2
                );
            }
        }
        #[derive(QueryableByName)]
        struct LegacyRow {
            #[diesel(sql_type = diesel::sql_types::Double)]
            limit_amount: f64,
        }
        let rows = diesel::sql_query("SELECT limit_amount FROM old_contribution_limits")
            .load::<LegacyRow>(&mut legacy)
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.limit_amount == 8000.0));
        assert!(
            target.list_pending_outbox(100).unwrap().is_empty(),
            "replay does not echo writes"
        );
    }

    #[tokio::test]
    async fn contribution_limit_v2_rejects_invalid_exclusions_without_partial_writes() {
        use crate::limits::ContributionLimitRepository;
        use wealthfolio_core::limits::ContributionLimitRepositoryTrait;
        let (pool, writer, _dir) = setup_db();
        let limits = ContributionLimitRepository::new(pool.clone(), writer.clone());
        let repo = AppSyncRepository::new(pool, writer);
        for (index, excluded) in [
            serde_json::json!("not-json"),
            serde_json::json!("{}"),
            serde_json::json!("[17]"),
            serde_json::json!(["rollover"]),
            serde_json::json!(false),
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("invalid-limit-{index}");
            let payload = serde_json::json!({
                "id": id, "group_name": "TFSA", "contribution_year": 2026,
                "limit_amount": 7000, "is_recurring": true, "excluded_activity_ids": excluded,
                "created_at": "2026-01-01T00:00:00", "updated_at": "2026-01-01T00:00:00"
            });
            assert!(repo
                .apply_remote_event_lww(
                    SyncEntity::ContributionLimitV2,
                    id.clone(),
                    SyncOperation::Create,
                    format!("invalid-event-{index}"),
                    "2026-01-01T00:00:00Z".into(),
                    index as i64 + 1,
                    payload,
                )
                .await
                .is_err());
            assert!(limits.get_contribution_limit(&id).is_err());
            assert!(repo
                .get_entity_metadata(SyncEntity::ContributionLimitV2, &id)
                .unwrap()
                .is_none());
        }
        assert!(repo.list_pending_outbox(100).unwrap().is_empty());
    }

    #[tokio::test]
    async fn contribution_limit_wire_versions_share_conflict_and_delete_precedence() {
        use crate::limits::ContributionLimitRepository;
        use wealthfolio_core::limits::ContributionLimitRepositoryTrait;
        let (pool, writer, _dir) = setup_db();
        let limits = ContributionLimitRepository::new(pool.clone(), writer.clone());
        let repo = AppSyncRepository::new(pool, writer);
        let id = "recurring-limit";
        let recurring = serde_json::json!({
            "id": id, "group_name": "TFSA", "contribution_year": 2026,
            "limit_amount": 7000, "is_recurring": true, "excluded_activity_ids": null,
            "created_at": "2026-01-01T00:00:00", "updated_at": "2026-01-01T00:00:00"
        });
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::ContributionLimitV2,
                id.into(),
                SyncOperation::Create,
                "v2-create".into(),
                "2026-01-01T00:00:00Z".into(),
                1,
                recurring.clone()
            )
            .await
            .unwrap());
        // An older client can edit a limit without erasing the recurrence it cannot read.
        let mut legacy = recurring.clone();
        legacy.as_object_mut().unwrap().remove("is_recurring");
        legacy
            .as_object_mut()
            .unwrap()
            .remove("excluded_activity_ids");
        legacy["limit_amount"] = serde_json::json!(9000);
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::ContributionLimit,
                id.into(),
                SyncOperation::Update,
                "legacy-update".into(),
                "2027-01-01T00:00:00Z".into(),
                2,
                legacy
            )
            .await
            .unwrap());
        let saved = limits.get_contribution_limit(id).unwrap();
        assert!(saved.is_recurring);
        assert_eq!(saved.limit_amount, 9000.0);
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::ContributionLimitV2,
                id.into(),
                SyncOperation::Update,
                "stale-v2".into(),
                "2026-06-01T00:00:00Z".into(),
                3,
                recurring.clone()
            )
            .await
            .unwrap());
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::ContributionLimit,
                id.into(),
                SyncOperation::Delete,
                "legacy-delete".into(),
                "2028-01-01T00:00:00Z".into(),
                4,
                serde_json::json!({"id": id})
            )
            .await
            .unwrap());
        assert!(!repo
            .apply_remote_event_lww(
                SyncEntity::ContributionLimitV2,
                id.into(),
                SyncOperation::Update,
                "late-v2".into(),
                "2029-01-01T00:00:00Z".into(),
                5,
                recurring
            )
            .await
            .unwrap());
        assert!(limits.get_contribution_limit(id).is_err());
    }

    #[tokio::test]
    async fn contribution_limit_v2_settings_converge_and_survive_snapshot_restore() {
        use crate::limits::ContributionLimitRepository;
        use wealthfolio_core::limits::ContributionLimitRepositoryTrait;

        for recurrence_first in [false, true] {
            let (pool, writer, _dir) = setup_db();
            let limits = ContributionLimitRepository::new(pool.clone(), writer.clone());
            let repo = AppSyncRepository::new(pool, writer);
            let id = "convergent-limit";
            let recurrence = serde_json::json!({
                "id": id, "group_name": "TFSA", "contribution_year": 2026,
                "limit_amount": 7000, "is_recurring": true, "excluded_activity_ids": "[\"rollover\"]",
                "created_at": "2026-01-01T00:00:00", "updated_at": "2026-01-01T00:00:00"
            });
            let mut legacy = recurrence.clone();
            legacy.as_object_mut().unwrap().remove("is_recurring");
            legacy
                .as_object_mut()
                .unwrap()
                .remove("excluded_activity_ids");
            legacy["limit_amount"] = serde_json::json!(9000);
            let mut events = vec![
                (
                    SyncEntity::ContributionLimitV2,
                    "recurrence",
                    "2026-01-01T00:00:01Z",
                    recurrence.clone(),
                ),
                (
                    SyncEntity::ContributionLimit,
                    "legacy",
                    "2026-01-01T00:00:02Z",
                    legacy,
                ),
            ];
            if !recurrence_first {
                events.reverse();
            }
            for (index, (entity, event, timestamp, payload)) in events.into_iter().enumerate() {
                assert!(repo
                    .apply_remote_event_lww(
                        entity,
                        id.into(),
                        SyncOperation::Update,
                        event.into(),
                        timestamp.into(),
                        index as i64 + 1,
                        payload
                    )
                    .await
                    .unwrap());
            }
            let saved = limits.get_contribution_limit(id).unwrap();
            assert!(saved.is_recurring, "recurrence_first={recurrence_first}");
            assert_eq!(saved.limit_amount, 9000.0);
            assert!(limits
                .get_excluded_activity_ids(id)
                .unwrap()
                .contains("rollover"));

            // Unrelated control metadata stays device-local at this boundary.
            repo.upsert_entity_metadata(SyncEntityMetadata {
                entity: SyncEntity::Goal,
                entity_id: "other-entity".into(),
                last_event_id: "other-event".into(),
                last_client_timestamp: "2026-01-01T00:00:00Z".into(),
                last_op: SyncOperation::Update,
                last_seq: 1,
            })
            .await
            .unwrap();
            let snapshot = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(
                snapshot.path(),
                repo.export_snapshot_sqlite_image(vec!["contribution_limits".into()])
                    .await
                    .unwrap(),
            )
            .unwrap();
            repo.restore_snapshot_tables_from_file(
                snapshot.path().to_str().unwrap().into(),
                vec!["contribution_limits".into()],
                100,
                "snapshot-device".into(),
                Some(1),
            )
            .await
            .unwrap();
            assert!(repo
                .get_entity_metadata(SyncEntity::Goal, "other-entity")
                .unwrap()
                .is_none());
            assert_eq!(
                repo.get_entity_metadata(SyncEntity::ContributionLimitV2, id)
                    .unwrap()
                    .unwrap()
                    .last_event_id,
                "recurrence"
            );

            assert!(limits
                .get_excluded_activity_ids(id)
                .unwrap()
                .contains("rollover"));

            let mut disabled = recurrence.clone();
            disabled["is_recurring"] = serde_json::json!(false);
            disabled["excluded_activity_ids"] = serde_json::json!("[]");
            assert!(!repo
                .apply_remote_event_lww(
                    SyncEntity::ContributionLimitV2,
                    id.into(),
                    SyncOperation::Update,
                    "older-recurrence".into(),
                    "2026-01-01T00:00:00Z".into(),
                    101,
                    disabled.clone()
                )
                .await
                .unwrap());
            assert!(limits.get_contribution_limit(id).unwrap().is_recurring);
            assert!(limits
                .get_excluded_activity_ids(id)
                .unwrap()
                .contains("rollover"));
            // This flag edit is newer than the flag clock, but older than the amount edit.
            assert!(repo
                .apply_remote_event_lww(
                    SyncEntity::ContributionLimitV2,
                    id.into(),
                    SyncOperation::Update,
                    "newer-recurrence".into(),
                    "2026-01-01T00:00:01.500Z".into(),
                    102,
                    disabled
                )
                .await
                .unwrap());
            let saved = limits.get_contribution_limit(id).unwrap();
            assert!(!saved.is_recurring);
            assert!(limits.get_excluded_activity_ids(id).unwrap().is_empty());
            assert_eq!(saved.limit_amount, 9000.0);

            assert!(repo
                .apply_remote_event_lww(
                    SyncEntity::ContributionLimit,
                    id.into(),
                    SyncOperation::Delete,
                    "delete-limit".into(),
                    "2026-01-01T00:00:03Z".into(),
                    103,
                    serde_json::json!({"id": id})
                )
                .await
                .unwrap());
            let deleted_snapshot = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(
                deleted_snapshot.path(),
                repo.export_snapshot_sqlite_image(vec!["contribution_limits".into()])
                    .await
                    .unwrap(),
            )
            .unwrap();
            repo.restore_snapshot_tables_from_file(
                deleted_snapshot.path().to_str().unwrap().into(),
                vec!["contribution_limits".into()],
                103,
                "snapshot-device".into(),
                Some(1),
            )
            .await
            .unwrap();
            assert!(!repo
                .apply_remote_event_lww(
                    SyncEntity::ContributionLimitV2,
                    id.into(),
                    SyncOperation::Update,
                    "late-recurrence".into(),
                    "2026-01-01T00:00:04Z".into(),
                    104,
                    recurrence
                )
                .await
                .unwrap());
            assert!(limits.get_contribution_limit(id).is_err());
        }
    }

    #[tokio::test]
    async fn local_sync_summary_counts_spending_preset_rule_deletions() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");

        diesel::insert_into(spending_preset_rule_deletions::table)
            .values((
                spending_preset_rule_deletions::preset_id.eq("preset-ca"),
                spending_preset_rule_deletions::preset_rule_key.eq("rule-groceries"),
                spending_preset_rule_deletions::rule_id.eq("rule-1"),
                spending_preset_rule_deletions::deleted_at.eq("2026-01-01T00:00:00Z"),
            ))
            .execute(&mut conn)
            .expect("insert preset deletion");
        drop(conn);

        let repo = AppSyncRepository::new(pool, writer);
        let summary = repo.get_local_sync_data_summary().expect("summary");
        let row = summary
            .non_empty_tables
            .iter()
            .find(|row| row.table == "spending_preset_rule_deletions")
            .expect("preset deletion table should be included in sync summary");

        assert_eq!(row.rows, 1);
    }

    #[test]
    fn last_op_migration_marks_missing_entities_as_tombstones() {
        let mut conn = SqliteConnection::establish(":memory:").expect("memory db");
        conn.batch_execute(
            "
            CREATE TABLE sync_entity_metadata (
                entity TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                last_event_id TEXT NOT NULL,
                last_client_timestamp TEXT NOT NULL,
                last_seq BIGINT NOT NULL DEFAULT 0,
                PRIMARY KEY (entity, entity_id)
            );
            CREATE TABLE sync_outbox (
                event_id TEXT PRIMARY KEY NOT NULL,
                entity TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                op TEXT NOT NULL,
                client_timestamp TEXT NOT NULL
            );
            CREATE TABLE accounts (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE assets (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE quotes (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE asset_taxonomy_assignments (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE activities (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE import_account_templates (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE import_templates (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE goals (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE goal_plans (goal_id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE goals_allocation (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE ai_threads (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE ai_messages (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE ai_thread_tags (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE contribution_limits (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE platforms (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE holdings_snapshots (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE market_data_custom_providers (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE taxonomies (id TEXT PRIMARY KEY NOT NULL);
            CREATE TABLE import_runs (id TEXT PRIMARY KEY NOT NULL);

            INSERT INTO accounts (id) VALUES ('existing-account');
            INSERT INTO assets (id) VALUES ('existing-asset');

            INSERT INTO sync_entity_metadata
                (entity, entity_id, last_event_id, last_client_timestamp, last_seq)
            VALUES
                ('goal', 'deleted-goal', 'evt-remote-delete', '2026-02-12T00:00:10Z', 44),
                ('account', 'existing-account', 'evt-remote-update', '2026-02-12T00:00:10Z', 55),
                ('asset', 'existing-asset', 'evt-remote-old', '2026-02-12T00:00:10Z', 77);

            INSERT INTO sync_outbox
                (event_id, entity, entity_id, op, client_timestamp)
            VALUES
                ('evt-local-newer', 'asset', 'existing-asset', 'update', '2026-02-12T00:00:11Z');
            ",
        )
        .expect("create pre-migration schema");

        conn.batch_execute(include_str!(
            "../../../migrations/2026-04-29-000001_sync_entity_metadata_last_op/up.sql"
        ))
        .expect("run last_op migration");

        let deleted_goal = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq("goal"))
            .filter(sync_entity_metadata::entity_id.eq("deleted-goal"))
            .first::<SyncEntityMetadataDB>(&mut conn)
            .expect("deleted goal metadata");
        assert_eq!(deleted_goal.last_op, "delete");
        assert_eq!(deleted_goal.last_seq, 44);

        let existing_account = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq("account"))
            .filter(sync_entity_metadata::entity_id.eq("existing-account"))
            .first::<SyncEntityMetadataDB>(&mut conn)
            .expect("existing account metadata");
        assert_eq!(existing_account.last_op, "update");
        assert_eq!(existing_account.last_seq, 55);

        let existing_asset = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq("asset"))
            .filter(sync_entity_metadata::entity_id.eq("existing-asset"))
            .first::<SyncEntityMetadataDB>(&mut conn)
            .expect("existing asset metadata");
        assert_eq!(existing_asset.last_event_id, "evt-local-newer");
        assert_eq!(existing_asset.last_op, "update");
        assert_eq!(existing_asset.last_seq, 77);
    }

    fn insert_account_for_test(conn: &mut SqliteConnection, account_id: &str) -> Result<()> {
        let sql = format!(
            "INSERT INTO accounts (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) VALUES ('{}', 'Sync Test', 'cash', NULL, 'USD', 1, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, NULL, NULL, 0, 'portfolio')",
            escape_sqlite_str(account_id)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_asset_kind_for_test(
        conn: &mut SqliteConnection,
        asset_id: &str,
        kind: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO assets (id, kind, name, display_code, notes, metadata, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, instrument_exchange_mic, provider_config, created_at, updated_at) VALUES ('{}', '{}', 'Sync Test Asset', '{}', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            escape_sqlite_str(asset_id),
            escape_sqlite_str(kind),
            escape_sqlite_str(asset_id)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    #[tokio::test]
    async fn broker_activity_user_patch_updates_only_overlay_fields() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");

        diesel::sql_query(
            "INSERT INTO accounts \
             (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
              platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('broker-local-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                     'provider-account-1', 0, 'portfolio')",
        )
        .execute(&mut conn)
        .expect("insert broker account");

        diesel::sql_query(
            "INSERT INTO import_runs \
             (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
              review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, \
              created_at, updated_at) \
             VALUES ('local-import-run', 'broker-local-account', 'SNAPTRADE', 'SYNC', \
                     'INCREMENTAL', 'COMPLETED', '2026-01-01T00:00:00Z', \
                     '2026-01-01T00:00:01Z', 'NEVER', '2026-01-01T00:00:01Z', \
                     NULL, NULL, NULL, NULL, NULL, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
        )
        .execute(&mut conn)
        .expect("insert broker import run");

        diesel::sql_query(
            "INSERT INTO activities \
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
              status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
              fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
              idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('broker-local-activity', 'broker-local-account', NULL, 'BUY', NULL, NULL, NULL, \
                     'POSTED', '2026-01-01T00:00:00Z', NULL, '10', '5', '50', '1', 'USD', \
                     NULL, 'Broker note', '{\"broker\":\"keep\"}', 'snaptrade', 'broker-record-1', \
                     'local-group-id', 'local-idempotency-key', 'local-import-run', 0, 1, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut conn)
        .expect("insert broker activity");

        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-account-1"),
            Some("broker-record-1"),
        )
        .expect("broker identity");
        let entity_id = broker_activity_user_patch_entity_id(&identity);

        let applied = apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            entity_id,
            SyncOperation::Update,
            "broker-patch-event-1".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            1,
            serde_json::json!({
                "sourceSystem": "SNAPTRADE",
                "providerAccountId": "provider-account-1",
                "sourceRecordId": "broker-record-1",
                "overlay": {
                    "notes": "Synced user note",
                    "activityTypeOverride": "SELL",
                    "subtype": "DRIP",
                    "needsReview": false
                }
            }),
        )
        .expect("apply broker activity user patch");

        assert!(applied);

        // A patch from an app older than the field keeps the description, as
        // does an explicit null; a newer one replaces it, and "" clears it.
        let description = |conn: &mut SqliteConnection| {
            activities::table
                .find("broker-local-activity")
                .select(activities::description)
                .first::<Option<String>>(conn)
                .expect("description")
        };
        for (patch, expected) in [
            (
                Some(serde_json::json!("CARD TESCO 3021")),
                "CARD TESCO 3021",
            ),
            (None, "CARD TESCO 3021"),
            (Some(serde_json::Value::Null), "CARD TESCO 3021"),
            (Some(serde_json::json!("")), ""),
        ] {
            let mut payload = serde_json::json!({
                "sourceSystem": "SNAPTRADE",
                "providerAccountId": "provider-account-1",
                "sourceRecordId": "broker-record-1",
                "overlay": {
                    "notes": "Synced user note",
                    "activityTypeOverride": "SELL",
                    "subtype": "DRIP",
                    "needsReview": false
                }
            });
            if let Some(patch) = patch {
                payload["overlay"]["description"] = patch;
            }
            apply_broker_activity_user_patch_tx(
                &mut conn,
                &writer.sync_state().broker_activity_patches,
                &broker_activity_user_patch_entity_id(&identity),
                "broker-patch-description",
                &payload,
                "2026-02-01T00:00:00Z",
                1,
                SyncOperation::Update,
            )
            .expect("apply description patch");
            assert_eq!(description(&mut conn).as_deref(), Some(expected));
        }

        let row = activities::table
            .find("broker-local-activity")
            .select((
                activities::activity_type,
                activities::activity_type_override,
                activities::subtype,
                activities::notes,
                activities::needs_review,
                activities::is_user_modified,
                activities::amount,
                activities::source_group_id,
                activities::import_run_id,
                activities::updated_at,
            ))
            .first::<(
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                i32,
                i32,
                Option<String>,
                Option<String>,
                Option<String>,
                String,
            )>(&mut conn)
            .expect("broker activity row");

        assert_eq!(row.0, "BUY");
        assert_eq!(row.1.as_deref(), Some("SELL"));
        assert_eq!(row.2.as_deref(), Some("DRIP"));
        assert_eq!(row.3.as_deref(), Some("Synced user note"));
        assert_eq!(row.4, 0);
        assert_eq!(row.5, 1);
        assert_eq!(row.6.as_deref(), Some("50"));
        assert_eq!(row.7.as_deref(), Some("local-group-id"));
        assert_eq!(row.8.as_deref(), Some("local-import-run"));
        assert_eq!(row.9, "2026-02-01T00:00:00Z");
    }

    /// Patches that wait for their broker row end as they would with the row
    /// present: a newer one without a description, or with a null one, keeps
    /// the edit or clear before it.
    #[tokio::test]
    async fn deferred_broker_patches_keep_a_description_a_newer_one_omits() {
        for (description, newer) in [
            ("Edited", None),
            ("", None),
            ("Edited", Some(serde_json::Value::Null)),
            ("", Some(serde_json::Value::Null)),
        ] {
            let (pool, writer, _dir) = setup_db();
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-deferred").expect("insert account");
            diesel::sql_query(
                "UPDATE accounts SET provider = 'SNAPTRADE', \
                 provider_account_id = 'provider-account-1' WHERE id = 'acc-deferred'",
            )
            .execute(&mut conn)
            .expect("set provider account");
            let identity = broker_activity_identity(
                Some("SNAPTRADE"),
                Some("provider-account-1"),
                Some("deferred-record"),
            )
            .expect("broker identity");
            let patches = &writer.sync_state().broker_activity_patches;
            for (seq, notes, description) in [
                (1, "First", Some(serde_json::json!(description))),
                (2, "Second", newer.clone()),
            ] {
                let mut payload = serde_json::json!({
                    "sourceSystem": "SNAPTRADE",
                    "providerAccountId": "provider-account-1",
                    "sourceRecordId": "deferred-record",
                    "overlay": { "notes": notes }
                });
                if let Some(description) = description {
                    payload["overlay"]["description"] = description;
                }
                let applied = apply_remote_event_lww_tx(
                    &mut conn,
                    patches,
                    SyncEntity::BrokerActivityUserPatch,
                    broker_activity_user_patch_entity_id(&identity),
                    SyncOperation::Update,
                    format!("deferred-{seq}"),
                    format!("2026-02-0{seq}T00:00:00Z"),
                    seq,
                    payload,
                )
                .expect("defer patch");
                assert!(!applied);
            }

            insert_activity_for_snapshot_filter_test(
                &mut conn,
                "deferred-row",
                "acc-deferred",
                "SNAPTRADE",
                None,
                Some("deferred-record"),
                0,
            )
            .expect("insert broker row");
            diesel::update(activities::table.find("deferred-row"))
                .set(activities::description.eq("Broker text"))
                .execute(&mut conn)
                .expect("describe broker row");
            crate::sync::broker_activity_patch::apply_pending_broker_activity_user_patches_tx(
                &mut conn, patches,
            )
            .expect("apply deferred patches");

            let stored = activities::table
                .find("deferred-row")
                .select((activities::notes, activities::description))
                .first::<(Option<String>, Option<String>)>(&mut conn)
                .expect("broker row");
            assert_eq!(
                stored,
                (Some("Second".to_string()), Some(description.to_string()))
            );
        }
    }

    #[tokio::test]
    async fn broker_activity_user_patch_missing_target_defers_until_broker_import() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");

        diesel::sql_query(
            "INSERT INTO accounts \
             (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
              platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('broker-local-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                     'provider-account-1', 0, 'portfolio')",
        )
        .execute(&mut conn)
        .expect("insert broker account");

        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-account-1"),
            Some("broker-record-missing-first"),
        )
        .expect("broker identity");
        let entity_id = broker_activity_user_patch_entity_id(&identity);
        let entity_db = enum_to_db(&SyncEntity::BrokerActivityUserPatch).expect("entity db");

        let applied = apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            entity_id.clone(),
            SyncOperation::Update,
            "broker-patch-event-missing-first".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            9,
            serde_json::json!({
                "sourceSystem": "SNAPTRADE",
                "providerAccountId": "provider-account-1",
                "sourceRecordId": "broker-record-missing-first",
                "overlay": {
                    "notes": "Synced pending note",
                    "activityTypeOverride": "SELL",
                    "subtype": "DRIP",
                    "needsReview": false
                }
            }),
        )
        .expect("defer missing broker activity patch");

        assert!(!applied);
        let metadata_count: i64 = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq(&entity_db))
            .filter(sync_entity_metadata::entity_id.eq(&entity_id))
            .count()
            .get_result(&mut conn)
            .expect("metadata count");
        assert_eq!(metadata_count, 0);
        let applied_event_count: i64 = sync_applied_events::table
            .filter(sync_applied_events::event_id.eq("broker-patch-event-missing-first"))
            .count()
            .get_result(&mut conn)
            .expect("applied event count");
        assert_eq!(applied_event_count, 0);
        drop(conn);

        let activity_repo = ActivityRepository::new(pool.clone(), writer);
        activity_repo
            .bulk_upsert(vec![ActivityUpsert {
                id: "broker-local-activity-imported-later".to_string(),
                account_id: "broker-local-account".to_string(),
                asset_id: None,
                activity_type: "BUY".to_string(),
                subtype: None,
                activity_date: "2026-01-01T00:00:00Z".to_string(),
                quantity: Some(Decimal::new(10, 0)),
                unit_price: Some(Decimal::new(5, 0)),
                currency: "USD".to_string(),
                fee: Some(Decimal::new(1, 0)),
                tax: None,
                amount: Some(Decimal::new(50, 0)),
                status: None,
                notes: Some("Broker note".to_string()),
                fx_rate: None,
                metadata: Some("{\"broker\":\"keep\"}".to_string()),
                needs_review: Some(true),
                source_system: Some("SNAPTRADE".to_string()),
                source_record_id: Some("broker-record-missing-first".to_string()),
                source_group_id: Some("broker-group".to_string()),
                idempotency_key: Some("broker-idempotency-missing-first".to_string()),
                import_run_id: None,
            }])
            .await
            .expect("import broker activity");

        let mut conn = get_connection(&pool).expect("conn");
        let row = activities::table
            .find("broker-local-activity-imported-later")
            .select((
                activities::activity_type,
                activities::activity_type_override,
                activities::subtype,
                activities::notes,
                activities::needs_review,
                activities::is_user_modified,
                activities::amount,
                activities::source_group_id,
            ))
            .first::<(
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                i32,
                i32,
                Option<String>,
                Option<String>,
            )>(&mut conn)
            .expect("imported broker activity");

        assert_eq!(row.0, "BUY");
        assert_eq!(row.1.as_deref(), Some("SELL"));
        assert_eq!(row.2.as_deref(), Some("DRIP"));
        assert_eq!(row.3.as_deref(), Some("Synced pending note"));
        assert_eq!(row.4, 0);
        assert_eq!(row.5, 1);
        assert_eq!(row.6.as_deref(), Some("50"));
        assert_eq!(row.7.as_deref(), Some("broker-group"));

        let metadata_count: i64 = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq(&entity_db))
            .filter(sync_entity_metadata::entity_id.eq(&entity_id))
            .count()
            .get_result(&mut conn)
            .expect("metadata count after replay");
        assert_eq!(metadata_count, 1);
        let applied_event_count: i64 = sync_applied_events::table
            .filter(sync_applied_events::event_id.eq("broker-patch-event-missing-first"))
            .count()
            .get_result(&mut conn)
            .expect("applied event count after replay");
        assert_eq!(applied_event_count, 1);
    }

    /// This device's own broker account and one broker activity, as its
    /// broker sync imported them. The account id differs from the sender's.
    fn insert_receiver_broker_activity(conn: &mut SqliteConnection) {
        diesel::sql_query(
            "INSERT INTO accounts \
             (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
              platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('receiver-own-account', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                     'provider-account-1', 0, 'portfolio')",
        )
        .execute(conn)
        .expect("insert broker account");
        diesel::sql_query(
            "INSERT INTO activities \
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
              status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
              fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
              idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('broker-activity', 'receiver-own-account', NULL, 'BUY', NULL, NULL, NULL, \
                     'POSTED', '2026-01-01T00:00:00Z', NULL, '10', '5', '50', '1', 'USD', \
                     NULL, NULL, NULL, 'SNAPTRADE', 'broker-record-1', NULL, \
                     'broker-idempotency-1', NULL, 0, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(conn)
        .expect("insert broker activity");
    }

    fn broker_patch_with_economics(economics: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "sourceSystem": "SNAPTRADE",
            "providerAccountId": "provider-account-1",
            "sourceRecordId": "broker-record-1",
            "overlay": {
                "notes": null,
                "activityTypeOverride": null,
                "subtype": null,
                "needsReview": false,
                "economics": economics
            }
        })
    }

    fn edited_economics() -> serde_json::Value {
        serde_json::json!({
            "activityDate": "2026-01-02T00:00:00Z",
            "quantity": "12",
            "unitPrice": "4.5",
            "amount": "54",
            "fee": null,
            "tax": null,
            "currency": "USD",
            "fxRate": null
        })
    }

    type BrokerEconomicsRow = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        i32,
    );

    fn broker_economics_row(conn: &mut SqliteConnection, activity_id: &str) -> BrokerEconomicsRow {
        activities::table
            .find(activity_id)
            .select((
                activities::activity_date,
                activities::quantity,
                activities::unit_price,
                activities::amount,
                activities::fee,
                activities::is_user_modified,
            ))
            .first(conn)
            .expect("broker activity row")
    }

    fn broker_sync_upsert(activity_id: &str) -> ActivityUpsert {
        ActivityUpsert {
            id: activity_id.to_string(),
            account_id: "receiver-own-account".to_string(),
            asset_id: None,
            activity_type: "BUY".to_string(),
            subtype: None,
            activity_date: "2026-01-01T00:00:00Z".to_string(),
            quantity: Some(Decimal::new(10, 0)),
            unit_price: Some(Decimal::new(5, 0)),
            currency: "USD".to_string(),
            fee: Some(Decimal::new(1, 0)),
            tax: None,
            amount: Some(Decimal::new(50, 0)),
            status: None,
            notes: None,
            fx_rate: None,
            metadata: None,
            needs_review: Some(false),
            source_system: Some("SNAPTRADE".to_string()),
            source_record_id: Some("broker-record-1".to_string()),
            source_group_id: None,
            idempotency_key: Some("broker-idempotency-1".to_string()),
            import_run_id: None,
        }
    }

    #[tokio::test]
    async fn broker_activity_user_patch_carries_edited_amounts_past_broker_sync() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_receiver_broker_activity(&mut conn);
        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-account-1"),
            Some("broker-record-1"),
        )
        .expect("broker identity");
        let entity_id = broker_activity_user_patch_entity_id(&identity);

        let applied = apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            entity_id.clone(),
            SyncOperation::Update,
            "broker-patch-economics-1".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            1,
            broker_patch_with_economics(edited_economics()),
        )
        .expect("apply broker activity user patch");
        assert!(applied);
        let edited = (
            "2026-01-02T00:00:00Z".to_string(),
            Some("12".to_string()),
            Some("4.5".to_string()),
            Some("54".to_string()),
            None,
            1,
        );
        assert_eq!(broker_economics_row(&mut conn, "broker-activity"), edited);

        // A date or amount this device couldn't read back is refused, including
        // a padded number, which is stored as sent and would read back as zero.
        for (seq, amount) in [(2, "fifty"), (3, " 54 ")] {
            let mut unreadable = edited_economics();
            unreadable["amount"] = serde_json::json!(amount);
            assert!(apply_remote_event_lww_tx(
                &mut conn,
                &writer.sync_state().broker_activity_patches,
                SyncEntity::BrokerActivityUserPatch,
                entity_id.clone(),
                SyncOperation::Update,
                format!("broker-patch-economics-{seq}"),
                format!("2026-02-0{seq}T00:00:00Z"),
                seq,
                broker_patch_with_economics(unreadable),
            )
            .is_err());
        }
        drop(conn);

        // This device's next broker sync keeps the user's numbers.
        ActivityRepository::new(pool.clone(), writer)
            .bulk_upsert(vec![broker_sync_upsert("broker-activity")])
            .await
            .expect("broker sync");
        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(broker_economics_row(&mut conn, "broker-activity"), edited);
    }

    #[tokio::test]
    async fn broker_activity_user_patch_drops_spending_splits_when_the_amount_changes() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_receiver_broker_activity(&mut conn);
        diesel::sql_query(
            "INSERT INTO spending_activity_splits \
             (id, activity_id, taxonomy_id, category_id, amount, note, sort_order, created_at, updated_at) \
             VALUES ('receiver-split', 'broker-activity', 'spending_categories', 'cat_food', '50', NULL, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut conn)
        .expect("insert spending split");
        let split_count = |conn: &mut SqliteConnection| -> i64 {
            crate::schema::spending_activity_splits::table
                .count()
                .get_result(conn)
                .expect("split count")
        };
        let entity_id = broker_activity_user_patch_entity_id(
            &broker_activity_identity(
                Some("SNAPTRADE"),
                Some("provider-account-1"),
                Some("broker-record-1"),
            )
            .expect("broker identity"),
        );
        let unchanged = serde_json::json!({
            "activityDate": "2026-01-01T00:00:00Z",
            "quantity": "10",
            "unitPrice": "5",
            "amount": "50",
            "fee": "1",
            "tax": null,
            "currency": "USD",
            "fxRate": null
        });

        // A note edit carries the same numbers, so the splits still add up,
        // even when the amount is written with more decimals.
        let mut rescaled = unchanged.clone();
        rescaled["amount"] = serde_json::json!("50.00");
        let mut note_only = broker_patch_with_economics(rescaled);
        note_only["overlay"]["notes"] = serde_json::json!("Lunch");
        assert!(apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            entity_id.clone(),
            SyncOperation::Update,
            "broker-patch-splits-1".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            1,
            note_only,
        )
        .expect("apply note edit"));
        assert_eq!(split_count(&mut conn), 1);

        // A new amount leaves the old splits wrong, as a local edit would.
        assert!(apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            entity_id,
            SyncOperation::Update,
            "broker-patch-splits-2".to_string(),
            "2026-02-02T00:00:00Z".to_string(),
            2,
            broker_patch_with_economics(edited_economics()),
        )
        .expect("apply amount edit"));
        assert_eq!(split_count(&mut conn), 0);
    }

    #[tokio::test]
    async fn broker_activity_user_patch_amounts_wait_for_the_broker_import() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_receiver_broker_activity(&mut conn);
        diesel::delete(activities::table.find("broker-activity"))
            .execute(&mut conn)
            .expect("activity not imported yet");
        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-account-1"),
            Some("broker-record-1"),
        )
        .expect("broker identity");

        let applied = apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            broker_activity_user_patch_entity_id(&identity),
            SyncOperation::Update,
            "broker-patch-economics-early".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            1,
            broker_patch_with_economics(edited_economics()),
        )
        .expect("defer broker activity user patch");
        assert!(!applied);
        drop(conn);

        ActivityRepository::new(pool.clone(), writer)
            .bulk_upsert(vec![broker_sync_upsert("broker-activity-imported")])
            .await
            .expect("broker sync");
        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(
            broker_economics_row(&mut conn, "broker-activity-imported"),
            (
                "2026-01-02T00:00:00Z".to_string(),
                Some("12".to_string()),
                Some("4.5".to_string()),
                Some("54".to_string()),
                None,
                1,
            )
        );
    }

    #[tokio::test]
    async fn broker_activity_note_patch_keeps_a_waiting_amount_edit() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_receiver_broker_activity(&mut conn);
        diesel::delete(activities::table.find("broker-activity"))
            .execute(&mut conn)
            .expect("activity not imported yet");
        let entity_id = broker_activity_user_patch_entity_id(
            &broker_activity_identity(
                Some("SNAPTRADE"),
                Some("provider-account-1"),
                Some("broker-record-1"),
            )
            .expect("broker identity"),
        );

        // An amount edit, then a note edit, both before this device imports the activity.
        let mut note_only = broker_patch_with_economics(serde_json::Value::Null);
        note_only["overlay"]
            .as_object_mut()
            .expect("overlay")
            .remove("economics");
        note_only["overlay"]["notes"] = serde_json::json!("Lunch");
        for (seq, payload) in [
            (1, broker_patch_with_economics(edited_economics())),
            (2, note_only),
        ] {
            assert!(!apply_remote_event_lww_tx(
                &mut conn,
                &writer.sync_state().broker_activity_patches,
                SyncEntity::BrokerActivityUserPatch,
                entity_id.clone(),
                SyncOperation::Update,
                format!("broker-patch-waiting-{seq}"),
                format!("2026-02-0{seq}T00:00:00Z"),
                seq,
                payload,
            )
            .expect("defer broker activity user patch"));
        }
        drop(conn);

        ActivityRepository::new(pool.clone(), writer)
            .bulk_upsert(vec![broker_sync_upsert("broker-activity-imported")])
            .await
            .expect("broker sync");
        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(
            broker_economics_row(&mut conn, "broker-activity-imported").3,
            Some("54".to_string())
        );
        let notes: Option<String> = activities::table
            .find("broker-activity-imported")
            .select(activities::notes)
            .first(&mut conn)
            .expect("imported activity");
        assert_eq!(notes.as_deref(), Some("Lunch"));
    }

    fn insert_goal_for_test(conn: &mut SqliteConnection, goal_id: &str) -> Result<()> {
        let sql = format!(
            "INSERT INTO goals (id, title, description, target_amount, goal_type, status_lifecycle, status_health, priority, cover_image_key, currency, start_date, target_date, summary_current_value, summary_progress, projected_completion_date, projected_value_at_target_date, created_at, updated_at, summary_target_amount) VALUES ('{}', 'Sync Goal', NULL, 1000, 'custom', 'active', 'on_track', 1, NULL, 'USD', NULL, NULL, 0, 0, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 1000)",
            escape_sqlite_str(goal_id)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_payee_for_test(conn: &mut SqliteConnection, payee_id: &str) -> Result<()> {
        diesel::sql_query(format!(
            "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) VALUES ('{}', 'Sync Payee', 'sync payee', '2026-11-29', '2026-11-29')",
            escape_sqlite_str(payee_id)
        ))
        .execute(conn)
        .map_err(StorageError::from)?;
        Ok(())
    }

    fn create_snapshot_db_with_account(account_id: &str) -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, account_id).expect("insert account");
        (db_path, dir)
    }

    fn create_snapshot_db_with_holding_snapshot(account_id: &str) -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        let sql = format!(
            "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source)
             VALUES ('snap-{}', '{}', '2026-01-01', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY')",
            escape_sqlite_str(account_id),
            escape_sqlite_str(account_id)
        );
        diesel::sql_query(sql)
            .execute(&mut conn)
            .expect("insert snapshot");
        (db_path, dir)
    }

    fn create_snapshot_db_with_account_and_holding_snapshot(account_id: &str) -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, account_id).expect("insert account");
        let sql = format!(
            "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source)
             VALUES ('snap-{}', '{}', '2026-01-01', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY')",
            escape_sqlite_str(account_id),
            escape_sqlite_str(account_id)
        );
        diesel::sql_query(sql)
            .execute(&mut conn)
            .expect("insert snapshot");
        (db_path, dir)
    }

    fn create_snapshot_db_with_account_asset_snapshot_position(
        account_id: &str,
        asset_id: &str,
    ) -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, account_id).expect("insert account");
        insert_asset_kind_for_test(&mut conn, asset_id, "INVESTMENT").expect("insert asset");
        let snapshot_id = format!("snap-{account_id}");
        let sql = format!(
            "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source)
             VALUES ('{}', '{}', '2026-01-01', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY');
             INSERT INTO snapshot_positions (snapshot_id, asset_id, quantity, average_cost, total_cost_basis, currency, inception_date, is_alternative, contract_multiplier, created_at, last_updated)
             VALUES ('{}', '{}', '3', '10', '30', 'USD', '2026-01-01T00:00:00Z', 0, '1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(&snapshot_id),
            escape_sqlite_str(account_id),
            escape_sqlite_str(&snapshot_id),
            escape_sqlite_str(asset_id)
        );
        conn.batch_execute(&sql).expect("insert snapshot position");
        (db_path, dir)
    }

    fn insert_portfolio_for_test(
        conn: &mut SqliteConnection,
        portfolio_id: &str,
        name: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO portfolios (id, name, description, sort_order, created_at, updated_at) \
             VALUES ('{}', '{}', NULL, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(portfolio_id),
            escape_sqlite_str(name)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_portfolio_account_for_test(
        conn: &mut SqliteConnection,
        membership_id: &str,
        portfolio_id: &str,
        account_id: &str,
        sort_order: i32,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO portfolio_accounts (id, portfolio_id, account_id, sort_order, created_at) \
             VALUES ('{}', '{}', '{}', {}, '2026-01-01T00:00:00Z')",
            escape_sqlite_str(membership_id),
            escape_sqlite_str(portfolio_id),
            escape_sqlite_str(account_id),
            sort_order
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn sql_value(value: Option<&str>) -> String {
        value
            .map(|value| format!("'{}'", escape_sqlite_str(value)))
            .unwrap_or_else(|| "NULL".to_string())
    }

    fn insert_broker_import_run_for_test(
        conn: &mut SqliteConnection,
        import_run_id: &str,
        account_id: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO import_runs \
             (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
              review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, \
              created_at, updated_at) \
             VALUES ('{}', '{}', 'SNAPTRADE', 'SYNC', 'INCREMENTAL', 'COMPLETED', \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z', 'NEVER', \
                     '2026-01-01T00:00:01Z', NULL, NULL, NULL, NULL, NULL, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
            escape_sqlite_str(import_run_id),
            escape_sqlite_str(account_id)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_activity_for_snapshot_filter_test(
        conn: &mut SqliteConnection,
        activity_id: &str,
        account_id: &str,
        source_system: &str,
        import_run_id: Option<&str>,
        source_record_id: Option<&str>,
        is_user_modified: i32,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO activities \
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
              status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
              fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
              idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('{}', '{}', NULL, 'DEPOSIT', NULL, NULL, NULL, 'POSTED', \
                     '2026-01-01T00:00:00Z', NULL, NULL, NULL, '100', '0', 'USD', \
                     NULL, NULL, NULL, '{}', {}, NULL, NULL, {}, {}, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(activity_id),
            escape_sqlite_str(account_id),
            escape_sqlite_str(source_system),
            sql_value(source_record_id),
            sql_value(import_run_id),
            is_user_modified,
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_spending_event_for_snapshot_filter_test(
        conn: &mut SqliteConnection,
        event_id: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO spending_event_types (id, key, name, color, created_at, updated_at) \
             VALUES ('event-type-{}', NULL, 'Snapshot Event Type', NULL, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'); \
             INSERT INTO spending_events \
             (id, name, description, event_type_id, start_date, end_date, created_at, updated_at) \
             VALUES ('{}', 'Snapshot Event', NULL, 'event-type-{}', '2026-01-01', '2026-01-02', \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(event_id),
            escape_sqlite_str(event_id),
            escape_sqlite_str(event_id)
        );
        conn.batch_execute(&sql).map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_activity_sidecars_for_snapshot_filter_test(
        conn: &mut SqliteConnection,
        activity_id: &str,
        suffix: &str,
        event_id: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO activity_taxonomy_assignments \
             (id, activity_id, taxonomy_id, category_id, weight, source, created_at, updated_at) \
             VALUES ('assignment-{}', '{}', 'spending_categories', 'cat_food', 10000, 'manual', \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'); \
             INSERT INTO spending_activity_events (activity_id, event_id, created_at, updated_at) \
             VALUES ('{}', '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(suffix),
            escape_sqlite_str(activity_id),
            escape_sqlite_str(activity_id),
            escape_sqlite_str(event_id)
        );
        conn.batch_execute(&sql).map_err(StorageError::from)?;
        Ok(())
    }

    fn insert_orphan_portfolio_account_for_test(
        conn: &mut SqliteConnection,
        membership_id: &str,
        portfolio_id: &str,
        missing_account_id: &str,
    ) {
        conn.batch_execute(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO portfolio_accounts (id, portfolio_id, account_id, sort_order, created_at)
             VALUES ('{}', '{}', '{}', 99, '2026-01-01T00:00:00Z');
             PRAGMA foreign_keys = ON;",
            escape_sqlite_str(membership_id),
            escape_sqlite_str(portfolio_id),
            escape_sqlite_str(missing_account_id),
        ))
        .expect("insert orphan portfolio account");
    }

    fn insert_missing_portfolio_account_for_test(
        conn: &mut SqliteConnection,
        membership_id: &str,
        missing_portfolio_id: &str,
        account_id: &str,
    ) {
        conn.batch_execute(&format!(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO portfolio_accounts (id, portfolio_id, account_id, sort_order, created_at)
             VALUES ('{}', '{}', '{}', 99, '2026-01-01T00:00:00Z');
             PRAGMA foreign_keys = ON;",
            escape_sqlite_str(membership_id),
            escape_sqlite_str(missing_portfolio_id),
            escape_sqlite_str(account_id),
        ))
        .expect("insert missing-portfolio account membership");
    }

    fn create_snapshot_db_with_portfolio_accounts() -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-snapshot-valid").expect("insert account");
        insert_portfolio_for_test(&mut conn, "portfolio-snapshot", "Snapshot Portfolio")
            .expect("insert portfolio");
        insert_portfolio_account_for_test(
            &mut conn,
            "membership-snapshot-valid",
            "portfolio-snapshot",
            "acc-snapshot-valid",
            0,
        )
        .expect("insert valid membership");
        insert_orphan_portfolio_account_for_test(
            &mut conn,
            "membership-snapshot-orphan",
            "portfolio-snapshot",
            "acc-snapshot-missing",
        );
        (db_path, dir)
    }

    fn create_snapshot_db_with_orphan_activity_sidecars() -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        insert_spending_event_for_snapshot_filter_test(&mut conn, "event-orphan-sidecar")
            .expect("insert event");
        conn.batch_execute(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO activity_taxonomy_assignments
             (id, activity_id, taxonomy_id, category_id, weight, source, created_at, updated_at)
             VALUES ('assignment-orphan-activity', 'missing-broker-activity', 'spending_categories',
                     'cat_food', 10000, 'manual', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             INSERT INTO spending_activity_events (activity_id, event_id, created_at, updated_at)
             VALUES ('missing-broker-activity', 'event-orphan-sidecar',
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             PRAGMA foreign_keys = ON;",
        )
        .expect("insert orphan activity sidecars");
        (db_path, dir)
    }

    fn create_snapshot_db_with_invalid_spending_activity_event() -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        conn.batch_execute(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO spending_activity_events (activity_id, event_id, created_at, updated_at)
             VALUES ('local-existing-activity-for-invalid-event', 'missing-snapshot-event', '2026-02-01T00:00:00Z', '2026-02-01T00:00:00Z');
             PRAGMA foreign_keys = ON;",
        )
        .expect("insert invalid spending activity event");
        (db_path, dir)
    }

    fn create_snapshot_db_with_assets_extra_column(asset_id: &str) -> (String, TestDir) {
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query("ALTER TABLE assets ADD COLUMN legacy_extra TEXT")
            .execute(&mut conn)
            .expect("add extra column");
        let insert_sql = format!(
            "INSERT INTO assets (id, kind, name, display_code, notes, metadata, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, instrument_exchange_mic, provider_config, created_at, updated_at, legacy_extra) VALUES ('{}', 'INVESTMENT', 'Snapshot Asset', 'SNAP', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 'legacy')",
            escape_sqlite_str(asset_id)
        );
        diesel::sql_query(insert_sql)
            .execute(&mut conn)
            .expect("insert asset");
        (db_path, dir)
    }

    fn count_account_rows(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) -> i64 {
        let mut conn = get_connection(pool).expect("conn");
        accounts::table
            .filter(accounts::id.eq(account_id))
            .select(count_star())
            .first(&mut conn)
            .expect("count")
    }

    fn count_asset_rows(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        asset_id: &str,
    ) -> i64 {
        let mut conn = get_connection(pool).expect("conn");
        assets::table
            .filter(assets::id.eq(asset_id))
            .select(count_star())
            .first(&mut conn)
            .expect("count")
    }

    fn count_platform_rows(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        platform_id: &str,
    ) -> i64 {
        let mut conn = get_connection(pool).expect("conn");
        platforms::table
            .filter(platforms::id.eq(platform_id))
            .select(count_star())
            .first(&mut conn)
            .expect("count")
    }

    fn snake_to_camel_case(input: &str) -> String {
        let mut parts = input.split('_');
        let Some(first) = parts.next() else {
            return String::new();
        };
        let mut output = first.to_string();
        for part in parts {
            let mut chars = part.chars();
            if let Some(first_char) = chars.next() {
                output.push(first_char.to_ascii_uppercase());
                output.extend(chars);
            }
        }
        output
    }

    #[tokio::test]
    async fn creates_sync_foundation_tables() {
        let (pool, _writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        for table in [
            "sync_applied_events",
            "sync_cursor",
            "sync_outbox",
            "sync_entity_metadata",
            "sync_device_config",
            "sync_engine_state",
            "sync_table_state",
        ] {
            let sql = format!(
                "SELECT COUNT(*) as c FROM sqlite_master WHERE type='table' AND name='{}'",
                table
            );
            #[derive(diesel::QueryableByName)]
            struct CountRow {
                #[diesel(sql_type = diesel::sql_types::BigInt)]
                c: i64,
            }
            let row = diesel::sql_query(sql)
                .get_result::<CountRow>(&mut conn)
                .expect("table exists");
            assert_eq!(row.c, 1, "missing table {table}");
        }
    }

    #[tokio::test]
    async fn outbox_write_rollback_keeps_mutation_atomic() {
        let (pool, writer, _dir) = setup_db();

        let tx_result = writer
            .exec(|conn| {
                insert_account_for_test(conn, "acc-sync-rollback")?;

                let mut req = OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-sync-rollback",
                    SyncOperation::Create,
                    serde_json::json!({ "id": "acc-sync-rollback" }),
                );
                req.event_id = Some("fixed-event-id".to_string());
                insert_outbox_event(conn, req.clone())?;
                let _ = insert_outbox_event(conn, req)?;
                Ok(())
            })
            .await;

        assert!(
            tx_result.is_err(),
            "expected duplicate outbox event_id failure"
        );

        let mut conn = get_connection(&pool).expect("conn");
        let account_count: i64 = accounts::table
            .filter(accounts::id.eq("acc-sync-rollback"))
            .select(count_star())
            .first(&mut conn)
            .expect("count");
        assert_eq!(account_count, 0, "account insert should be rolled back");
    }

    #[tokio::test]
    async fn projected_outbox_rollback_keeps_mutation_atomic() {
        let (pool, writer, _dir) = setup_db();

        let tx_result = writer
            .exec_projected(|conn, projection| {
                insert_account_for_test(conn, "acc-sync-projected-rollback")?;

                let mut req = OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-sync-projected-rollback",
                    SyncOperation::Create,
                    serde_json::json!({ "id": "acc-sync-projected-rollback" }),
                );
                req.event_id = Some("fixed-projected-event-id".to_string());
                projection.queue_outbox(req.clone());
                projection.queue_outbox(req);
                Ok(())
            })
            .await;

        assert!(
            tx_result.is_err(),
            "expected duplicate outbox event_id failure"
        );

        let mut conn = get_connection(&pool).expect("conn");
        let account_count: i64 = accounts::table
            .filter(accounts::id.eq("acc-sync-projected-rollback"))
            .select(count_star())
            .first(&mut conn)
            .expect("count");
        assert_eq!(account_count, 0, "account insert should be rolled back");
    }

    #[tokio::test]
    async fn local_outbox_insert_updates_entity_metadata() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer.clone());

        writer
            .exec_projected(|_conn, projection| {
                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-local-delete",
                    SyncOperation::Delete,
                    serde_json::json!({ "id": "goal-local-delete" }),
                );
                request.event_id = Some("evt-local-delete".to_string());
                request.client_timestamp = "2026-02-12T00:00:10Z".to_string();
                projection.queue_outbox(request);
                Ok(())
            })
            .await
            .expect("write local outbox");

        let metadata = repo
            .get_entity_metadata(SyncEntity::Goal, "goal-local-delete")
            .expect("load metadata")
            .expect("metadata should exist");
        assert_eq!(metadata.last_event_id, "evt-local-delete");
        assert_eq!(metadata.last_client_timestamp, "2026-02-12T00:00:10Z");
        assert_eq!(metadata.last_op, SyncOperation::Delete);
        assert_eq!(metadata.last_seq, 0);
    }

    #[tokio::test]
    async fn remote_goal_update_does_not_resurrect_after_local_delete() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());

        writer
            .exec_projected(|conn, projection| {
                insert_goal_for_test(conn, "goal-delete-race")?;
                diesel::delete(goals::table.find("goal-delete-race"))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-delete-race",
                    SyncOperation::Delete,
                    serde_json::json!({ "id": "goal-delete-race" }),
                );
                request.event_id = Some("evt-local-goal-delete".to_string());
                request.client_timestamp = "2026-02-12T00:00:10Z".to_string();
                projection.queue_outbox(request);
                Ok(())
            })
            .await
            .expect("delete goal locally");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-delete-race".to_string(),
                SyncOperation::Update,
                "evt-mobile-goal-update-after-delete".to_string(),
                "2026-02-12T00:00:11Z".to_string(),
                25,
                serde_json::json!({
                    "id": "goal-delete-race",
                    "title": "Mobile copy touched after delete",
                    "description": null,
                    "target_amount": 1000.0,
                    "goal_type": "custom",
                    "status_lifecycle": "active",
                    "status_health": "on_track",
                    "priority": 1,
                    "cover_image_key": null,
                    "currency": "USD",
                    "start_date": null,
                    "target_date": null,
                    "summary_current_value": 100.0,
                    "summary_progress": 0.1,
                    "projected_completion_date": null,
                    "projected_value_at_target_date": null,
                    "created_at": "2026-02-12T00:00:00Z",
                    "updated_at": "2026-02-12T00:00:11Z",
                    "summary_target_amount": 1000.0
                }),
            )
            .await
            .expect("apply remote update");

        assert!(!applied, "remote update must be ignored after delete");
        let mut conn = get_connection(&pool).expect("conn");
        let goal_count: i64 = goals::table
            .filter(goals::id.eq("goal-delete-race"))
            .select(count_star())
            .first(&mut conn)
            .expect("count goals");
        assert_eq!(goal_count, 0, "remote update must not resurrect the goal");
    }

    #[tokio::test]
    async fn remote_snapshot_batch_event_is_preserved_before_account_arrives() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let orphan_account_id = "orphan-snapshot-account";

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::Snapshot,
                "snap-orphan-remote".to_string(),
                SyncOperation::Update,
                "evt-orphan-snapshot".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "snap-orphan-remote",
                    "accountId": orphan_account_id,
                    "snapshotDate": "2026-01-01",
                    "currency": "USD",
                    "positions": "{}",
                    "cashBalances": "{}",
                    "costBasis": "0",
                    "netContribution": "0",
                    "calculatedAt": "2026-01-01T00:00:00Z",
                    "netContributionBase": "0",
                    "cashTotalAccountCurrency": "0",
                    "cashTotalBaseCurrency": "0",
                    "source": "MANUAL_ENTRY",
                }),
            )])
            .await
            .expect("apply orphan snapshot event");

        assert_eq!(applied, 1);
        let mut conn = get_connection(&pool).expect("conn");
        let snapshot_count: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE account_id = '{}'",
            escape_sqlite_str(orphan_account_id)
        ))
        .get_result(&mut conn)
        .expect("count orphan snapshots");
        assert_eq!(snapshot_count.c, 1);

        let applied_count: i64 = sync_applied_events::table
            .filter(sync_applied_events::event_id.eq("evt-orphan-snapshot"))
            .select(count_star())
            .first(&mut conn)
            .expect("count applied event");
        assert_eq!(applied_count, 1);
    }

    #[tokio::test]
    async fn replay_single_event_foreign_key_error_includes_entity_table_context() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let err = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingActivityEvent,
                "missing-activity-for-event".to_string(),
                SyncOperation::Create,
                "evt-missing-spending-activity-event".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "activity_id": "missing-activity-for-event",
                    "event_id": "missing-spending-event",
                    "created_at": "2026-02-01T00:00:00Z",
                    "updated_at": "2026-02-01T00:00:00Z",
                }),
            )
            .await
            .expect_err("missing FK should fail");

        let message = err.to_string();
        assert!(
            message.contains("entity=SpendingActivityEvent"),
            "{message}"
        );
        assert!(
            message.contains("table=spending_activity_events"),
            "{message}"
        );
        assert!(
            message.to_ascii_lowercase().contains("foreign key"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn replay_batch_dead_letters_event_with_missing_foreign_key() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::SpendingActivityEvent,
                "missing-activity-in-batch".to_string(),
                SyncOperation::Create,
                "evt-missing-spending-activity-event-batch".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "activity_id": "missing-activity-in-batch",
                    "event_id": "missing-spending-event-in-batch",
                    "created_at": "2026-02-01T00:00:00Z",
                    "updated_at": "2026-02-01T00:00:00Z",
                }),
            )])
            .await
            .expect("the violating event is dead-lettered inside the batch");

        assert_eq!(applied, 0);
        assert!(!repo
            .has_applied_event("evt-missing-spending-activity-event-batch")
            .expect("applied"));
        let mut conn = get_connection(&pool).expect("conn");
        let row_count: i64 = crate::schema::spending_activity_events::table
            .filter(
                crate::schema::spending_activity_events::activity_id
                    .eq("missing-activity-in-batch"),
            )
            .select(count_star())
            .first(&mut conn)
            .expect("count rows");
        assert_eq!(row_count, 0);
    }

    #[tokio::test]
    async fn replay_batch_foreign_key_error_includes_fk_check_table() {
        // A violation no event in the page wrote (here a pre-existing orphan)
        // cannot be isolated, so the batch still fails with the table details.
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            conn.batch_execute(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO spending_activity_events (activity_id, event_id, created_at, updated_at)
                 VALUES ('orphan-activity', 'orphan-event', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 PRAGMA foreign_keys = ON;",
            )
            .expect("insert pre-existing orphan");
        }

        let err = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::SpendingActivityEvent,
                "other-activity".to_string(),
                SyncOperation::Delete,
                "evt-delete-other-spending-activity-event".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({ "activity_id": "other-activity" }),
            )])
            .await
            .expect_err("an unattributable FK violation should fail the batch");

        let message = err.to_string();
        assert!(
            message.contains("Replay batch foreign key check failed"),
            "{message}"
        );
        assert!(
            message.contains("table=spending_activity_events"),
            "{message}"
        );
        assert!(message.contains("parent="), "{message}");
    }

    #[tokio::test]
    async fn remote_snapshot_single_event_is_preserved_before_account_arrives() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let orphan_account_id = "orphan-single-snapshot-account";

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Snapshot,
                "snap-orphan-single".to_string(),
                SyncOperation::Update,
                "evt-orphan-single-snapshot".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "snap-orphan-single",
                    "accountId": orphan_account_id,
                    "snapshotDate": "2026-01-01",
                    "currency": "USD",
                    "positions": "{}",
                    "cashBalances": "{}",
                    "costBasis": "0",
                    "netContribution": "0",
                    "calculatedAt": "2026-01-01T00:00:00Z",
                    "netContributionBase": "0",
                    "cashTotalAccountCurrency": "0",
                    "cashTotalBaseCurrency": "0",
                    "source": "MANUAL_ENTRY",
                }),
            )
            .await
            .expect("apply orphan snapshot event");

        assert!(applied);
        let mut conn = get_connection(&pool).expect("conn");
        let snapshot_count: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE account_id = '{}'",
            escape_sqlite_str(orphan_account_id)
        ))
        .get_result(&mut conn)
        .expect("count orphan snapshots");
        assert_eq!(snapshot_count.c, 1);

        let applied_count: i64 = sync_applied_events::table
            .filter(sync_applied_events::event_id.eq("evt-orphan-single-snapshot"))
            .select(count_star())
            .first(&mut conn)
            .expect("count applied event");
        assert_eq!(applied_count, 1);
        drop(conn);

        let account_applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                orphan_account_id.to_string(),
                SyncOperation::Create,
                "evt-orphan-single-account".to_string(),
                "2026-02-01T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "id": orphan_account_id,
                    "name": "Late Account",
                    "accountType": "cash",
                    "group": serde_json::Value::Null,
                    "currency": "USD",
                    "isDefault": false,
                    "platformId": serde_json::Value::Null,
                    "accountNumber": serde_json::Value::Null,
                    "meta": serde_json::Value::Null,
                    "provider": serde_json::Value::Null,
                    "providerAccountId": serde_json::Value::Null,
                    "isArchived": false,
                    "isActive": true,
                    "trackingMode": "portfolio"
                }),
            )
            .await
            .expect("apply late account event");

        assert!(account_applied);
        let mut conn = get_connection(&pool).expect("conn");
        let account_count = count_account_rows(&pool, orphan_account_id);
        assert_eq!(account_count, 1);
        let snapshot_count: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE account_id = '{}'",
            escape_sqlite_str(orphan_account_id)
        ))
        .get_result(&mut conn)
        .expect("count preserved snapshot after account arrives");
        assert_eq!(snapshot_count.c, 1);
    }

    #[tokio::test]
    async fn remote_goal_create_does_not_reuse_deleted_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());

        writer
            .exec_projected(|conn, projection| {
                insert_goal_for_test(conn, "goal-create-after-delete")?;
                diesel::delete(goals::table.find("goal-create-after-delete"))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-create-after-delete",
                    SyncOperation::Delete,
                    serde_json::json!({ "id": "goal-create-after-delete" }),
                );
                request.event_id = Some("evt-local-goal-delete-before-create".to_string());
                request.client_timestamp = "2026-02-12T00:00:10Z".to_string();
                projection.queue_outbox(request);
                Ok(())
            })
            .await
            .expect("delete goal locally");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-create-after-delete".to_string(),
                SyncOperation::Create,
                "evt-remote-goal-create-after-delete".to_string(),
                "2026-02-12T00:00:12Z".to_string(),
                26,
                serde_json::json!({
                    "id": "goal-create-after-delete",
                    "title": "Reused ID",
                    "description": null,
                    "target_amount": 1000.0,
                    "goal_type": "custom",
                    "status_lifecycle": "active",
                    "status_health": "on_track",
                    "priority": 1,
                    "cover_image_key": null,
                    "currency": "USD",
                    "start_date": null,
                    "target_date": null,
                    "summary_current_value": 0.0,
                    "summary_progress": 0.0,
                    "projected_completion_date": null,
                    "projected_value_at_target_date": null,
                    "created_at": "2026-02-12T00:00:12Z",
                    "updated_at": "2026-02-12T00:00:12Z",
                    "summary_target_amount": 1000.0
                }),
            )
            .await
            .expect("apply remote create");

        assert!(!applied, "remote create must not reuse a deleted ID");
        let mut conn = get_connection(&pool).expect("conn");
        let goal_count: i64 = goals::table
            .filter(goals::id.eq("goal-create-after-delete"))
            .select(count_star())
            .first(&mut conn)
            .expect("count goals");
        assert_eq!(goal_count, 0, "remote create must not resurrect the goal");
    }

    #[tokio::test]
    async fn remote_goal_delete_wins_over_local_update_marker() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());

        writer
            .exec_projected(|conn, projection| {
                insert_goal_for_test(conn, "goal-delete-wins")?;
                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-delete-wins",
                    SyncOperation::Update,
                    serde_json::json!({ "id": "goal-delete-wins" }),
                );
                request.event_id = Some("evt-local-goal-update".to_string());
                request.client_timestamp = "2026-02-12T00:00:11Z".to_string();
                projection.queue_outbox(request);
                Ok(())
            })
            .await
            .expect("write local update marker");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-delete-wins".to_string(),
                SyncOperation::Delete,
                "evt-remote-goal-delete".to_string(),
                "2026-02-12T00:00:10Z".to_string(),
                26,
                serde_json::json!({ "id": "goal-delete-wins" }),
            )
            .await
            .expect("apply remote delete");

        assert!(applied, "delete should win over a local update marker");
        let mut conn = get_connection(&pool).expect("conn");
        let goal_count: i64 = goals::table
            .filter(goals::id.eq("goal-delete-wins"))
            .select(count_star())
            .first(&mut conn)
            .expect("count goals");
        assert_eq!(goal_count, 0, "delete must remove the goal");

        let metadata = repo
            .get_entity_metadata(SyncEntity::Goal, "goal-delete-wins")
            .expect("load metadata")
            .expect("metadata should exist");
        assert_eq!(metadata.last_event_id, "evt-remote-goal-delete");
        assert_eq!(metadata.last_op, SyncOperation::Delete);
    }

    #[tokio::test]
    async fn goal_summary_refresh_stays_local_and_does_not_write_sync_outbox() {
        let (pool, writer, _dir) = setup_db();
        let goal_repo = GoalRepository::new(pool.clone(), writer.clone());

        writer
            .exec(|conn| {
                insert_goal_for_test(conn, "goal-summary-cache")?;
                Ok(())
            })
            .await
            .expect("insert goal");

        let before_updated_at: String = {
            let mut conn = get_connection(&pool).expect("conn");
            goals::table
                .find("goal-summary-cache")
                .select(goals::updated_at)
                .first(&mut conn)
                .expect("load initial updated_at")
        };

        goal_repo
            .update_goal_summary_fields(
                "goal-summary-cache",
                GoalSummaryUpdate {
                    summary_target_amount: Some(2_000.0),
                    summary_current_value: Some(500.0),
                    summary_progress: Some(0.25),
                    projected_completion_date: Some("2026-12-31".to_string()),
                    projected_value_at_target_date: Some(2_100.0),
                    status_health: "on_track".to_string(),
                },
            )
            .await
            .expect("refresh summary");

        let mut conn = get_connection(&pool).expect("conn");
        let outbox_count: i64 = sync_outbox::table
            .select(count_star())
            .first(&mut conn)
            .expect("count outbox");
        let metadata_count: i64 = sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq(enum_to_db(&SyncEntity::Goal).expect("entity")))
            .filter(sync_entity_metadata::entity_id.eq("goal-summary-cache"))
            .select(count_star())
            .first(&mut conn)
            .expect("count metadata");
        let (current_value, progress, status_health, after_updated_at): (
            Option<f64>,
            Option<f64>,
            String,
            String,
        ) = goals::table
            .find("goal-summary-cache")
            .select((
                goals::summary_current_value,
                goals::summary_progress,
                goals::status_health,
                goals::updated_at,
            ))
            .first(&mut conn)
            .expect("load summary fields");

        assert_eq!(outbox_count, 0);
        assert_eq!(metadata_count, 0);
        assert_eq!(current_value, Some(500.0));
        assert_eq!(progress, Some(0.25));
        assert_eq!(status_health, "on_track");
        assert_eq!(after_updated_at, before_updated_at);
    }

    #[tokio::test]
    async fn snapshot_restore_sets_cursor_and_is_idempotent() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) = create_snapshot_db_with_account("acc-from-snapshot");

        repo.restore_snapshot_tables_from_file(
            snapshot_path.clone(),
            APP_SYNC_TABLES
                .iter()
                .map(|table| table.to_string())
                .collect(),
            88,
            "device-1".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        assert_eq!(repo.get_cursor().expect("cursor"), 88);
        assert_eq!(count_account_rows(&pool, "acc-from-snapshot"), 1);

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            APP_SYNC_TABLES
                .iter()
                .map(|table| table.to_string())
                .collect(),
            88,
            "device-1".to_string(),
            Some(1),
        )
        .await
        .expect("second restore");

        assert_eq!(repo.get_cursor().expect("cursor"), 88);
        assert_eq!(count_account_rows(&pool, "acc-from-snapshot"), 1);
    }

    #[tokio::test]
    async fn snapshot_restore_error_keeps_existing_cursor() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);
        repo.set_cursor(15).await.expect("set cursor");

        let broken_snapshot_dir = tempdir().expect("tempdir");
        let broken_snapshot_path = broken_snapshot_dir.path().join("broken_snapshot.db");
        std::fs::write(&broken_snapshot_path, b"not-a-sqlite-db").expect("write broken file");

        let result = repo
            .restore_snapshot_tables_from_file(
                broken_snapshot_path.to_string_lossy().to_string(),
                vec!["accounts".to_string()],
                22,
                "device-2".to_string(),
                Some(1),
            )
            .await;
        assert!(result.is_err(), "restore should fail for invalid snapshot");
        assert_eq!(repo.get_cursor().expect("cursor"), 15);
    }

    #[tokio::test]
    async fn snapshot_restore_foreign_key_error_includes_table_context() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-invalid-event").expect("insert account");
            insert_activity_for_snapshot_filter_test(
                &mut conn,
                "local-existing-activity-for-invalid-event",
                "acc-invalid-event",
                "MANUAL",
                None,
                None,
                0,
            )
            .expect("insert local activity");
        }
        let repo = AppSyncRepository::new(pool, writer);
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_invalid_spending_activity_event();

        let err = repo
            .restore_snapshot_tables_from_file(
                snapshot_path,
                vec!["spending_activity_events".to_string()],
                92,
                "device-invalid-spending-event-restore".to_string(),
                Some(1),
            )
            .await
            .expect_err("restore should fail for invalid FK");

        let message = err.to_string();
        assert!(
            message.contains("Snapshot restore failed for table=spending_activity_events")
                || message.contains("table=spending_activity_events"),
            "{message}"
        );
        assert!(
            message.to_ascii_lowercase().contains("foreign key"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn snapshot_restore_drops_orphan_snapshot_rows() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let orphan_account_id = "orphan-restore-account";
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_holding_snapshot(orphan_account_id);
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(format!(
                "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source)
                 VALUES ('local-orphan-snapshot', '{}', '2025-12-31', 'USD', '{{}}', '{{}}', '0', '0', '2025-12-31T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY')",
                escape_sqlite_str(orphan_account_id)
            ))
            .execute(&mut conn)
            .expect("insert local orphan snapshot");
        }

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["holdings_snapshots".to_string()],
            90,
            "device-orphan-snapshot".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        let mut conn = get_connection(&pool).expect("conn");
        let snapshot_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM holdings_snapshots")
                .get_result(&mut conn)
                .expect("count snapshots");
        assert_eq!(snapshot_count.c, 0);
    }

    #[tokio::test]
    async fn snapshot_restore_uses_canonical_table_order_for_requested_tables() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let account_id = "acc-reordered-restore";
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_account_and_holding_snapshot(account_id);

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["holdings_snapshots".to_string(), "accounts".to_string()],
            91,
            "device-reordered-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        assert_eq!(count_account_rows(&pool, account_id), 1);
        let mut conn = get_connection(&pool).expect("conn");
        let snapshot_count: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE account_id = '{}'",
            escape_sqlite_str(account_id)
        ))
        .get_result(&mut conn)
        .expect("count restored snapshots");
        assert_eq!(snapshot_count.c, 1);
    }

    #[tokio::test]
    async fn snapshot_restore_orders_snapshot_positions_after_snapshot_parents() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let account_id = "acc-position-restore";
        let asset_id = "asset-position-restore";
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_account_asset_snapshot_position(account_id, asset_id);

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec![
                "snapshot_positions".to_string(),
                "holdings_snapshots".to_string(),
                "assets".to_string(),
                "accounts".to_string(),
            ],
            92,
            "device-position-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        let mut conn = get_connection(&pool).expect("conn");
        let position_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c
             FROM snapshot_positions
             WHERE snapshot_id = 'snap-acc-position-restore'
               AND asset_id = 'asset-position-restore'",
        )
        .get_result(&mut conn)
        .expect("count restored snapshot positions");
        assert_eq!(position_count.c, 1);
    }

    #[tokio::test]
    async fn snapshot_restore_skips_orphan_portfolio_accounts_and_clears_existing_rows() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) = create_snapshot_db_with_portfolio_accounts();

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-local-stale").expect("insert local account");
            insert_portfolio_for_test(&mut conn, "portfolio-local-stale", "Local Stale")
                .expect("insert local portfolio");
            insert_portfolio_account_for_test(
                &mut conn,
                "membership-local-stale",
                "portfolio-local-stale",
                "acc-local-stale",
                0,
            )
            .expect("insert local membership");
        }

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec![
                "accounts".to_string(),
                "portfolios".to_string(),
                "portfolio_accounts".to_string(),
            ],
            94,
            "device-portfolio-accounts-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore portfolio account snapshot");

        let mut conn = get_connection(&pool).expect("conn");
        let restored_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM portfolio_accounts")
                .get_result(&mut conn)
                .expect("count memberships");
        assert_eq!(restored_count.c, 1);

        let valid_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM portfolio_accounts WHERE id = 'membership-snapshot-valid'",
        )
        .get_result(&mut conn)
        .expect("count valid membership");
        assert_eq!(valid_count.c, 1);

        let stale_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM portfolio_accounts WHERE id = 'membership-local-stale'",
        )
        .get_result(&mut conn)
        .expect("count stale membership");
        assert_eq!(stale_count.c, 0);
    }

    #[tokio::test]
    async fn snapshot_restore_portfolio_accounts_only_does_not_clear_parent_tables() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) = create_snapshot_db_with_portfolio_accounts();

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-local-stale").expect("insert local account");
            insert_portfolio_for_test(&mut conn, "portfolio-local-stale", "Local Stale")
                .expect("insert local portfolio");
            insert_portfolio_account_for_test(
                &mut conn,
                "membership-local-stale",
                "portfolio-local-stale",
                "acc-local-stale",
                0,
            )
            .expect("insert local membership");
        }

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["portfolio_accounts".to_string()],
            95,
            "device-portfolio-accounts-only-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore portfolio memberships only");

        let mut conn = get_connection(&pool).expect("conn");
        let local_account_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM accounts WHERE id = 'acc-local-stale'")
                .get_result(&mut conn)
                .expect("count local account");
        assert_eq!(local_account_count.c, 1);

        let local_portfolio_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM portfolios WHERE id = 'portfolio-local-stale'",
        )
        .get_result(&mut conn)
        .expect("count local portfolio");
        assert_eq!(local_portfolio_count.c, 1);

        let membership_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM portfolio_accounts")
                .get_result(&mut conn)
                .expect("count memberships");
        assert_eq!(membership_count.c, 0);
    }

    #[tokio::test]
    async fn snapshot_restore_skips_activity_sidecars_without_syncable_activity() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) = create_snapshot_db_with_orphan_activity_sidecars();

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec![
                "spending_event_types".to_string(),
                "spending_events".to_string(),
                "activity_taxonomy_assignments".to_string(),
                "spending_activity_events".to_string(),
            ],
            96,
            "device-orphan-activity-sidecars-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore should skip sidecars without syncable activity");

        let mut conn = get_connection(&pool).expect("conn");
        let assignment_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM activity_taxonomy_assignments")
                .get_result(&mut conn)
                .expect("count activity assignments");
        assert_eq!(assignment_count.c, 0);

        let event_tag_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM spending_activity_events")
                .get_result(&mut conn)
                .expect("count activity events");
        assert_eq!(event_tag_count.c, 0);
    }

    #[tokio::test]
    async fn needs_bootstrap_when_last_cycle_is_stale_cursor() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        repo.reset_and_mark_bootstrap_complete("device-1".to_string(), Some(1))
            .await
            .expect("mark bootstrap complete");
        assert!(
            !repo.needs_bootstrap("device-1").expect("needs bootstrap"),
            "bootstrap should not be required immediately after completion"
        );

        repo.mark_cycle_outcome("stale_cursor".to_string(), 42, None)
            .await
            .expect("mark stale cursor cycle");
        assert!(
            repo.needs_bootstrap("device-1").expect("needs bootstrap"),
            "bootstrap should be required after stale cursor cycle"
        );
    }

    #[tokio::test]
    async fn local_sync_data_summary_reports_non_empty_tables() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let baseline = repo
            .get_local_sync_data_summary()
            .expect("baseline sync summary");

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-summary").expect("insert account");
        }

        let summary = repo
            .get_local_sync_data_summary()
            .expect("sync summary after insert");
        assert!(
            summary.total_rows > baseline.total_rows,
            "total_rows should increase after inserting sync data"
        );
        let account_row = summary
            .non_empty_tables
            .iter()
            .find(|row| row.table == "accounts")
            .expect("accounts table should be reported as non-empty");
        assert!(account_row.rows >= 1);
        assert!(summary.non_empty_tables.windows(2).all(|window| {
            let first = &window[0];
            let second = &window[1];
            first.rows > second.rows || (first.rows == second.rows && first.table <= second.table)
        }));
    }

    #[tokio::test]
    async fn overwrite_risk_summary_ignores_seeded_system_rows() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let raw_summary = repo
            .get_local_sync_data_summary()
            .expect("raw sync summary");
        let risk_summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("overwrite risk summary");

        assert!(
            raw_summary.total_rows > 0,
            "migrations should seed sync tables"
        );
        assert_eq!(risk_summary.total_rows, 0);
        assert!(risk_summary.non_empty_tables.is_empty());
    }

    #[tokio::test]
    async fn overwrite_risk_summary_counts_accounts_goals_and_budgets() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-overwrite-risk").expect("insert account");
            insert_goal_for_test(&mut conn, "goal-overwrite-risk").expect("insert goal");
            conn.batch_execute(
                "INSERT INTO budget_targets \
                 (id, period_key, target_type, taxonomy_id, category_id, group_id, amount, created_at, updated_at) \
                 VALUES ('budget-target-overwrite-risk', '2026-01', 'group_buffer', NULL, NULL, \
                         '032ecb02-5912-42e8-9724-2cd566fc08d5', '100.00', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'); \
                 INSERT INTO budget_rollover_settings \
                 (id, target_type, taxonomy_id, category_id, group_id, enabled, start_month, \
                  starting_balance, created_at, updated_at) \
                 VALUES ('budget-rollover-overwrite-risk', 'group', NULL, NULL, \
                         '032ecb02-5912-42e8-9724-2cd566fc08d5', 1, '2026-01', '0', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .expect("insert budget rows");
        }

        let summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("overwrite risk summary");

        assert_eq!(summary.total_rows, 4);
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "accounts" && row.rows == 1));
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "goals" && row.rows == 1));
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "budget_targets" && row.rows == 1));
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "budget_rollover_settings" && row.rows == 1));
    }

    #[tokio::test]
    async fn overwrite_risk_summary_counts_untouched_broker_accounts_and_related_records() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO platforms (id, name, url, external_id, kind, website_url, logo_url) \
                 VALUES ('broker-platform-risk', 'Broker Platform', '', 'external-platform-risk', \
                         'BROKERAGE', NULL, NULL)",
            )
            .execute(&mut conn)
            .expect("insert broker platform");
            diesel::sql_query(
                "INSERT INTO accounts \
                 (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
                  platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('broker-account-risk', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 'broker-platform-risk', NULL, NULL, \
                         'SNAPTRADE', 'broker-provider-account-risk', 0, 'portfolio')",
            )
            .execute(&mut conn)
            .expect("insert broker account");
            insert_broker_import_run_for_test(&mut conn, "broker-run-risk", "broker-account-risk")
                .expect("insert broker import run");
            insert_activity_for_snapshot_filter_test(
                &mut conn,
                "broker-activity-risk",
                "broker-account-risk",
                "SNAPTRADE",
                Some("broker-run-risk"),
                Some("broker-row-risk"),
                0,
            )
            .expect("insert broker activity");
            diesel::sql_query(
                "INSERT INTO activity_taxonomy_assignments \
                 (id, activity_id, taxonomy_id, category_id, weight, source, created_at, updated_at) \
                 VALUES ('broker-assignment-risk', 'broker-activity-risk', 'spending_categories', \
                         'cat_food', 10000, 'rule', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert broker activity generated category sidecar");
            conn.batch_execute(
                "INSERT INTO import_templates \
                 (id, name, scope, kind, source_system, config_version, config, created_at, updated_at) \
                 VALUES ('broker-template-risk', 'Broker Template', 'USER', 'BROKER_ACTIVITY', \
                         'SNAPTRADE', 1, '{}', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
                 INSERT INTO import_account_templates \
                 (id, account_id, context_kind, source_system, template_id, created_at, updated_at) \
                 VALUES ('broker-profile-risk', 'broker-account-risk', 'BROKER_ACTIVITY', \
                         'SNAPTRADE', 'broker-template-risk', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .expect("insert broker import profile");
        }

        let summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("overwrite risk summary");

        assert!(summary.total_rows > 0);
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "accounts" && row.rows == 1));
    }

    #[tokio::test]
    async fn overwrite_risk_summary_counts_untouched_and_edited_broker_accounts() {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{
            AccountRepositoryTrait, AccountUpdate, NewAccount, TrackingMode,
        };

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        let account_repo = AccountRepository::new(pool.clone(), writer);

        let created = account_repo
            .create(NewAccount {
                id: None,
                name: "Original Broker Name".to_string(),
                account_type: "INVESTMENT".to_string(),
                group: None,
                currency: "USD".to_string(),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: Some("1234".to_string()),
                meta: None,
                provider: Some("SNAPTRADE".to_string()),
                provider_account_id: Some("broker-provider-account-renamed".to_string()),
                is_archived: false,
                tracking_mode: TrackingMode::Holdings,
            })
            .await
            .expect("create untouched broker account");

        // Even an untouched broker account triggers receiver protection.
        let untouched = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("untouched overwrite risk summary");
        assert_eq!(untouched.total_rows, 1);

        account_repo
            .update(AccountUpdate {
                id: Some(created.id),
                name: "Custom Local Name".to_string(),
                account_type: "INVESTMENT".to_string(),
                group: None,
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: None,
                tracking_mode: None,
                clear_pending_review: false,
            })
            .await
            .expect("rename broker account locally");

        let renamed = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("renamed overwrite risk summary");
        assert!(renamed.total_rows >= 1);
        assert!(renamed
            .non_empty_tables
            .iter()
            .any(|row| row.table == "accounts" && row.rows == 1));
    }

    #[tokio::test]
    async fn local_portfolio_data_summary_distinguishes_empty_db_from_broker_and_manual_data() {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{AccountRepositoryTrait, NewAccount, TrackingMode};

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        let account_repo = AccountRepository::new(pool.clone(), writer);

        // Freshly migrated DB has seeded system rows in raw sync summary,
        // but must report 0 portfolio rows and 0 overwrite-risk rows.
        let raw_summary = repo
            .get_local_sync_data_summary()
            .expect("raw sync summary");
        assert!(
            raw_summary.total_rows > 0,
            "migrations should seed sync tables"
        );
        let empty = repo
            .get_local_portfolio_data_summary()
            .expect("empty portfolio summary");
        assert_eq!(empty.total_rows, 0);
        assert!(empty.non_empty_tables.is_empty());
        assert_eq!(
            repo.get_local_sync_overwrite_risk_summary()
                .expect("empty overwrite risk")
                .total_rows,
            0
        );

        // An untouched broker-imported account marks this device as populated for
        // both receiver protection and initial source confirmation.
        account_repo
            .create(NewAccount {
                id: None,
                name: "Imported Sandbox".to_string(),
                account_type: "INVESTMENT".to_string(),
                group: None,
                currency: "USD".to_string(),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: Some("9999".to_string()),
                meta: None,
                provider: Some("SNAPTRADE".to_string()),
                provider_account_id: Some("broker-provider-portfolio-check".to_string()),
                is_archived: false,
                tracking_mode: TrackingMode::Holdings,
            })
            .await
            .expect("create untouched broker account");

        assert_eq!(
            repo.get_local_sync_overwrite_risk_summary()
                .expect("overwrite risk summary")
                .total_rows,
            1
        );
        let with_broker = repo
            .get_local_portfolio_data_summary()
            .expect("broker portfolio summary");
        assert_eq!(with_broker.total_rows, 1);

        // Manual accounts also count as portfolio data.
        account_repo
            .create(NewAccount {
                id: None,
                name: "Manual Cash".to_string(),
                account_type: "CASH".to_string(),
                group: None,
                currency: "USD".to_string(),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: false,
                tracking_mode: TrackingMode::Transactions,
            })
            .await
            .expect("create manual account");

        let with_manual = repo
            .get_local_portfolio_data_summary()
            .expect("manual portfolio summary");
        assert_eq!(with_manual.total_rows, 2);
    }

    #[tokio::test]
    async fn overwrite_risk_summary_protects_broker_activity_sidecars() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            conn.batch_execute(
                "INSERT INTO platforms (id, name, url, external_id, kind, website_url, logo_url) \
                 VALUES ('broker-platform-manual-risk', 'Broker Platform', '', 'external-manual-risk', \
                         'BROKERAGE', NULL, NULL);
                 INSERT INTO accounts \
                 (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
                  platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('broker-account-manual-risk', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 'broker-platform-manual-risk', NULL, NULL, \
                         'SNAPTRADE', 'broker-provider-account-manual-risk', 0, 'portfolio')",
            )
            .expect("insert broker account");
            insert_broker_import_run_for_test(
                &mut conn,
                "broker-run-manual-risk",
                "broker-account-manual-risk",
            )
            .expect("insert broker import run");
            insert_activity_for_snapshot_filter_test(
                &mut conn,
                "broker-activity-manual-risk",
                "broker-account-manual-risk",
                "SNAPTRADE",
                Some("broker-run-manual-risk"),
                Some("broker-row-manual-risk"),
                0,
            )
            .expect("insert broker activity");
            conn.batch_execute(
                "INSERT INTO activity_taxonomy_assignments \
                 (id, activity_id, taxonomy_id, category_id, weight, source, created_at, updated_at) \
                 VALUES ('broker-manual-assignment-risk', 'broker-activity-manual-risk', \
                         'spending_categories', 'cat_food', 10000, 'manual', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO spending_event_types (id, key, name, color, created_at, updated_at) \
                 VALUES ('broker-event-type-risk', 'broker_event', 'Broker Event', NULL, \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO spending_events \
                 (id, name, description, event_type_id, start_date, end_date, created_at, updated_at) \
                 VALUES ('broker-event-risk', 'Broker Event', NULL, 'broker-event-type-risk', \
                         '2026-01-01', '2026-01-02', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO spending_activity_events (activity_id, event_id, created_at, updated_at) \
                 VALUES ('broker-activity-manual-risk', 'broker-event-risk', \
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .expect("insert broker manual sidecars");
        }

        let summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("overwrite risk summary");

        assert!(summary.total_rows > 0);
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "activity_taxonomy_assignments" && row.rows == 1));
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "spending_activity_events" && row.rows == 1));
    }

    #[tokio::test]
    async fn overwrite_risk_summary_counts_assets_and_manual_quotes_but_ignores_provider_quotes() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        // User-created asset (including provider-backed FX) triggers consent,
        // while provider-sourced quotes do not add to the quotes count.
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "asset-property", "PROPERTY")
                .expect("insert property asset");
            conn.batch_execute(
                "INSERT INTO quotes (id, asset_id, day, source, open, high, low, close, adjclose, volume, currency, notes, created_at, timestamp) \
                 VALUES ('provider-quote-1', 'asset-property', '2026-02-12', 'YAHOO', NULL, NULL, NULL, '100', NULL, NULL, 'USD', NULL, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .expect("insert provider quote");
        }
        let summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("with user asset and provider quote");
        assert_eq!(summary.total_rows, 1);
        assert!(summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "assets" && row.rows == 1));
        assert!(!summary
            .non_empty_tables
            .iter()
            .any(|row| row.table == "quotes"));

        // Manual quotes ARE counted.
        {
            let mut conn = get_connection(&pool).expect("conn");
            conn.batch_execute(
                "INSERT INTO quotes (id, asset_id, day, source, open, high, low, close, adjclose, volume, currency, notes, created_at, timestamp) \
                 VALUES ('manual-quote-1', 'asset-property', '2026-02-13', 'MANUAL', NULL, NULL, NULL, '105', NULL, NULL, 'USD', NULL, '2026-02-13T00:00:00Z', '2026-02-13T00:00:00Z')",
            )
            .expect("insert manual quote");
        }
        let summary_with_manual = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("with manual quote");
        assert_eq!(summary_with_manual.total_rows, 2);
        assert!(summary_with_manual
            .non_empty_tables
            .iter()
            .any(|row| row.table == "quotes" && row.rows == 1));
    }

    #[tokio::test]
    async fn overwrite_risk_summary_protects_standalone_user_tables() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "asset-supporting-table", "INVESTMENT")
                .expect("insert investment asset");
            insert_account_for_test(&mut conn, "acc-supporting-table").expect("insert account");
            insert_goal_for_test(&mut conn, "goal-supporting-table").expect("insert goal");
            diesel::sql_query(
                "INSERT INTO platforms (id, name, url, external_id, kind, website_url, logo_url) \
                 VALUES ('platform-risk', 'Platform Risk', '', NULL, 'BROKERAGE', NULL, NULL)",
            )
            .execute(&mut conn)
            .expect("insert platform");
            diesel::sql_query(
                "INSERT INTO market_data_custom_providers \
                 (id, code, name, description, enabled, priority, config, created_at, updated_at) \
                 VALUES ('provider-risk', 'RISK', 'Risk Provider', '', 1, 1, NULL, \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert custom provider");
            diesel::sql_query(
                "INSERT INTO quotes \
                 (id, asset_id, day, source, open, high, low, close, adjclose, volume, currency, notes, created_at, timestamp) \
                 VALUES ('quote-risk', 'asset-supporting-table', '2026-02-12', 'MANUAL', NULL, NULL, NULL, \
                         '10.00', NULL, NULL, 'USD', NULL, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert manual quote");
            diesel::sql_query(
                "INSERT INTO goal_plans \
                 (goal_id, plan_kind, planner_mode, settings_json, summary_json, version, created_at, updated_at) \
                 VALUES ('goal-supporting-table', 'retirement', NULL, '{}', '{}', 1, \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert goal plan");
            diesel::sql_query(
                "INSERT INTO goals_allocation \
                 (id, goal_id, account_id, share_percent, tax_bucket, created_at, updated_at) \
                 VALUES ('allocation-risk', 'goal-supporting-table', 'acc-supporting-table', 100.0, NULL, \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert goal allocation");
            diesel::sql_query(
                "INSERT INTO ai_threads (id, title, config_snapshot, is_pinned, created_at, updated_at) \
                 VALUES ('thread-risk', 'Risk Thread', NULL, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert ai thread");
            diesel::sql_query(
                "INSERT INTO ai_messages (id, thread_id, role, content_json, created_at) \
                 VALUES ('message-risk', 'thread-risk', 'user', '{\"text\":\"risk\"}', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert ai message");
            diesel::sql_query(
                "INSERT INTO ai_thread_tags (id, thread_id, tag, created_at) \
                 VALUES ('tag-risk', 'thread-risk', 'tax', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert ai thread tag");
            diesel::sql_query(
                "INSERT INTO contribution_limits \
                 (id, group_name, contribution_year, limit_amount, account_ids, created_at, updated_at, start_date, end_date) \
                 VALUES ('limit-risk', 'TFSA', 2026, 7000, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL)",
            )
            .execute(&mut conn)
            .expect("insert contribution limit");
            diesel::sql_query(
                "INSERT INTO import_templates \
                 (id, name, scope, kind, source_system, config_version, config, created_at, updated_at) \
                 VALUES ('template-risk', 'Risk Template', 'USER', 'CSV_ACTIVITY', '', 1, '{}', \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert user import template");
            diesel::sql_query(
                "INSERT INTO import_account_templates \
                 (id, account_id, context_kind, source_system, template_id, created_at, updated_at) \
                 VALUES ('profile-risk', 'acc-supporting-table', 'account', 'CSV', 'template-risk', \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .expect("insert import account template");
            diesel::sql_query(
                "INSERT INTO import_runs \
                 (id, account_id, source_system, run_type, mode, status, started_at, finished_at, \
                  review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, created_at, updated_at) \
                 VALUES ('run-risk', 'acc-supporting-table', 'CSV', 'IMPORT', 'INCREMENTAL', 'APPLIED', \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z', 'NEVER', '2026-02-12T00:01:00Z', \
                         NULL, NULL, NULL, NULL, NULL, '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z')",
            )
            .execute(&mut conn)
            .expect("insert import run");
            diesel::sql_query(
                "INSERT INTO activities \
                 (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, status, \
                  activity_date, settlement_date, quantity, unit_price, amount, fee, currency, fx_rate, notes, metadata, \
                  source_system, source_record_id, source_group_id, idempotency_key, import_run_id, is_user_modified, \
                  needs_review, created_at, updated_at) \
                 VALUES \
                 ('activity-risk', 'acc-supporting-table', NULL, 'DEPOSIT', NULL, NULL, NULL, 'COMPLETED', \
                  '2026-02-12', NULL, NULL, NULL, '100.00', NULL, 'USD', NULL, NULL, NULL, \
                  'CSV', 'row-1', NULL, NULL, 'run-risk', 1, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z'), \
                 ('activity-broker-ignore', 'acc-supporting-table', NULL, 'DEPOSIT', NULL, NULL, NULL, 'COMPLETED', \
                  '2026-02-12', NULL, NULL, NULL, '100.00', NULL, 'USD', NULL, NULL, NULL, \
                  'BROKER', 'broker-row-1', NULL, NULL, NULL, 0, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert activities");
            diesel::sql_query(
                "INSERT INTO taxonomies \
                 (id, name, color, description, is_system, is_single_select, sort_order, created_at, updated_at) \
                 VALUES ('taxonomy-risk', 'Risk Taxonomy', '#000000', NULL, 0, 0, 0, \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert custom taxonomy");
            diesel::sql_query(
                "INSERT INTO taxonomy_categories \
                 (id, taxonomy_id, parent_id, name, key, color, description, sort_order, created_at, updated_at) \
                 VALUES ('category-risk', 'custom_groups', NULL, 'Risk Category', 'risk_category', '#000000', NULL, 0, \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert custom group category");
            diesel::sql_query(
                "INSERT INTO asset_taxonomy_assignments \
                 (id, asset_id, taxonomy_id, category_id, weight, source, created_at, updated_at) \
                 VALUES ('assignment-risk', 'asset-supporting-table', 'custom_groups', 'category-risk', 10000, 'manual', \
                         '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert asset taxonomy assignment");
        }

        let summary = repo
            .get_local_sync_overwrite_risk_summary()
            .expect("overwrite risk summary");
        assert_eq!(summary.total_rows, 20);
        for expected_table in [
            "accounts",
            "goals",
            "quotes",
            "import_templates",
            "contribution_limits",
            "ai_threads",
            "market_data_custom_providers",
            "taxonomies",
            "taxonomy_categories",
        ] {
            assert!(
                summary
                    .non_empty_tables
                    .iter()
                    .any(|row| row.table == expected_table && row.rows >= 1),
                "expected {expected_table} to count toward overwrite risk"
            );
        }
    }

    #[tokio::test]
    async fn overwrite_risk_summary_protects_zero_account_edits_templates_patches_and_pruned_metadata(
    ) {
        let check_single = |setup_sql: &str, label: &str| {
            let (pool, writer, _dir) = setup_db();
            let repo = AppSyncRepository::new(pool.clone(), writer);
            assert_eq!(
                repo.get_local_sync_overwrite_risk_summary()
                    .expect("clean db")
                    .total_rows,
                0,
                "fresh db must start at 0 before {label}"
            );
            {
                let mut conn = get_connection(&pool).expect("conn");
                conn.batch_execute(setup_sql).expect(label);
            }
            let summary = repo
                .get_local_sync_overwrite_risk_summary()
                .expect("after single edit");
            assert!(
                summary.total_rows > 0,
                "expected {label} alone to trigger receiver protection"
            );
        };

        check_single(
            "INSERT INTO import_templates (id, name, scope, kind, source_system, config_version, config, created_at, updated_at) \
             VALUES ('user-tmpl-1', 'My CSV', 'USER', 'CSV_ACTIVITY', '', 1, '{}', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            "single user import template",
        );
        check_single(
            "UPDATE app_settings SET setting_value = 'false' WHERE setting_key = 'spending.enabled'",
            "disabling spending setting",
        );
        check_single(
            "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) \
             VALUES ('payee-1', 'Coffee Shop', 'coffee shop', '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z')",
            "standalone payee",
        );
        check_single(
            "INSERT INTO sync_entity_metadata (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq) \
             VALUES ('spending_event_type', '255600dc-c2a3-47e0-979d-a602c21fc337', 'evt-pruned-del', '2026-03-01T00:00:00Z', 'delete', 5)",
            "previously synced deletion metadata after outbox pruning",
        );
        check_single(
            "INSERT INTO sync_pending_broker_patches (entity_id, event_id, payload, client_timestamp, seq, op, created_at) \
             VALUES ('broker-act-1', 'evt-patch-1', '{}', '2026-03-01T00:00:00Z', 1, 'update', '2026-03-01T00:00:00Z')",
            "deferred broker patch",
        );
        check_single(
            "UPDATE taxonomy_categories SET name = 'Groceries Renamed', updated_at = '2026-03-01T00:05:00Z' \
             WHERE taxonomy_id = 'spending_categories' AND id = 'cat_food'",
            "renamed built-in category",
        );
    }

    #[tokio::test]
    async fn restore_guard_aborts_on_intervening_edits_and_ignores_background_noise() {
        let (sender_pool, sender_writer, _sender_dir) = setup_db();
        let sender_repo = AppSyncRepository::new(sender_pool.clone(), sender_writer);
        {
            let mut conn = get_connection(&sender_pool).expect("sender conn");
            insert_account_for_test(&mut conn, "sender-acc-1").expect("sender acc");
        }
        let snapshot_bytes = sender_repo
            .export_snapshot_sqlite_image(vec!["accounts".to_string()])
            .await
            .expect("export sender snapshot");
        let dir = tempdir().expect("tempdir");
        let snapshot_path = dir.path().join("guarded.db");
        std::fs::write(&snapshot_path, snapshot_bytes).expect("write snapshot");

        let (recv_pool, recv_writer, _recv_dir) = setup_db();
        let recv_repo = AppSyncRepository::new(recv_pool.clone(), recv_writer);
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            insert_account_for_test(&mut conn, "recv-acc-1").expect("recv acc");
            insert_asset_kind_for_test(&mut conn, "recv-asset-1", "INVESTMENT")
                .expect("recv asset");
            insert_broker_import_run_for_test(&mut conn, "recv-run-1", "recv-acc-1")
                .expect("recv run");
            insert_activity_for_snapshot_filter_test(
                &mut conn,
                "recv-broker-act-1",
                "recv-acc-1",
                "SNAPTRADE",
                Some("recv-run-1"),
                Some("src-1"),
                0,
            )
            .expect("recv broker act");
        }

        let guard = recv_repo
            .get_local_restore_guard()
            .expect("initial restore guard");
        assert!(guard.local_rows > 0);

        // Background provider quote + derived CALCULATED holdings projection +
        // sent outbox pruning + engine state update must NOT invalidate the
        // captured revision.
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            conn.batch_execute(
                "INSERT INTO quotes (id, asset_id, day, source, open, high, low, close, adjclose, volume, currency, notes, created_at, timestamp) \
                 VALUES ('bg-q', 'recv-asset-1', '2026-03-01', 'YAHOO', NULL, NULL, NULL, '101.10', NULL, NULL, 'USD', NULL, '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z');
                 INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source) \
                 VALUES ('calc-snap-1', 'recv-acc-1', '2026-03-01', 'USD', '{}', '{}', '0', '0', '2026-03-01T00:00:00Z', '0', '0', '0', 'CALCULATED');
                 INSERT INTO snapshot_positions (snapshot_id, asset_id, quantity, average_cost, total_cost_basis, currency, inception_date, is_alternative, contract_multiplier, created_at, last_updated) \
                 VALUES ('calc-snap-1', 'recv-asset-1', '1', '1', '1', 'USD', '2026-03-01T00:00:00Z', 0, '1', '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z');
                 INSERT INTO sync_outbox (event_id, entity, entity_id, op, client_timestamp, payload, payload_key_version, sent, status, retry_count, next_retry_at, last_error, last_error_code, device_id, created_at) \
                 VALUES ('sent-evt-1', 'goal', 'g-sent', 'create', '2026-02-01T00:00:00Z', '{}', 1, 1, 'sent', 0, NULL, NULL, NULL, 'dev-recv', '2026-02-01T00:00:00Z');
                 UPDATE sync_engine_state SET last_pull_at = '2026-03-01T00:00:00Z' WHERE id = 1;",
            )
            .expect("background writes");
        }
        let guard_after_bg = recv_repo
            .get_local_restore_guard()
            .expect("guard after background writes");
        assert_eq!(guard_after_bg.revision, guard.revision);

        // Pruning old sent outbox rows and rewriting CALCULATED snapshots must also
        // leave the captured revision unchanged.
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            conn.batch_execute(
                "DELETE FROM sync_outbox WHERE event_id = 'sent-evt-1';
                 DELETE FROM snapshot_positions WHERE snapshot_id = 'calc-snap-1';
                 DELETE FROM holdings_snapshots WHERE id = 'calc-snap-1';",
            )
            .expect("background prune and projection clear");
        }
        let guard_after_prune = recv_repo
            .get_local_restore_guard()
            .expect("guard after background prune");
        assert_eq!(guard_after_prune.revision, guard.revision);

        // 1. A broker activity annotation (which bypasses sync_outbox) MUST invalidate the guard
        // and leave local accounts untouched.
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            conn.batch_execute(
                "INSERT INTO activity_taxonomy_assignments \
                 (id, activity_id, taxonomy_id, category_id, weight, source, created_at, updated_at) \
                 VALUES ('ann-1', 'recv-broker-act-1', 'spending_categories', 'cat_food', 10000, 'manual', \
                         '2026-03-01T00:00:00Z', '2026-03-01T00:00:00Z')",
            )
            .expect("insert broker annotation");
        }
        let outcome = recv_repo
            .restore_snapshot_tables_from_file_guarded(
                snapshot_path.to_string_lossy().to_string(),
                vec!["accounts".to_string()],
                10,
                "dev-recv".to_string(),
                Some(1),
                Some(1),
                Some(guard.revision.clone()),
            )
            .await
            .expect("guarded restore returns LocalDataChanged");
        assert_eq!(outcome, SnapshotRestoreOutcome::LocalDataChanged);

        // 2. Outbox prune + new row reusing rowid=1 MUST also change revision.
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "g-1",
                    SyncOperation::Create,
                    serde_json::json!({"id": "g-1"}),
                ),
            )
            .expect("insert outbox 1");
        }
        let guard_outbox_1 = recv_repo.get_local_restore_guard().expect("guard outbox 1");
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            diesel::delete(sync_outbox::table)
                .execute(&mut conn)
                .expect("prune outbox");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "g-2",
                    SyncOperation::Create,
                    serde_json::json!({"id": "g-2"}),
                ),
            )
            .expect("insert outbox 2 reusing rowid 1");
        }
        let guard_outbox_2 = recv_repo.get_local_restore_guard().expect("guard outbox 2");
        assert_ne!(guard_outbox_1.revision, guard_outbox_2.revision);

        // 3. Passing the current revision succeeds and commits atomically.
        let outcome_ok = recv_repo
            .restore_snapshot_tables_from_file_guarded(
                snapshot_path.to_string_lossy().to_string(),
                vec!["accounts".to_string()],
                10,
                "dev-recv".to_string(),
                Some(1),
                Some(1),
                Some(guard_outbox_2.revision),
            )
            .await
            .expect("guarded restore with fresh revision succeeds");
        assert_eq!(outcome_ok, SnapshotRestoreOutcome::Restored);
    }

    #[tokio::test]
    async fn is_recovery_restore_distinguishes_first_setup_stale_cursor_and_legacy_profiles() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        // Brand-new profile: first setup.
        assert!(!repo
            .is_recovery_restore("dev-1")
            .expect("fresh device is first setup"));

        // Re-paired profile with explicit portfolio_sync_enabled='true' and cleared bootstrap:
        // still first setup (canceling should turn sync back off).
        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("set explicit true");
        repo.mark_device_trusted_awaiting_bootstrap("dev-1".to_string(), Some(2))
            .await
            .expect("mark awaiting bootstrap");
        assert!(!repo
            .is_recovery_restore("dev-1")
            .expect("explicit awaiting bootstrap is first setup"));

        // Stale cursor detected -> recovery.
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "UPDATE sync_engine_state SET last_cycle_status = 'stale_cursor' WHERE id = 1",
            )
            .execute(&mut conn)
            .expect("mark stale_cursor");
        }
        assert!(repo
            .is_recovery_restore("dev-1")
            .expect("stale cursor is recovery"));

        // Re-pairing after a prior stale_cursor clears the stale status so turning
        // Device Sync back on afterwards is treated as first setup again.
        repo.prepare_local_state_for_re_pair()
            .await
            .expect("prepare re-pair");
        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("enable sync after re-pair");
        assert!(!repo
            .is_recovery_restore("dev-1")
            .expect("post re-pair setup is first setup, not recovery"));

        // Recoverable trust reset while portfolio sync is enabled marks recovery so
        // cancelling the post-reset restore preserves enabled portfolio sync.
        repo.reset_local_sync_session_for_trusted_epoch("dev-1".to_string(), 3)
            .await
            .expect("recoverable trust reset");
        assert!(repo
            .is_recovery_restore("dev-1")
            .expect("recoverable trust reset with enabled sync is recovery"));

        // Legacy profile (no explicit portfolio_sync_enabled, cursor > 0, no last_bootstrap_at) -> recovery,
        // and remains recovery even after explicit portfolio_sync_enabled = true is materialized.
        let (legacy_pool, legacy_writer, _legacy_dir) = setup_db();
        let legacy_repo = AppSyncRepository::new(legacy_pool.clone(), legacy_writer);
        {
            let mut conn = get_connection(&legacy_pool).expect("legacy conn");
            diesel::sql_query("UPDATE sync_cursor SET cursor = 25 WHERE id = 1")
                .execute(&mut conn)
                .expect("set legacy cursor");
        }
        assert!(legacy_repo
            .is_recovery_restore("legacy-dev")
            .expect("legacy cursor > 0 is recovery"));
        legacy_repo
            .set_portfolio_sync_enabled(true)
            .await
            .expect("materialize explicit sync consent on legacy profile");
        assert!(legacy_repo
            .is_recovery_restore("legacy-dev")
            .expect("legacy profile stays recovery after explicit consent is set"));
    }

    #[tokio::test]
    async fn deleted_seeded_category_still_requires_consent_after_sync_session_resets() {
        use crate::taxonomies::TaxonomyRepository;
        use wealthfolio_core::taxonomies::TaxonomyRepositoryTrait;

        for recoverable in [false, true] {
            let (pool, writer, _dir) = setup_db();
            let repo = AppSyncRepository::new(pool.clone(), writer.clone());
            let taxonomies = TaxonomyRepository::new(pool.clone(), writer);

            // Delete a built-in income category on an otherwise empty 0-account profile.
            taxonomies
                .delete_category("income_sources", "cat_income_gifts")
                .await
                .expect("delete built-in income category");
            assert!(
                repo.get_local_sync_overwrite_risk_summary()
                    .expect("risk before reset")
                    .total_rows
                    > 0
            );

            if recoverable {
                repo.reset_local_sync_session_for_trusted_epoch("dev-reset".to_string(), 2)
                    .await
                    .expect("recoverable trust reset");
            } else {
                repo.reset_local_sync_session()
                    .await
                    .expect("ordinary sync session reset");
            }

            assert!(
                repo.get_local_sync_overwrite_risk_summary()
                    .expect("risk after reset")
                    .total_rows
                    > 0,
                "deleted built-in category must still require consent after reset (recoverable={recoverable})"
            );
        }
    }

    #[tokio::test]
    async fn provider_backed_fx_pair_added_by_user_requires_consent_and_invalidates_revision() {
        use crate::fx::FxRepository;
        use rust_decimal::Decimal;
        use std::sync::Arc;
        use wealthfolio_core::fx::{FxService, FxServiceTrait, NewExchangeRate};

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        let fx_service = FxService::new(Arc::new(FxRepository::new(pool, writer)));

        let before = repo.get_local_restore_guard().expect("fresh restore guard");
        assert_eq!(before.local_rows, 0);

        fx_service
            .add_exchange_rate(NewExchangeRate {
                from_currency: "USD".to_string(),
                to_currency: "CAD".to_string(),
                rate: Decimal::ONE,
                source: "ALPHA_VANTAGE".to_string(),
            })
            .await
            .expect("add provider-backed exchange rate");

        let after = repo
            .get_local_restore_guard()
            .expect("restore guard after user-added FX pair");
        assert!(after.local_rows > 0);
        assert_ne!(after.revision, before.revision);
    }

    #[tokio::test]
    async fn seeded_editable_defaults_survive_restore_and_preserve_deletions() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }
        #[derive(diesel::QueryableByName)]
        struct TextRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            val: String,
        }

        let (sender_pool, sender_writer, _sender_dir) = setup_db();
        let sender_repo = AppSyncRepository::new(sender_pool.clone(), sender_writer);
        {
            let mut conn = get_connection(&sender_pool).expect("sender conn");
            // Edit/delete a built-in budget group, built-in event type, add preset rule deletion,
            // and disable spending.enabled.
            conn.batch_execute(
                "DELETE FROM budget_groups WHERE key = 'wants';
                 UPDATE budget_groups SET name = 'Core Needs', updated_at = '2026-03-01T00:00:00Z' WHERE key = 'needs';
                 DELETE FROM spending_event_types WHERE key = 'holiday';
                 UPDATE spending_event_types SET name = 'Trips', updated_at = '2026-03-01T00:00:00Z' WHERE key = 'travel';
                 INSERT INTO spending_preset_rule_deletions (preset_id, preset_rule_key, rule_id, deleted_at)
                 VALUES ('default', 'coffee', 'rule-coffee-1', '2026-03-01T00:00:00Z');
                 UPDATE app_settings SET setting_value = 'false' WHERE setting_key = 'spending.enabled';",
            )
            .expect("mutate sender seeded defaults");
        }

        let tables = vec![
            "app_settings".to_string(),
            "budget_groups".to_string(),
            "spending_event_types".to_string(),
            "spending_categorization_rules".to_string(),
            "spending_preset_rule_deletions".to_string(),
            "taxonomy_categories".to_string(),
            "budget_group_assignments".to_string(),
        ];
        let payload = sender_repo
            .export_snapshot_sqlite_image(tables.clone())
            .await
            .expect("export seeded defaults snapshot");
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("seeded-defaults.db");
        std::fs::write(&path, payload).expect("write snapshot");

        let (recv_pool, recv_writer, _recv_dir) = setup_db();
        let recv_repo = AppSyncRepository::new(recv_pool.clone(), recv_writer);

        // Restore twice to verify idempotency and no resurrection of deleted defaults.
        for seq in [50_i64, 51_i64] {
            recv_repo
                .restore_snapshot_tables_from_file(
                    path.to_string_lossy().to_string(),
                    tables.clone(),
                    seq,
                    "dev-seeded".to_string(),
                    Some(1),
                )
                .await
                .expect("restore seeded defaults");
        }

        let mut recv_conn = get_connection(&recv_pool).expect("recv conn");
        let deleted_wants: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM budget_groups WHERE key = 'wants'")
                .get_result(&mut recv_conn)
                .expect("wants count");
        assert_eq!(deleted_wants.c, 0);
        let renamed_needs: TextRow =
            diesel::sql_query("SELECT name AS val FROM budget_groups WHERE key = 'needs'")
                .get_result(&mut recv_conn)
                .expect("needs name");
        assert_eq!(renamed_needs.val, "Core Needs");

        let deleted_holiday: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM spending_event_types WHERE key = 'holiday'",
        )
        .get_result(&mut recv_conn)
        .expect("holiday count");
        assert_eq!(deleted_holiday.c, 0);
        let renamed_travel: TextRow =
            diesel::sql_query("SELECT name AS val FROM spending_event_types WHERE key = 'travel'")
                .get_result(&mut recv_conn)
                .expect("travel name");
        assert_eq!(renamed_travel.val, "Trips");

        let preset_del: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM spending_preset_rule_deletions WHERE preset_id = 'default' AND preset_rule_key = 'coffee'",
        )
        .get_result(&mut recv_conn)
        .expect("preset deletion count");
        assert_eq!(preset_del.c, 1);

        let spending_enabled: TextRow = diesel::sql_query(
            "SELECT setting_value AS val FROM app_settings WHERE setting_key = 'spending.enabled'",
        )
        .get_result(&mut recv_conn)
        .expect("spending.enabled");
        assert_eq!(spending_enabled.val, "false");
    }

    #[tokio::test]
    async fn ok_cycle_outcome_clears_previous_engine_error() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        repo.mark_engine_error("pull failed".to_string())
            .await
            .expect("mark error");

        let status_before = repo.get_engine_status().expect("status before");
        assert!(
            status_before.last_error.is_some(),
            "expected previous error to be set"
        );
        assert!(
            status_before.consecutive_failures > 0,
            "expected previous failure count to be > 0"
        );

        repo.mark_cycle_outcome("ok".to_string(), 7, None)
            .await
            .expect("mark ok");

        let status_after = repo.get_engine_status().expect("status after");
        assert_eq!(
            status_after.last_error, None,
            "ok outcome should clear stale last_error"
        );
        assert_eq!(
            status_after.consecutive_failures, 0,
            "ok outcome should reset failure counter"
        );
        assert_eq!(
            status_after.last_cycle_status.as_deref(),
            Some("ok"),
            "status should record successful cycle"
        );
    }

    #[tokio::test]
    async fn snapshot_restore_handles_source_with_extra_columns() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_assets_extra_column("asset-extra-column");

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["assets".to_string()],
            19,
            "device-1".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot with extra source columns");

        assert_eq!(count_asset_rows(&pool, "asset-extra-column"), 1);
        assert_eq!(repo.get_cursor().expect("cursor"), 19);
    }

    #[tokio::test]
    async fn snapshot_restore_resets_sync_control_state() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let (snapshot_path, _snapshot_dir) = create_snapshot_db_with_account("acc-reset-state");

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-local-dirty",
                    SyncOperation::Update,
                    serde_json::json!({ "id": "acc-local-dirty", "name": "dirty" }),
                ),
            )
            .expect("write outbox");
        }
        repo.upsert_entity_metadata(SyncEntityMetadata {
            entity: SyncEntity::Account,
            entity_id: "acc-local-dirty".to_string(),
            last_event_id: "evt-local".to_string(),
            last_client_timestamp: chrono::Utc::now().to_rfc3339(),
            last_op: SyncOperation::Update,
            last_seq: 123,
        })
        .await
        .expect("upsert metadata");
        repo.mark_applied_event(
            "evt-applied-local".to_string(),
            124,
            SyncEntity::Account,
            "acc-local-dirty".to_string(),
        )
        .await
        .expect("mark applied");

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["accounts".to_string()],
            200,
            "device-1".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        let mut conn = get_connection(&pool).expect("conn");
        let outbox_count: i64 = sync_outbox::table
            .select(count_star())
            .first(&mut conn)
            .expect("count outbox");
        let metadata_count: i64 = sync_entity_metadata::table
            .select(count_star())
            .first(&mut conn)
            .expect("count metadata");
        let applied_count: i64 = sync_applied_events::table
            .select(count_star())
            .first(&mut conn)
            .expect("count applied");

        assert_eq!(outbox_count, 0);
        assert_eq!(metadata_count, 0);
        assert_eq!(applied_count, 0);
    }

    #[tokio::test]
    async fn connect_rebind_detaches_brokers_and_preserves_financial_accounts() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).unwrap();
            insert_account_for_test(&mut conn, "keep").unwrap();
            diesel::sql_query("UPDATE accounts SET provider='SNAPTRADE', provider_account_id='old-cloud-account' WHERE id='keep'").execute(&mut conn).unwrap();
        }
        {
            let mut conn = get_connection(&pool).unwrap();
            diesel::sql_query("CREATE TRIGGER fail_rebind BEFORE INSERT ON sync_cursor BEGIN SELECT RAISE(ABORT, 'test cleanup failure'); END").execute(&mut conn).unwrap();
        }
        assert!(repo.clear_connect_binding_state().await.is_err());
        {
            let mut conn = get_connection(&pool).unwrap();
            use crate::schema::accounts;
            let provider: Option<String> = accounts::table
                .select(accounts::provider)
                .filter(accounts::id.eq("keep"))
                .first(&mut conn)
                .unwrap();
            assert_eq!(provider.as_deref(), Some("SNAPTRADE"));
            diesel::sql_query("DROP TRIGGER fail_rebind")
                .execute(&mut conn)
                .unwrap();
        }
        repo.clear_connect_binding_state().await.unwrap();
        let mut conn = get_connection(&pool).unwrap();
        use crate::schema::accounts;
        let (id, provider, provider_id): (String, Option<String>, Option<String>) = accounts::table
            .select((
                accounts::id,
                accounts::provider,
                accounts::provider_account_id,
            ))
            .filter(accounts::id.eq("keep"))
            .first(&mut conn)
            .unwrap();
        assert_eq!(id, "keep");
        assert_eq!((provider, provider_id), (None, None));
        assert_eq!(
            sync_outbox::table
                .count()
                .get_result::<i64>(&mut conn)
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn reset_local_sync_session_for_trusted_epoch_preserves_consent_and_keeps_bootstrap_pending(
    ) {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("enable portfolio sync");
        repo.reset_and_mark_bootstrap_complete("device-1".to_string(), Some(2))
            .await
            .expect("complete bootstrap");
        repo.set_cursor(25).await.expect("set cursor");
        assert!(repo.is_portfolio_sync_enabled().expect("consent"));
        assert!(!repo.needs_bootstrap("device-1").expect("bootstrapped"));

        repo.reset_local_sync_session_for_trusted_epoch("device-1".to_string(), 3)
            .await
            .expect("reset preserving consent");

        assert!(
            repo.is_portfolio_sync_enabled().expect("consent preserved"),
            "recoverable trust reset must preserve portfolio_sync_enabled consent"
        );
        assert!(
            repo.needs_bootstrap("device-1").expect("bootstrap pending"),
            "recoverable trust reset must leave bootstrap pending for the new epoch"
        );
        let status = repo.get_engine_status().expect("engine status");
        assert_eq!(status.cursor, 0);
        let mut conn = get_connection(&pool).expect("conn");
        let cfg: SyncDeviceConfigDB = sync_device_config::table
            .filter(sync_device_config::device_id.eq("device-1"))
            .first(&mut conn)
            .expect("device config row");
        assert_eq!(cfg.key_version, Some(3));
        assert_eq!(cfg.trust_state, "trusted");
        assert!(cfg.last_bootstrap_at.is_none());
    }

    #[tokio::test]
    async fn reset_local_sync_session_for_trusted_epoch_preserves_inferred_legacy_consent() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        // Simulate a pre-B1 installation: no explicit portfolio_sync_enabled row,
        // consent is inferred from existing bootstrap/cursor progress.
        repo.reset_and_mark_bootstrap_complete("device-legacy".to_string(), Some(1))
            .await
            .expect("complete bootstrap");
        repo.set_cursor(12).await.expect("set cursor");
        assert!(repo
            .is_portfolio_sync_enabled()
            .expect("legacy consent inferred"));

        repo.reset_local_sync_session_for_trusted_epoch("device-legacy".to_string(), 2)
            .await
            .expect("reset preserving inferred consent");

        assert!(
            repo.is_portfolio_sync_enabled()
                .expect("inferred consent preserved"),
            "recoverable trust reset must preserve inferred consent on upgraded installations"
        );
        assert!(repo
            .needs_bootstrap("device-legacy")
            .expect("bootstrap pending"));
    }

    #[tokio::test]
    async fn reset_local_sync_session_clears_control_plane_and_zeroes_cursors() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-keep").expect("insert account");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-dirty",
                    SyncOperation::Update,
                    serde_json::json!({ "id": "acc-dirty", "name": "dirty" }),
                ),
            )
            .expect("insert outbox");
        }

        repo.upsert_entity_metadata(SyncEntityMetadata {
            entity: SyncEntity::Account,
            entity_id: "acc-dirty".to_string(),
            last_event_id: "evt-dirty".to_string(),
            last_client_timestamp: chrono::Utc::now().to_rfc3339(),
            last_op: SyncOperation::Update,
            last_seq: 42,
        })
        .await
        .expect("upsert metadata");
        repo.mark_applied_event(
            "evt-applied".to_string(),
            43,
            SyncEntity::Account,
            "acc-dirty".to_string(),
        )
        .await
        .expect("mark applied");
        repo.upsert_device_config("device-1".to_string(), Some(3), "trusted".to_string())
            .await
            .expect("upsert device config");
        repo.set_cursor(15).await.expect("set cursor");
        repo.mark_engine_error("sync failed".to_string())
            .await
            .expect("mark engine error");

        repo.reset_local_sync_session()
            .await
            .expect("reset local sync session");

        let mut conn = get_connection(&pool).expect("conn");
        let outbox_count: i64 = sync_outbox::table
            .select(count_star())
            .first(&mut conn)
            .expect("count outbox");
        let metadata_count: i64 = sync_entity_metadata::table
            .select(count_star())
            .first(&mut conn)
            .expect("count metadata");
        let applied_count: i64 = sync_applied_events::table
            .select(count_star())
            .first(&mut conn)
            .expect("count applied");
        let device_config_count: i64 = sync_device_config::table
            .select(count_star())
            .first(&mut conn)
            .expect("count device config");

        assert_eq!(outbox_count, 0);
        assert_eq!(metadata_count, 0);
        assert_eq!(applied_count, 0);
        assert_eq!(device_config_count, 0);
        assert_eq!(
            count_account_rows(&pool, "acc-keep"),
            1,
            "app data must remain"
        );
        assert_eq!(repo.get_cursor().expect("cursor"), 0);

        let status = repo.get_engine_status().expect("engine status");
        assert_eq!(status.last_error, None);
        assert_eq!(status.last_cycle_status, None);
    }

    #[tokio::test]
    async fn reset_and_mark_bootstrap_complete_recreates_current_device_config() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        repo.set_cursor(21).await.expect("set cursor");
        repo.upsert_device_config("old-device".to_string(), Some(2), "trusted".to_string())
            .await
            .expect("upsert old device config");

        repo.reset_and_mark_bootstrap_complete("device-9".to_string(), Some(7))
            .await
            .expect("mark bootstrap complete");

        let mut conn = get_connection(&pool).expect("conn");
        let configs = sync_device_config::table
            .load::<SyncDeviceConfigDB>(&mut conn)
            .expect("load device configs");
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].device_id, "device-9");
        assert_eq!(configs[0].key_version, Some(7));
        assert_eq!(configs[0].trust_state, "trusted");
        assert!(configs[0].last_bootstrap_at.is_some());

        assert_eq!(repo.get_cursor().expect("cursor"), 0);
        assert!(
            !repo.needs_bootstrap("device-9").expect("needs bootstrap"),
            "bootstrap should be marked complete for the current device"
        );
    }

    #[tokio::test]
    async fn portfolio_generation_persists_across_cursor_updates_and_exports_atomically() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        assert_eq!(repo.get_portfolio_generation().expect("initial gen"), None);

        repo.set_cursor(42).await.expect("set cursor");
        repo.set_portfolio_generation(Some(3))
            .await
            .expect("set generation");
        assert_eq!(repo.get_cursor().expect("cursor preserved"), 42);
        assert_eq!(
            repo.get_portfolio_generation().expect("gen persisted"),
            Some(3)
        );

        // Subsequent cursor advancement must preserve portfolio_generation.
        repo.set_cursor(88).await.expect("advance cursor");
        assert_eq!(repo.get_cursor().expect("cursor advanced"), 88);
        assert_eq!(
            repo.get_portfolio_generation()
                .expect("gen preserved across set_cursor"),
            Some(3)
        );

        // Snapshot export must read cursor and generation atomically.
        let (bytes, exported_cursor, exported_gen) = repo
            .export_snapshot_sqlite_image_with_cursor_and_generation(Vec::new())
            .await
            .expect("export snapshot");
        assert!(!bytes.is_empty());
        assert_eq!(exported_cursor, 88);
        assert_eq!(exported_gen, Some(3));

        // Portfolio reset records the new authoritative generation and zeroes cursor.
        repo.reset_and_mark_bootstrap_complete_with_generation(
            "device-9".to_string(),
            Some(2),
            Some(4),
        )
        .await
        .expect("reset with generation");
        assert_eq!(repo.get_cursor().expect("cursor zeroed"), 0);
        assert_eq!(
            repo.get_portfolio_generation()
                .expect("new generation recorded"),
            Some(4)
        );

        // Snapshot replace with a known generation records that generation atomically
        // with the restored cursor so a concurrent peer reset is fenced on the next cycle.
        let snap_path = _dir.path().join("gen_test_snapshot.db");
        std::fs::write(&snap_path, &bytes).expect("write snapshot file");
        repo.restore_snapshot_tables_from_file_with_generation(
            snap_path.to_string_lossy().to_string(),
            Vec::new(),
            12,
            "device-9".to_string(),
            Some(2),
            Some(5),
        )
        .await
        .expect("apply snapshot replace with generation");
        assert_eq!(repo.get_cursor().expect("cursor restored"), 12);
        assert_eq!(
            repo.get_portfolio_generation()
                .expect("generation persisted after replace"),
            Some(5)
        );

        // Snapshot replace without a known generation clears local generation.
        let snap_path_2 = _dir.path().join("gen_test_snapshot_2.db");
        std::fs::write(&snap_path_2, &bytes).expect("write second snapshot file");
        repo.restore_snapshot_tables_from_file(
            snap_path_2.to_string_lossy().to_string(),
            Vec::new(),
            15,
            "device-9".to_string(),
            Some(2),
        )
        .await
        .expect("apply snapshot replace without generation");
        assert_eq!(repo.get_cursor().expect("cursor restored"), 15);
        assert_eq!(
            repo.get_portfolio_generation()
                .expect("generation cleared after replace"),
            None
        );
    }

    #[tokio::test]
    async fn next_outbox_retry_at_only_considers_unsent_pending_rows() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer.clone());
        assert_eq!(repo.next_outbox_retry_at().expect("empty outbox"), None);

        let now = Utc::now();
        let earliest = (now + Duration::seconds(40)).to_rfc3339();
        let later = (now + Duration::seconds(80)).to_rfc3339();
        let rows = [
            ("later", SyncOutboxStatus::Pending, 0, Some(later.clone())),
            (
                "earliest",
                SyncOutboxStatus::Pending,
                0,
                Some(earliest.clone()),
            ),
            ("ready", SyncOutboxStatus::Pending, 0, None),
            ("dead", SyncOutboxStatus::Dead, 0, Some(now.to_rfc3339())),
            ("sent", SyncOutboxStatus::Sent, 1, Some(now.to_rfc3339())),
            (
                "marked-sent",
                SyncOutboxStatus::Pending,
                1,
                Some(now.to_rfc3339()),
            ),
        ];
        writer
            .exec(move |conn| {
                for (event_id, status, sent, retry_at) in rows {
                    let mut request = OutboxWriteRequest::new(
                        SyncEntity::Account,
                        event_id,
                        SyncOperation::Update,
                        serde_json::json!({ "id": event_id }),
                    );
                    request.event_id = Some(event_id.to_string());
                    insert_outbox_event(conn, request)?;
                    diesel::update(sync_outbox::table.find(event_id))
                        .set((
                            sync_outbox::status.eq(enum_to_db(&status)?),
                            sync_outbox::sent.eq(sent),
                            sync_outbox::next_retry_at.eq(retry_at),
                        ))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }
                Ok(())
            })
            .await
            .expect("insert outbox rows");

        assert_eq!(repo.list_pending_outbox(10).expect("ready rows").len(), 1);
        assert_eq!(
            repo.next_outbox_retry_at().expect("earliest retry"),
            Some(earliest)
        );
        repo.mark_outbox_sent(vec!["earliest".to_string()])
            .await
            .expect("sent row");
        assert_eq!(
            repo.next_outbox_retry_at().expect("remaining retry"),
            Some(later)
        );
        repo.mark_outbox_dead(vec!["later".to_string()], None, None)
            .await
            .expect("dead row");
        assert_eq!(
            repo.next_outbox_retry_at().expect("no remaining retry"),
            None
        );
    }

    #[tokio::test]
    async fn outbox_uses_trusted_device_key_version_by_default() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer.clone());

        repo.upsert_device_config("device-1".to_string(), Some(3), "trusted".to_string())
            .await
            .expect("upsert device config");

        writer
            .exec(|conn| {
                insert_outbox_event(
                    conn,
                    OutboxWriteRequest::new(
                        SyncEntity::Account,
                        "acc-key-version",
                        SyncOperation::Create,
                        serde_json::json!({ "id": "acc-key-version" }),
                    ),
                )?;
                Ok(())
            })
            .await
            .expect("write outbox");

        let pending = repo.list_pending_outbox(10).expect("list pending");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].payload_key_version, 3);
    }

    #[tokio::test]
    async fn local_outbox_metadata_preserves_remote_last_seq() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer.clone());

        repo.upsert_entity_metadata(SyncEntityMetadata {
            entity: SyncEntity::Account,
            entity_id: "acc-seq-preserve".to_string(),
            last_event_id: "evt-remote".to_string(),
            last_client_timestamp: "2026-02-12T00:00:00Z".to_string(),
            last_op: SyncOperation::Update,
            last_seq: 123,
        })
        .await
        .expect("seed remote metadata");

        writer
            .exec(|conn| {
                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-seq-preserve",
                    SyncOperation::Update,
                    serde_json::json!({ "id": "acc-seq-preserve" }),
                );
                request.event_id = Some("evt-local".to_string());
                request.client_timestamp = "2026-02-12T00:00:01Z".to_string();
                insert_outbox_event(conn, request)?;
                Ok(())
            })
            .await
            .expect("write local outbox");

        let metadata = repo
            .get_entity_metadata(SyncEntity::Account, "acc-seq-preserve")
            .expect("load metadata")
            .expect("metadata exists");
        assert_eq!(metadata.last_event_id, "evt-local");
        assert_eq!(metadata.last_seq, 123);
    }

    async fn insert_outbox_row_for_prune_test(
        repo: &AppSyncRepository,
        writer: &WriteHandle,
        event_id: &str,
        status: SyncOutboxStatus,
        created_at: chrono::DateTime<Utc>,
    ) {
        let event_id_value = event_id.to_string();
        writer
            .exec(move |conn| {
                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Account,
                    format!("019cb093-06a8-7534-8677-{}", &event_id_value[0..12]),
                    SyncOperation::Update,
                    serde_json::json!({ "id": event_id_value }),
                );
                request.event_id = Some(event_id_value.clone());
                insert_outbox_event(conn, request)?;
                diesel::update(sync_outbox::table.find(event_id_value))
                    .set((
                        sync_outbox::status.eq(enum_to_db(&status)?),
                        sync_outbox::sent.eq(if status == SyncOutboxStatus::Sent {
                            1
                        } else {
                            0
                        }),
                        sync_outbox::created_at.eq(created_at.to_rfc3339()),
                    ))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
            .expect("insert prune test outbox row");

        assert!(
            repo.list_pending_outbox(100).is_ok(),
            "repo remains usable after prune test insert"
        );
    }

    #[tokio::test]
    async fn prune_sync_outbox_deletes_only_old_sent_and_dead_rows() {
        let (_pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(_pool, writer.clone());
        let now = Utc::now();

        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "sent-old-0001",
            SyncOutboxStatus::Sent,
            now - chrono::Duration::days(8),
        )
        .await;
        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "sent-new-0001",
            SyncOutboxStatus::Sent,
            now - chrono::Duration::days(6),
        )
        .await;
        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "dead-old-0001",
            SyncOutboxStatus::Dead,
            now - chrono::Duration::days(31),
        )
        .await;
        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "dead-new-0001",
            SyncOutboxStatus::Dead,
            now - chrono::Duration::days(29),
        )
        .await;
        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "pending-old1",
            SyncOutboxStatus::Pending,
            now - chrono::Duration::days(90),
        )
        .await;

        // Unresolved dead rows are preserved until explicitly dismissed; mark one dismissed.
        insert_outbox_row_for_prune_test(
            &repo,
            &writer,
            "dead-dis-0001",
            SyncOutboxStatus::Dead,
            now - chrono::Duration::days(31),
        )
        .await;
        writer
            .exec(|conn| {
                diesel::update(sync_outbox::table.find("dead-dis-0001"))
                    .set(sync_outbox::last_error_code.eq(Some("dismissed".to_string())))
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
            .expect("mark dismissed");

        let deleted = repo
            .prune_sync_outbox(
                now - chrono::Duration::days(7),
                now - chrono::Duration::days(30),
            )
            .await
            .expect("prune sync outbox");

        assert_eq!(deleted, 2);

        let mut conn = get_connection(&repo.pool).expect("conn");
        let remaining_ids = sync_outbox::table
            .select(sync_outbox::event_id)
            .order(sync_outbox::event_id.asc())
            .load::<String>(&mut conn)
            .expect("remaining ids");
        assert_eq!(
            remaining_ids,
            vec![
                "dead-new-0001".to_string(),
                "dead-old-0001".to_string(),
                "pending-old1".to_string(),
                "sent-new-0001".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn local_outbox_bumps_causal_timestamp_monotonically() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        let entity_id = "019cb093-06a8-7534-8677-111111111111".to_string();

        // Simulate a future remote metadata timestamp on this record.
        let future_ts = (Utc::now() + Duration::seconds(60)).to_rfc3339();
        repo.upsert_entity_metadata(SyncEntityMetadata {
            entity: SyncEntity::Account,
            entity_id: entity_id.clone(),
            last_event_id: "evt-remote".to_string(),
            last_client_timestamp: future_ts.clone(),
            last_op: SyncOperation::Create,
            last_seq: 10,
        })
        .await
        .expect("seed metadata");

        // Two rapid pending updates stay append-only (preserving causal/FK order)
        // and each gets a strictly increasing millisecond-aligned causal timestamp.
        let eid1 = entity_id.clone();
        let eid2 = entity_id.clone();
        writer
            .exec(move |conn| {
                insert_outbox_event(
                    conn,
                    OutboxWriteRequest::new(
                        SyncEntity::Account,
                        eid1,
                        SyncOperation::Update,
                        serde_json::json!({ "id": "acc-1", "name": "First" }),
                    ),
                )?;
                insert_outbox_event(
                    conn,
                    OutboxWriteRequest::new(
                        SyncEntity::Account,
                        eid2,
                        SyncOperation::Update,
                        serde_json::json!({ "id": "acc-1", "name": "Second" }),
                    ),
                )?;
                Ok(())
            })
            .await
            .expect("insert consecutive updates");

        let pending = repo.list_pending_outbox(10).expect("list pending");
        assert_eq!(pending.len(), 2);
        assert!(pending[0].payload.contains("First"));
        assert!(pending[1].payload.contains("Second"));
        assert!(
            pending[0].client_timestamp > future_ts,
            "first causal timestamp {} must exceed previous {}",
            pending[0].client_timestamp,
            future_ts
        );
        assert!(
            pending[1].client_timestamp > pending[0].client_timestamp,
            "second causal timestamp {} must exceed first {}",
            pending[1].client_timestamp,
            pending[0].client_timestamp
        );
        let metadata = repo
            .get_entity_metadata(SyncEntity::Account, &entity_id)
            .expect("read metadata")
            .expect("metadata exists");
        assert_eq!(
            metadata.last_event_id, pending[1].event_id,
            "metadata last_event_id must match the latest outbox event_id"
        );
    }

    #[tokio::test]
    async fn snapshot_exports_and_restores_full_entity_metadata_with_atomic_cursor() {
        let (pool_a, writer_a, _dir_a) = setup_db();
        let repo_a = AppSyncRepository::new(pool_a, writer_a);
        repo_a.set_cursor(77).await.expect("set cursor");
        repo_a
            .upsert_entity_metadata(SyncEntityMetadata {
                entity: SyncEntity::Account,
                entity_id: "deleted-acc-tombstone".to_string(),
                last_event_id: "evt-del-1".to_string(),
                last_client_timestamp: "2026-06-01T00:00:00Z".to_string(),
                last_op: SyncOperation::Delete,
                last_seq: 77,
            })
            .await
            .expect("seed account tombstone");

        let (bytes, cursor) = repo_a
            .export_snapshot_sqlite_image_with_cursor(Vec::new())
            .await
            .expect("export with cursor");
        assert_eq!(cursor, 77);

        let dir_b = tempdir().expect("tempdir");
        let snap_file = dir_b.path().join("snap.sqlite");
        std::fs::write(&snap_file, &bytes).expect("write snapshot");

        let (pool_b, writer_b, _dir_b2) = setup_db();
        let repo_b = AppSyncRepository::new(pool_b, writer_b);
        repo_b
            .restore_snapshot_tables_from_file(
                snap_file.to_string_lossy().to_string(),
                Vec::new(),
                cursor,
                "device-b".to_string(),
                Some(1),
            )
            .await
            .expect("restore");

        let meta = repo_b
            .get_entity_metadata(SyncEntity::Account, "deleted-acc-tombstone")
            .expect("read restored metadata")
            .expect("tombstone metadata preserved across snapshot restore");
        assert_eq!(meta.last_op, SyncOperation::Delete);
        assert_eq!(meta.last_event_id, "evt-del-1");
        assert_eq!(repo_b.get_cursor().expect("cursor"), 77);
    }

    #[tokio::test]
    async fn unresolved_outgoing_retry_skips_permanent_and_dismiss_clears() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());

        let now = Utc::now().to_rfc3339();
        let now_clone = now.clone();
        writer
            .exec(move |conn| {
                let dead = enum_to_db(&SyncOutboxStatus::Dead)?;
                let entity = enum_to_db(&SyncEntity::Account)?;
                let op = enum_to_db(&SyncOperation::Update)?;
                diesel::insert_into(sync_outbox::table)
                    .values(vec![
                        SyncOutboxEventDB {
                            event_id: "dead-retryable-1".to_string(),
                            entity: entity.clone(),
                            entity_id: "acc-retry".to_string(),
                            op: op.clone(),
                            client_timestamp: now_clone.clone(),
                            payload: "{}".to_string(),
                            payload_key_version: 1,
                            sent: 0,
                            status: dead.clone(),
                            retry_count: 5,
                            next_retry_at: None,
                            last_error: Some("network exhausted".to_string()),
                            last_error_code: Some("retry_exhausted".to_string()),
                            device_id: None,
                            created_at: now_clone.clone(),
                        },
                        SyncOutboxEventDB {
                            event_id: "dead-permanent-1".to_string(),
                            entity,
                            entity_id: "acc-perm".to_string(),
                            op,
                            client_timestamp: now_clone.clone(),
                            payload: "{}".to_string(),
                            payload_key_version: 1,
                            sent: 0,
                            status: dead,
                            retry_count: 1,
                            next_retry_at: None,
                            last_error: Some("400 bad payload".to_string()),
                            last_error_code: Some("permanent".to_string()),
                            device_id: None,
                            created_at: now_clone,
                        },
                    ])
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
            .expect("seed dead outbox rows");

        let status = repo.get_engine_status().expect("status");
        assert_eq!(status.unresolved_outgoing, 2);

        let retried = repo.retry_unresolved_outgoing().await.expect("retry");
        assert_eq!(retried, 1);
        let status_after_retry = repo.get_engine_status().expect("status after retry");
        assert_eq!(status_after_retry.unresolved_outgoing, 1);
        assert_eq!(status_after_retry.waiting_to_send, 1);

        repo.dismiss_unresolved().await.expect("dismiss");
        let status_after_dismiss = repo.get_engine_status().expect("status after dismiss");
        assert_eq!(status_after_dismiss.unresolved_outgoing, 0);
    }

    #[test]
    fn normalize_outbox_payload_keys_to_snake_case() {
        let payload = normalize_outbox_payload(serde_json::json!({
            "id": "goal-outbox-camel",
            "targetAmount": 5000.0,
            "statusLifecycle": "active"
        }))
        .expect("normalize payload");
        assert!(payload.get("target_amount").is_some());
        assert!(payload.get("status_lifecycle").is_some());
        assert!(payload.get("targetAmount").is_none());
        assert!(payload.get("statusLifecycle").is_none());
    }

    #[test]
    fn normalize_outbox_payload_rejects_conflicting_aliases() {
        let result = normalize_outbox_payload(serde_json::json!({
            "id": "goal-outbox-conflict",
            "statusLifecycle": "active",
            "status_lifecycle": "archived"
        }));
        assert!(
            result.is_err(),
            "expected conflicting payload aliases to be rejected"
        );
    }

    #[tokio::test]
    async fn payload_normalization_supports_camel_case_for_all_sync_tables() {
        let (pool, _writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");

        for table_name in APP_SYNC_TABLES {
            let catalog = load_payload_column_catalog(&mut conn, table_name).expect("catalog");

            let camel_case_fields = catalog
                .writable
                .iter()
                .map(|column| {
                    (
                        snake_to_camel_case(column),
                        serde_json::Value::String("v".to_string()),
                    )
                })
                .collect::<Vec<_>>();

            let normalized = normalize_payload_fields(&mut conn, table_name, camel_case_fields)
                .unwrap_or_else(|err| {
                    panic!("normalize failed for table '{}': {}", table_name, err)
                });

            let normalized_columns = normalized
                .iter()
                .map(|(column, _)| column.clone())
                .collect::<BTreeSet<_>>();
            let expected_columns = catalog.writable.iter().cloned().collect::<BTreeSet<_>>();
            assert_eq!(
                normalized_columns, expected_columns,
                "normalized columns mismatch for table '{}'",
                table_name
            );
        }
    }

    #[tokio::test]
    async fn entity_mapping_targets_valid_tables_and_primary_keys() {
        let (pool, _writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");

        let entities = [
            SyncEntity::Account,
            SyncEntity::Asset,
            SyncEntity::Quote,
            SyncEntity::AssetTaxonomyAssignment,
            SyncEntity::Activity,
            SyncEntity::ActivityImportProfile,
            SyncEntity::Goal,
            SyncEntity::GoalsAllocation,
            SyncEntity::AiThread,
            SyncEntity::AiMessage,
            SyncEntity::AiThreadTag,
            SyncEntity::ContributionLimit,
            SyncEntity::Platform,
            SyncEntity::Snapshot,
            SyncEntity::AllocationTarget,
            SyncEntity::AllocationTargetWeight,
            SyncEntity::AllocationTargetConstraint,
        ];

        for entity in entities {
            let (table_name, pk_name) =
                entity_storage_mapping(&entity).expect("entity storage mapping");
            assert!(
                APP_SYNC_TABLES.contains(&table_name),
                "entity {:?} mapped to non-sync table '{}'",
                entity,
                table_name
            );

            let catalog = load_payload_column_catalog(&mut conn, table_name).expect("catalog");
            assert!(
                catalog.writable.contains(pk_name) || catalog.readonly.contains(pk_name),
                "entity {:?} PK '{}' not found in table '{}'",
                entity,
                pk_name,
                table_name
            );
        }
    }

    fn stored_type_overrides(conn: &mut SqliteConnection) -> Vec<(String, Option<String>)> {
        activities::table
            .select((activities::id, activities::activity_type_override))
            .order(activities::id)
            .load(conn)
            .expect("load overrides")
    }

    /// The description follows its row's last writer. An event without one,
    /// from an app older than the field, keeps it; a cleared one clears it.
    #[tokio::test]
    async fn replay_applies_the_last_written_activity_description() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-replay-description").expect("insert account");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let payload = |id: &str, notes: &str, description: Option<&str>| {
            let mut payload = serde_json::json!({
                "id": id,
                "account_id": "acc-replay-description",
                "activity_type": "WITHDRAWAL",
                "status": "POSTED",
                "activity_date": "2026-01-15T00:00:00Z",
                "amount": "10",
                "currency": "USD",
                "notes": notes,
                "source_system": "CSV",
                "is_user_modified": 0,
                "needs_review": 0,
                "created_at": "2026-01-15T00:00:00Z",
                "updated_at": "2026-01-15T00:00:00Z"
            });
            if let Some(description) = description {
                payload["description"] = serde_json::json!(description);
            }
            payload
        };
        let stored = |conn: &mut SqliteConnection, id: &str| {
            activities::table
                .find(id)
                .select((activities::notes, activities::description))
                .first::<(Option<String>, Option<String>)>(conn)
                .expect("activity")
        };
        let apply = |id: &str, op, seq: i64, body: serde_json::Value| {
            let repo = &repo;
            let id = id.to_string();
            async move {
                repo.apply_remote_event_lww(
                    SyncEntity::Activity,
                    id.clone(),
                    op,
                    format!("evt-{id}-{seq}-{}", uuid::Uuid::new_v4()),
                    format!("2026-02-0{seq}T00:00:00Z"),
                    seq,
                    body,
                )
                .await
                .expect("apply")
            }
        };

        apply(
            "kept",
            SyncOperation::Create,
            1,
            payload("kept", "CARD TESCO 3021", Some("CARD TESCO 3021")),
        )
        .await;
        // Also when two devices copied different notes while upgrading.
        apply(
            "kept",
            SyncOperation::Update,
            2,
            payload("kept", "Weekly shop", Some("Weekly shop")),
        )
        .await;
        assert_eq!(stored(&mut conn, "kept").1.as_deref(), Some("Weekly shop"));
        apply(
            "kept",
            SyncOperation::Update,
            3,
            payload("kept", "Edited", None),
        )
        .await;
        assert_eq!(
            stored(&mut conn, "kept"),
            (Some("Edited".to_string()), Some("Weekly shop".to_string()))
        );
        apply(
            "kept",
            SyncOperation::Update,
            4,
            payload("kept", "Edited", Some("")),
        )
        .await;
        assert_eq!(stored(&mut conn, "kept").1.as_deref(), Some(""));
        apply(
            "kept",
            SyncOperation::Update,
            1,
            payload("kept", "Late", Some("Late")),
        )
        .await;
        assert_eq!(
            stored(&mut conn, "kept").1.as_deref(),
            Some(""),
            "an older event does not win"
        );

        // A row created with none takes the first it is given.
        let mut without = payload("filled", "DD GAS", None);
        without["description"] = serde_json::Value::Null;
        apply("filled", SyncOperation::Create, 3, without).await;
        assert_eq!(stored(&mut conn, "filled").1, None);
        apply(
            "filled",
            SyncOperation::Update,
            4,
            payload("filled", "DD GAS", Some("DD GAS")),
        )
        .await;
        assert_eq!(stored(&mut conn, "filled").1.as_deref(), Some("DD GAS"));
    }

    /// An app older than the description sends a CSV create without it, and the
    /// migration fills it there when that app updates. Replay fills it the same
    /// way, only when the row is new here, also when an edit comes first.
    #[tokio::test]
    async fn replay_copies_the_note_of_an_older_csv_create() {
        use serde_json::{json, Value};

        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-older-create").expect("insert account");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        // `description` is left out of the payload when `None`.
        let apply = |id: &str, op, seq: i64, source, notes, description: Option<Value>| {
            let repo = &repo;
            let id = id.to_string();
            let (source, notes): (Option<&str>, Option<&str>) = (source, notes);
            let mut body = json!({
                "id": id,
                "account_id": "acc-older-create",
                "activity_type": "WITHDRAWAL",
                "status": "POSTED",
                "activity_date": "2026-01-15T00:00:00Z",
                "amount": "10",
                "currency": "USD",
                "notes": notes,
                "source_system": source,
                "is_user_modified": 0,
                "needs_review": 0,
                "created_at": "2026-01-15T00:00:00Z",
                "updated_at": "2026-01-15T00:00:00Z"
            });
            if let Some(description) = description {
                body["description"] = description;
            }
            async move {
                let applied = repo
                    .apply_remote_event_lww(
                        SyncEntity::Activity,
                        id.clone(),
                        op,
                        format!("evt-{id}-{seq}"),
                        format!("2026-02-0{seq}T00:00:00Z"),
                        seq,
                        body,
                    )
                    .await
                    .expect("apply");
                assert!(applied, "{id} {seq}");
            }
        };
        let mut stored = |id: &str| {
            activities::table
                .find(id)
                .select(activities::description)
                .first::<Option<String>>(&mut conn)
                .expect("description")
        };
        let (create, update) = (SyncOperation::Create, SyncOperation::Update);
        let (csv, note) = (Some("CSV"), Some(" CARD TESCO 3021 "));

        // Copied as it is, like the migration. Only spaces make a note blank.
        for (id, source, notes, description, expected) in [
            ("csv", csv, note, None, note),
            ("csv-tab", csv, Some("\t"), None, Some("\t")),
            ("csv-blank", csv, Some("  "), None, None),
            ("csv-no-note", csv, None, None, None),
            ("csv-null", csv, note, Some(Value::Null), None),
            ("csv-cleared", csv, note, Some(json!("")), Some("")),
            ("csv-own", csv, note, Some(json!("Own")), Some("Own")),
            ("manual", Some("MANUAL"), note, None, None),
            ("broker", Some("SNAPTRADE"), note, None, None),
            ("no-source", None, note, None, None),
        ] {
            apply(id, create, 1, source, notes, description).await;
            assert_eq!(stored(id).as_deref(), expected, "{id}");
        }

        // Without the field, an edit keeps the copy, an edit and a clear. So
        // does a create of a row already here.
        apply("csv", update, 2, csv, Some("Weekly shop"), None).await;
        assert_eq!(stored("csv").as_deref(), note);
        for (id, kept) in [
            ("csv-own", Some("Own")),
            ("csv-cleared", Some("")),
            ("csv-null", None),
        ] {
            apply(id, update, 2, csv, note, None).await;
            assert_eq!(stored(id).as_deref(), kept, "{id} after an edit");
            apply(id, create, 3, csv, note, None).await;
            assert_eq!(stored(id).as_deref(), kept, "{id} after a create");
        }

        // A later edit or clear replaces the copy.
        apply("csv", update, 3, csv, note, Some(json!("Edited"))).await;
        assert_eq!(stored("csv").as_deref(), Some("Edited"));
        apply("csv", update, 4, csv, note, Some(json!(""))).await;
        assert_eq!(stored("csv").as_deref(), Some(""));
        apply("csv-tab", update, 2, csv, note, Some(Value::Null)).await;
        assert_eq!(stored("csv-tab"), None);

        // An edit before its create inserts the row with the copy; the create
        // then keeps it.
        apply("csv-edit-first", update, 2, csv, note, None).await;
        assert_eq!(stored("csv-edit-first").as_deref(), note);
        let older = repo
            .apply_remote_event_lww(
                SyncEntity::Activity,
                "csv-edit-first".to_string(),
                create,
                "evt-csv-edit-first-1".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                3,
                json!({
                    "id": "csv-edit-first",
                    "account_id": "acc-older-create",
                    "activity_type": "WITHDRAWAL",
                    "status": "POSTED",
                    "activity_date": "2026-01-15T00:00:00Z",
                    "amount": "10",
                    "currency": "USD",
                    "notes": note,
                    "source_system": "CSV",
                    "is_user_modified": 0,
                    "needs_review": 0,
                    "created_at": "2026-01-15T00:00:00Z",
                    "updated_at": "2026-01-15T00:00:00Z"
                }),
            )
            .await
            .expect("apply delayed create");
        assert!(!older, "the older create loses to the edit");
        assert_eq!(stored("csv-edit-first").as_deref(), note);
    }

    #[tokio::test]
    async fn a_synced_activity_stores_its_type_override_as_it_reads() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-synced-override").expect("insert account");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        for (seq, (id, override_)) in [("synced-blank", "\u{3000}"), ("synced-padded", " SELL\t")]
            .into_iter()
            .enumerate()
        {
            repo.apply_remote_event_lww(
                SyncEntity::Activity,
                id.to_string(),
                SyncOperation::Create,
                format!("evt-{id}"),
                "2026-02-12T00:00:00Z".to_string(),
                seq as i64 + 1,
                serde_json::json!({
                    "id": id,
                    "account_id": "acc-synced-override",
                    "activity_type": "DIVIDEND",
                    "activity_type_override": override_,
                    "status": "POSTED",
                    "activity_date": "2026-01-15T00:00:00Z",
                    "amount": "10",
                    "currency": "USD",
                    "is_user_modified": 0,
                    "needs_review": 0,
                    "created_at": "2026-01-15T00:00:00Z",
                    "updated_at": "2026-01-15T00:00:00Z"
                }),
            )
            .await
            .expect("apply activity");
        }

        assert_eq!(
            stored_type_overrides(&mut conn),
            vec![
                ("synced-blank".to_string(), None),
                ("synced-padded".to_string(), Some("SELL".to_string())),
            ]
        );
    }

    #[tokio::test]
    async fn a_synced_broker_patch_stores_a_blank_type_override_as_none() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO accounts \
             (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
              platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
             VALUES ('broker-account-blank', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                     CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                     'provider-account-blank', 0, 'portfolio')",
        )
        .execute(&mut conn)
        .expect("insert broker account");
        insert_broker_import_run_for_test(&mut conn, "broker-run-blank", "broker-account-blank")
            .expect("insert broker import run");
        insert_activity_for_snapshot_filter_test(
            &mut conn,
            "broker-activity-blank",
            "broker-account-blank",
            "SNAPTRADE",
            Some("broker-run-blank"),
            Some("broker-row-blank"),
            0,
        )
        .expect("insert broker activity");
        diesel::update(activities::table.find("broker-activity-blank"))
            .set(activities::activity_type_override.eq(Some("SELL".to_string())))
            .execute(&mut conn)
            .expect("set override");
        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-account-blank"),
            Some("broker-row-blank"),
        )
        .expect("broker identity");

        apply_remote_event_lww_tx(
            &mut conn,
            &writer.sync_state().broker_activity_patches,
            SyncEntity::BrokerActivityUserPatch,
            broker_activity_user_patch_entity_id(&identity),
            SyncOperation::Update,
            "broker-patch-blank".to_string(),
            "2026-02-01T00:00:00Z".to_string(),
            1,
            serde_json::json!({
                "sourceSystem": "SNAPTRADE",
                "providerAccountId": "provider-account-blank",
                "sourceRecordId": "broker-row-blank",
                "overlay": { "notes": null, "activityTypeOverride": "\u{2003}" }
            }),
        )
        .expect("apply broker patch");

        assert_eq!(
            stored_type_overrides(&mut conn),
            vec![("broker-activity-blank".to_string(), None)]
        );
    }

    #[tokio::test]
    async fn snapshot_restore_stores_type_overrides_as_they_read() {
        let (snapshot_path, _snapshot_dir) =
            create_snapshot_db_with_account("acc-restored-override");
        {
            let pool = create_pool(&snapshot_path).expect("snapshot pool");
            let mut conn = get_connection(&pool).expect("snapshot conn");
            for (id, override_) in [("restored-blank", "\t"), ("restored-padded", "SELL\u{a0}")] {
                insert_activity_for_snapshot_filter_test(
                    &mut conn,
                    id,
                    "acc-restored-override",
                    "MANUAL",
                    None,
                    None,
                    0,
                )
                .expect("insert activity");
                diesel::update(activities::table.find(id))
                    .set(activities::activity_type_override.eq(Some(override_.to_string())))
                    .execute(&mut conn)
                    .expect("set override");
            }
        }
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        repo.restore_snapshot_tables_from_file(
            snapshot_path,
            vec!["accounts".to_string(), "activities".to_string()],
            97,
            "device-restored-override".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(
            stored_type_overrides(&mut conn),
            vec![
                ("restored-blank".to_string(), None),
                ("restored-padded".to_string(), Some("SELL".to_string())),
            ]
        );
    }

    #[tokio::test]
    async fn a_synced_quote_takes_its_day_from_its_timestamp() {
        #[derive(QueryableByName)]
        struct DayRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            day: String,
        }
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('asset-day', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .expect("insert asset");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.apply_remote_event_lww(
            SyncEntity::Quote,
            "quote-day".to_string(),
            SyncOperation::Create,
            "evt-quote-day".to_string(),
            "2026-02-12T00:00:00Z".to_string(),
            1,
            serde_json::json!({
                "id": "quote-day",
                "asset_id": "asset-day",
                "day": "2025-01-03",
                "source": "MANUAL",
                "close": "100",
                "currency": "USD",
                "created_at": "2025-01-03T00:00:00Z",
                "timestamp": "2024-12-01T22:00:00-05:00"
            }),
        )
        .await
        .expect("apply quote");
        let row: DayRow = diesel::sql_query("SELECT day FROM quotes WHERE id = 'quote-day'")
            .get_result(&mut conn)
            .expect("read quote");
        // 22:00 at UTC-5 is 03:00 UTC the next day.
        assert_eq!(row.day, "2024-12-02");
    }

    fn synced_quote(id: &str, asset_id: &str, timestamp: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "asset_id": asset_id,
            "day": "2025-01-04",
            "source": "MANUAL",
            "close": "100",
            "currency": "USD",
            "created_at": "2025-01-03T00:00:00Z",
            "timestamp": timestamp
        })
    }

    #[tokio::test]
    async fn a_synced_quote_stores_its_timestamp_as_a_utc_instant() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('asset-naive', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .expect("insert asset");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        for (id, timestamp) in [
            ("quote-naive", "2025-01-03T12:00:00"),
            ("quote-unreadable", "not-a-timestamp"),
        ] {
            repo.apply_remote_event_lww(
                SyncEntity::Quote,
                id.to_string(),
                SyncOperation::Create,
                format!("evt-{id}"),
                "2026-02-12T00:00:00Z".to_string(),
                1,
                synced_quote(id, "asset-naive", timestamp),
            )
            .await
            .expect("apply quote");
        }

        let stored = crate::schema::quotes::table
            .find("quote-naive")
            .first::<crate::market_data::QuoteDB>(&mut conn)
            .expect("read quote");
        // A naive timestamp is UTC (R3.2), stored as local writes store it.
        assert_eq!(
            (stored.day.as_str(), stored.timestamp.as_str()),
            ("2025-01-03", "2025-01-03T12:00:00+00:00")
        );
        let quote: wealthfolio_core::quotes::Quote = stored.into();
        assert_eq!(
            quote.timestamp.to_rfc3339(),
            "2025-01-03T12:00:00+00:00",
            "reads back as the same instant"
        );
        let unreadable = crate::schema::quotes::table
            .find("quote-unreadable")
            .first::<crate::market_data::QuoteDB>(&mut conn)
            .optional()
            .expect("read quote");
        assert!(
            unreadable.is_none(),
            "a quote without a readable timestamp is skipped"
        );
    }

    #[tokio::test]
    async fn a_restored_snapshot_normalizes_its_quotes() {
        #[derive(QueryableByName)]
        struct QuoteTimeRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            id: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            day: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            timestamp: String,
        }
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('asset-restore', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .expect("insert asset");
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("snapshot.db");
        let mut source = SqliteConnection::establish(path.to_str().expect("path")).expect("open");
        source
            .batch_execute(
                "CREATE TABLE quotes (id TEXT, asset_id TEXT, day TEXT, source TEXT, close TEXT, \
                 currency TEXT, created_at TEXT, timestamp TEXT); \
                 INSERT INTO quotes VALUES \
                 ('q-offset', 'asset-restore', '2025-01-03', 'MANUAL', '100', 'USD', '2025-01-03T00:00:00Z', '2024-12-01T22:00:00-05:00'), \
                 ('q-naive', 'asset-restore', '2025-01-04', 'MANUAL', '100', 'USD', '2025-01-03T00:00:00Z', '2025-01-03 12:00:00'), \
                 ('q-unreadable', 'asset-restore', '2025-01-05', 'MANUAL', '100', 'USD', '2025-01-03T00:00:00Z', 'not-a-timestamp');",
            )
            .expect("seed snapshot");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.restore_snapshot_tables_from_file(
            path.to_string_lossy().into_owned(),
            vec!["quotes".to_string()],
            1,
            "device-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore");

        let rows: Vec<QuoteTimeRow> =
            diesel::sql_query("SELECT id, day, timestamp FROM quotes ORDER BY id")
                .load(&mut conn)
                .expect("read quotes");
        let rows = rows
            .iter()
            .map(|row| (row.id.as_str(), row.day.as_str(), row.timestamp.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            vec![
                ("q-naive", "2025-01-03", "2025-01-03T12:00:00+00:00"),
                ("q-offset", "2024-12-02", "2024-12-02T03:00:00+00:00"),
            ]
        );
    }

    #[derive(QueryableByName)]
    struct QuoteDayRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        id: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        day: String,
    }

    fn quote_days(conn: &mut SqliteConnection) -> Vec<(String, String)> {
        diesel::sql_query("SELECT id, day FROM quotes ORDER BY id")
            .load::<QuoteDayRow>(conn)
            .expect("read quotes")
            .into_iter()
            .map(|row| (row.id, row.day))
            .collect()
    }

    #[tokio::test]
    async fn a_restored_snapshot_keeps_one_quote_per_day() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('asset-days', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .expect("insert asset");
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("snapshot.db");
        let mut source = SqliteConnection::establish(path.to_str().expect("path")).expect("open");
        // q-a and q-b swap days; q-onto lands on q-kept's day; q-m1 and q-m2
        // both land on 01-21 (rules R6.1).
        source
            .batch_execute(
                "CREATE TABLE quotes (id TEXT, asset_id TEXT, day TEXT, source TEXT, close TEXT, \
                 currency TEXT, created_at TEXT, timestamp TEXT); \
                 INSERT INTO quotes VALUES \
                 ('q-a', 'asset-days', '2025-01-03', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-04T12:00:00'), \
                 ('q-b', 'asset-days', '2025-01-04', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-03T12:00:00'), \
                 ('q-kept', 'asset-days', '2025-01-10', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-10T12:00:00Z'), \
                 ('q-onto', 'asset-days', '2025-01-11', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-10T13:00:00'), \
                 ('q-m1', 'asset-days', '2025-01-20', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-21T12:00:00'), \
                 ('q-m2', 'asset-days', '2025-01-22', 'MANUAL', '1', 'USD', '2025-01-01', '2025-01-21T13:00:00');",
            )
            .expect("seed snapshot");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.restore_snapshot_tables_from_file(
            path.to_string_lossy().into_owned(),
            vec!["quotes".to_string()],
            1,
            "device-restore".to_string(),
            Some(1),
        )
        .await
        .expect("restore");

        let expected = [
            ("q-a", "2025-01-04"),
            ("q-b", "2025-01-03"),
            ("q-kept", "2025-01-10"),
            ("q-m1", "2025-01-21"),
        ]
        .map(|(id, day)| (id.to_string(), day.to_string()));
        assert_eq!(quote_days(&mut conn), expected);
    }

    #[tokio::test]
    async fn a_synced_quote_landing_on_another_quotes_day_is_skipped() {
        let (pool, writer, _dir) = setup_db();
        let mut conn = get_connection(&pool).expect("conn");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('asset-taken', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .expect("insert asset");
        let repo = AppSyncRepository::new(pool.clone(), writer);
        for (id, timestamp, applied) in [
            ("q-there", "2025-01-03T12:00:00Z", true),
            // Its day says 01-04, its timestamp 01-03, where q-there is.
            ("q-late", "2025-01-03T15:00:00Z", false),
        ] {
            let applied_now = repo
                .apply_remote_event_lww(
                    SyncEntity::Quote,
                    id.to_string(),
                    SyncOperation::Create,
                    format!("evt-{id}"),
                    "2026-02-12T00:00:00Z".to_string(),
                    1,
                    synced_quote(id, "asset-taken", timestamp),
                )
                .await
                .expect("apply quote");
            assert_eq!(applied_now, applied, "{id}");
        }
        assert_eq!(
            quote_days(&mut conn),
            vec![("q-there".to_string(), "2025-01-03".to_string())]
        );
    }

    #[tokio::test]
    async fn replay_rejects_payload_with_mismatched_pk() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let result = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "account-entity-id".to_string(),
                SyncOperation::Update,
                "evt-1".to_string(),
                "2026-02-12T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "different-account-id"
                }),
            )
            .await;

        assert!(result.is_err(), "expected PK mismatch to be rejected");
    }

    #[tokio::test]
    async fn replay_applies_platform_create_then_update() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let platform_id = "platform-sync-1".to_string();

        let created = repo
            .apply_remote_event_lww(
                SyncEntity::Platform,
                platform_id.clone(),
                SyncOperation::Create,
                "evt-platform-create".to_string(),
                "2026-02-16T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": platform_id,
                    "name": "Initial Platform",
                    "url": "https://broker.example/initial",
                    "external_id": "ext-platform-1",
                    "kind": "BROKERAGE",
                    "website_url": "https://broker.example",
                    "logo_url": "https://broker.example/logo.png"
                }),
            )
            .await
            .expect("apply platform create");
        assert!(created, "expected platform create to apply");

        let updated = repo
            .apply_remote_event_lww(
                SyncEntity::Platform,
                "platform-sync-1".to_string(),
                SyncOperation::Update,
                "evt-platform-update".to_string(),
                "2026-02-16T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "id": "platform-sync-1",
                    "name": "Renamed Platform",
                    "url": "https://broker.example/updated",
                    "external_id": "ext-platform-1",
                    "kind": "BROKERAGE",
                    "website_url": "https://broker.example/updated",
                    "logo_url": "https://broker.example/logo-v2.png"
                }),
            )
            .await
            .expect("apply platform update");
        assert!(updated, "expected platform update to apply");
        assert_eq!(count_platform_rows(&pool, "platform-sync-1"), 1);

        let mut conn = get_connection(&pool).expect("conn");
        let (name_value, url_value): (Option<String>, String) = platforms::table
            .filter(platforms::id.eq("platform-sync-1"))
            .select((platforms::name, platforms::url))
            .first(&mut conn)
            .expect("platform row");
        assert_eq!(name_value.as_deref(), Some("Renamed Platform"));
        assert_eq!(url_value, "https://broker.example/updated");
    }

    #[tokio::test]
    async fn replay_accepts_camel_case_goal_payload() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-camel-case".to_string(),
                SyncOperation::Create,
                "evt-goal-camel".to_string(),
                "2026-02-19T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-camel-case",
                    "title": "Emergency Fund",
                    "description": "6 months expenses",
                    "targetAmount": 50000.0,
                    "statusLifecycle": "achieved"
                }),
            )
            .await
            .expect("apply goal create");
        assert!(applied, "expected goal create to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let (target_amount_value, status_lifecycle_value): (f64, String) = goals::table
            .filter(goals::id.eq("goal-camel-case"))
            .select((goals::target_amount, goals::status_lifecycle))
            .first(&mut conn)
            .expect("goal row");
        assert_eq!(target_amount_value, 50000.0);
        assert_eq!(status_lifecycle_value, "achieved");
    }

    #[tokio::test]
    async fn replay_maps_legacy_account_type_to_securities() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-legacy-account-type".to_string(),
                SyncOperation::Create,
                "evt-legacy-account-type".to_string(),
                "2026-05-25T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "acc-legacy-account-type",
                    "name": "Legacy Account Type",
                    "account_type": "TFSA",
                    "group": serde_json::Value::Null,
                    "currency": "USD",
                    "is_default": false,
                    "is_active": true,
                    "platform_id": serde_json::Value::Null,
                    "account_number": serde_json::Value::Null,
                    "meta": serde_json::Value::Null,
                    "provider": serde_json::Value::Null,
                    "provider_account_id": serde_json::Value::Null,
                    "is_archived": false,
                    "tracking_mode": "NOT_SET"
                }),
            )
            .await
            .expect("apply account create");
        assert!(applied, "expected account create to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let account_type_value: String = accounts::table
            .filter(accounts::id.eq("acc-legacy-account-type"))
            .select(accounts::account_type)
            .first(&mut conn)
            .expect("account row");
        assert_eq!(account_type_value, account_types::SECURITIES);
    }

    #[tokio::test]
    async fn replay_accepts_legacy_goal_is_achieved_payload() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-legacy-achieved".to_string(),
                SyncOperation::Create,
                "evt-goal-legacy-achieved".to_string(),
                "2026-03-30T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-legacy-achieved",
                    "title": "Legacy Goal",
                    "description": "Created before goals refactor",
                    "targetAmount": 10000.0,
                    "isAchieved": true
                }),
            )
            .await
            .expect("apply legacy goal create");
        assert!(applied, "expected legacy goal create to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let (target_amount_value, status_lifecycle_value): (f64, String) = goals::table
            .filter(goals::id.eq("goal-legacy-achieved"))
            .select((goals::target_amount, goals::status_lifecycle))
            .first(&mut conn)
            .expect("goal row");
        assert_eq!(target_amount_value, 10000.0);
        assert_eq!(status_lifecycle_value, "achieved");
    }

    #[tokio::test]
    async fn replay_accepts_equivalent_legacy_and_current_goal_lifecycle_aliases() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-equivalent-lifecycle".to_string(),
                SyncOperation::Create,
                "evt-goal-equivalent-lifecycle".to_string(),
                "2026-03-30T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-equivalent-lifecycle",
                    "title": "Equivalent Legacy Goal",
                    "targetAmount": 12000.0,
                    "isAchieved": " TRUE ",
                    "statusLifecycle": "achieved"
                }),
            )
            .await
            .expect("apply equivalent lifecycle aliases");
        assert!(applied, "expected equivalent lifecycle aliases to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let status_lifecycle_value: String = goals::table
            .filter(goals::id.eq("goal-equivalent-lifecycle"))
            .select(goals::status_lifecycle)
            .first(&mut conn)
            .expect("goal row");
        assert_eq!(status_lifecycle_value, "achieved");
    }

    #[tokio::test]
    async fn replay_rejects_conflicting_legacy_goal_lifecycle_aliases() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let result = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-conflicting-lifecycle".to_string(),
                SyncOperation::Create,
                "evt-goal-conflicting-lifecycle".to_string(),
                "2026-03-30T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-conflicting-lifecycle",
                    "title": "Conflicting Legacy Goal",
                    "targetAmount": 12000.0,
                    "isAchieved": true,
                    "statusLifecycle": "active"
                }),
            )
            .await;

        assert!(
            result.is_err(),
            "expected conflicting lifecycle aliases to be rejected"
        );
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("multiple values"),
            "error should mention conflicting alias values: {}",
            err_msg
        );
    }

    #[tokio::test]
    async fn replay_maps_legacy_null_goal_lifecycle_to_active() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-null-lifecycle".to_string(),
                SyncOperation::Create,
                "evt-goal-null-lifecycle".to_string(),
                "2026-03-30T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-null-lifecycle",
                    "title": "Null Legacy Goal",
                    "targetAmount": 12000.0,
                    "isAchieved": null
                }),
            )
            .await
            .expect("apply null legacy lifecycle");
        assert!(applied, "expected null legacy lifecycle to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let status_lifecycle_value: String = goals::table
            .filter(goals::id.eq("goal-null-lifecycle"))
            .select(goals::status_lifecycle)
            .first(&mut conn)
            .expect("goal row");
        assert_eq!(status_lifecycle_value, "active");
    }

    #[tokio::test]
    async fn replay_accepts_legacy_goals_allocation_percent_payload() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-legacy-allocation").expect("insert account");
        drop(conn);

        let goal_created = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-legacy-allocation".to_string(),
                SyncOperation::Create,
                "evt-goal-for-legacy-allocation".to_string(),
                "2026-03-30T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-legacy-allocation",
                    "title": "Legacy Allocation Goal",
                    "targetAmount": 25000.0,
                    "statusLifecycle": "active"
                }),
            )
            .await
            .expect("apply goal create");
        assert!(goal_created, "expected goal create to apply");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::GoalsAllocation,
                "allocation-legacy-percent".to_string(),
                SyncOperation::Create,
                "evt-allocation-legacy-percent".to_string(),
                "2026-03-30T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "id": "allocation-legacy-percent",
                    "goalId": "goal-legacy-allocation",
                    "accountId": "acc-legacy-allocation",
                    "percentAllocation": 33.5
                }),
            )
            .await
            .expect("apply legacy allocation create");
        assert!(applied, "expected legacy allocation create to apply");

        let mut conn = get_connection(&pool).expect("conn");
        let share_percent_value: f64 = goals_allocation::table
            .filter(goals_allocation::id.eq("allocation-legacy-percent"))
            .select(goals_allocation::share_percent)
            .first(&mut conn)
            .expect("goals allocation row");
        assert_eq!(share_percent_value, 33.5);
    }

    #[tokio::test]
    async fn replay_accepts_import_profile_payload() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-import-profile").expect("insert account");

        // Insert a template that the account link can reference
        diesel::insert_into(import_templates::table)
            .values((
                import_templates::id.eq("tmpl-import-profile"),
                import_templates::name.eq("Broker Mapping"),
                import_templates::scope.eq("ACCOUNT"),
                import_templates::config.eq("{\"rules\":[]}"),
                import_templates::created_at.eq(chrono::NaiveDateTime::parse_from_str(
                    "2026-02-19 00:00:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .unwrap()),
                import_templates::updated_at.eq(chrono::NaiveDateTime::parse_from_str(
                    "2026-02-19 00:00:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .unwrap()),
            ))
            .execute(&mut conn)
            .expect("insert template");

        // Current format: entity_id is the UUID `id` column; payload includes `id`.
        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::ActivityImportProfile,
                "link-uuid-001".to_string(),
                SyncOperation::Create,
                "evt-import-profile-new".to_string(),
                "2026-02-19T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "link-uuid-001",
                    "accountId": "acc-import-profile",
                    "importType": "ACTIVITY",
                    "templateId": "tmpl-import-profile",
                    "createdAt": "2026-02-19 00:00:00",
                    "updatedAt": "2026-02-19 00:00:00"
                }),
            )
            .await
            .expect("apply import profile create");
        assert!(applied, "expected import profile create to apply");

        let template_id_value: String = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-import-profile"))
            .filter(import_account_templates::context_kind.eq("CSV_ACTIVITY"))
            .select(import_account_templates::template_id)
            .first(&mut conn)
            .expect("import account template row");
        assert_eq!(template_id_value, "tmpl-import-profile");

        // Legacy format (pre-id-column): entity_id was the account_id UUID, no `id` in payload.
        // The generic replay injects `id = entity_id`, so this maps cleanly for migrated rows
        // (migration sets id = account_id for all pre-existing rows).
        insert_account_for_test(&mut conn, "acc-import-legacy").expect("insert account");
        let applied_legacy = repo
            .apply_remote_event_lww(
                SyncEntity::ActivityImportProfile,
                "acc-import-legacy".to_string(), // old format: entity_id = account_id
                SyncOperation::Create,
                "evt-import-profile-legacy".to_string(),
                "2026-02-19T00:00:00Z".to_string(),
                2,
                serde_json::json!({
                    // no "id" field — legacy payload
                    "accountId": "acc-import-legacy",
                    "importType": "ACTIVITY",
                    "templateId": "tmpl-import-profile",
                    "createdAt": "2026-02-19 00:00:00",
                    "updatedAt": "2026-02-19 00:00:00"
                }),
            )
            .await
            .expect("apply legacy import profile create");
        assert!(
            applied_legacy,
            "expected legacy import profile create to apply"
        );

        let legacy_id: String = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-import-legacy"))
            .select(import_account_templates::id)
            .first(&mut conn)
            .expect("legacy import account template row");
        // id was injected from entity_id (= account_id), matching migration behaviour
        assert_eq!(legacy_id, "acc-import-legacy");
    }

    #[tokio::test]
    async fn replay_updates_import_profile_with_stable_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-import-update").expect("insert account");

        diesel::insert_into(import_templates::table)
            .values(vec![
                (
                    import_templates::id.eq("tmpl-import-a"),
                    import_templates::name.eq("Broker Mapping A"),
                    import_templates::scope.eq("ACCOUNT"),
                    import_templates::config.eq("{\"rules\":[]}"),
                    import_templates::created_at.eq(chrono::NaiveDateTime::parse_from_str(
                        "2026-02-19 00:00:00",
                        "%Y-%m-%d %H:%M:%S",
                    )
                    .unwrap()),
                    import_templates::updated_at.eq(chrono::NaiveDateTime::parse_from_str(
                        "2026-02-19 00:00:00",
                        "%Y-%m-%d %H:%M:%S",
                    )
                    .unwrap()),
                ),
                (
                    import_templates::id.eq("tmpl-import-b"),
                    import_templates::name.eq("Broker Mapping B"),
                    import_templates::scope.eq("ACCOUNT"),
                    import_templates::config.eq("{\"rules\":[]}"),
                    import_templates::created_at.eq(chrono::NaiveDateTime::parse_from_str(
                        "2026-02-19 00:00:00",
                        "%Y-%m-%d %H:%M:%S",
                    )
                    .unwrap()),
                    import_templates::updated_at.eq(chrono::NaiveDateTime::parse_from_str(
                        "2026-02-19 00:00:00",
                        "%Y-%m-%d %H:%M:%S",
                    )
                    .unwrap()),
                ),
            ])
            .execute(&mut conn)
            .expect("insert templates");

        let created = repo
            .apply_remote_event_lww(
                SyncEntity::ActivityImportProfile,
                "link-uuid-stable".to_string(),
                SyncOperation::Create,
                "evt-import-profile-create".to_string(),
                "2026-02-19T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "link-uuid-stable",
                    "accountId": "acc-import-update",
                    "importType": "ACTIVITY",
                    "templateId": "tmpl-import-a",
                    "createdAt": "2026-02-19 00:00:00",
                    "updatedAt": "2026-02-19 00:00:00"
                }),
            )
            .await
            .expect("apply import profile create");
        assert!(created, "expected import profile create to apply");

        let updated = repo
            .apply_remote_event_lww(
                SyncEntity::ActivityImportProfile,
                "link-uuid-stable".to_string(),
                SyncOperation::Update,
                "evt-import-profile-update".to_string(),
                "2026-02-19T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "id": "link-uuid-stable",
                    "accountId": "acc-import-update",
                    "importType": "ACTIVITY",
                    "templateId": "tmpl-import-b",
                    "createdAt": "2026-02-19 00:00:00",
                    "updatedAt": "2026-02-19 00:00:01"
                }),
            )
            .await
            .expect("apply import profile update");
        assert!(updated, "expected import profile update to apply");

        let row_count: i64 = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-import-update"))
            .filter(import_account_templates::context_kind.eq("CSV_ACTIVITY"))
            .select(count_star())
            .first(&mut conn)
            .expect("import account template count");
        assert_eq!(row_count, 1, "update should not duplicate the link row");

        let (link_id, template_id): (String, String) = import_account_templates::table
            .filter(import_account_templates::account_id.eq("acc-import-update"))
            .filter(import_account_templates::context_kind.eq("CSV_ACTIVITY"))
            .select((
                import_account_templates::id,
                import_account_templates::template_id,
            ))
            .first(&mut conn)
            .expect("import account template row");
        assert_eq!(link_id, "link-uuid-stable");
        assert_eq!(template_id, "tmpl-import-b");
    }

    fn account_payload_with_platform(account_id: &str, platform_id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": account_id,
            "name": "Linked Account",
            "account_type": "cash",
            "group": serde_json::Value::Null,
            "currency": "USD",
            "is_default": false,
            "is_active": true,
            "platform_id": platform_id,
            "account_number": serde_json::Value::Null,
            "meta": serde_json::Value::Null,
            "provider": serde_json::Value::Null,
            "provider_account_id": serde_json::Value::Null,
            "is_archived": false,
            "tracking_mode": "portfolio"
        })
    }

    fn stored_platform_id(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) -> Option<String> {
        let mut conn = get_connection(pool).expect("conn");
        accounts::table
            .filter(accounts::id.eq(account_id))
            .select(accounts::platform_id)
            .first(&mut conn)
            .expect("account row")
    }

    /// A manual account linked to a Connect platform syncs to a device that
    /// lacks that platform: the account is kept without the link instead of
    /// being dead-lettered, in a page and in the per-event fallback.
    #[tokio::test]
    async fn replay_keeps_an_account_whose_institution_is_missing_without_the_link() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::Account,
                "acc-connect-link".to_string(),
                SyncOperation::Create,
                "evt-account-connect-link".to_string(),
                "2026-11-29T00:00:00Z".to_string(),
                1,
                account_payload_with_platform("acc-connect-link", "QUESTRADE"),
            )])
            .await
            .expect("apply batch");
        assert_eq!(applied, 1, "applied, not dead-lettered");
        assert_eq!(count_account_rows(&pool, "acc-connect-link"), 1);
        assert_eq!(stored_platform_id(&pool, "acc-connect-link"), None);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-connect-single".to_string(),
                SyncOperation::Create,
                "evt-account-connect-single".to_string(),
                "2026-11-29T00:00:01Z".to_string(),
                2,
                account_payload_with_platform("acc-connect-single", "QUESTRADE"),
            )
            .await
            .expect("apply single event");
        assert!(applied);
        assert_eq!(stored_platform_id(&pool, "acc-connect-single"), None);
    }

    /// Another device's edit to its copy of a broker account lands on this
    /// device's copy, and a missing institution clears only the link there, in
    /// a page and on its own; no second copy is added. Another broker account
    /// still loses only the link.
    #[tokio::test]
    async fn replay_clears_a_missing_institution_on_this_devices_broker_account_copy() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-local", "broker-1");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let payload = |id: &str, provider: &str, broker_id: &str| {
            let mut payload = account_payload_with_platform(id, "QUESTRADE");
            payload["provider"] = serde_json::json!(provider);
            payload["provider_account_id"] = serde_json::json!(broker_id);
            payload
        };

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::Account,
                "acc-remote-page".to_string(),
                SyncOperation::Update,
                "evt-copy-page".to_string(),
                "2026-11-29T00:00:00Z".to_string(),
                1,
                payload("acc-remote-page", "SNAPTRADE", "broker-1"),
            )])
            .await
            .expect("apply page");
        assert_eq!(applied, 1);
        assert_eq!(count_account_rows(&pool, "acc-remote-page"), 0);
        assert_eq!(stored_platform_id(&pool, "acc-local"), None);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-remote-single".to_string(),
                SyncOperation::Update,
                "evt-copy-single".to_string(),
                "2026-11-29T00:00:01Z".to_string(),
                2,
                payload("acc-remote-single", "SNAPTRADE", "broker-1"),
            )
            .await
            .expect("apply single event");
        assert!(applied);
        assert_eq!(count_account_rows(&pool, "acc-remote-single"), 0);
        assert_eq!(stored_platform_id(&pool, "acc-local"), None);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-other-broker-id".to_string(),
                SyncOperation::Update,
                "evt-acc-other-broker-id".to_string(),
                "2026-11-29T00:00:02Z".to_string(),
                3,
                payload("acc-other-broker-id", "SNAPTRADE", "broker-2"),
            )
            .await
            .expect("the writer still works");
        assert!(applied);
        assert_eq!(stored_platform_id(&pool, "acc-other-broker-id"), None);
    }

    /// Only the replayed account is checked: one that was already broken does
    /// not refuse another account's valid change.
    #[tokio::test]
    async fn replay_of_one_account_ignores_another_accounts_missing_institution() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-broken").expect("account");
            conn.batch_execute(
                "PRAGMA foreign_keys = OFF;
                 UPDATE accounts SET platform_id = 'GONE' WHERE id = 'acc-broken';
                 PRAGMA foreign_keys = ON;",
            )
            .expect("orphan the link");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-valid".to_string(),
                SyncOperation::Update,
                "evt-acc-valid".to_string(),
                "2026-11-29T00:00:00Z".to_string(),
                1,
                account_payload_with_platform("acc-valid", "QUESTRADE"),
            )
            .await
            .expect("apply the valid account");
        assert!(applied);
        assert_eq!(stored_platform_id(&pool, "acc-valid"), None);
        assert_eq!(
            stored_platform_id(&pool, "acc-broken").as_deref(),
            Some("GONE")
        );
    }

    /// The link is cleared when a paired device deletes the institution.
    #[tokio::test]
    async fn replay_of_a_deleted_institution_keeps_its_accounts() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO platforms (id, name, url, kind) VALUES ('bank', 'Bank', '', 'INSTITUTION')",
            )
            .execute(&mut conn)
            .expect("platform");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.apply_remote_event_lww(
            SyncEntity::Account,
            "acc-bank".to_string(),
            SyncOperation::Create,
            "evt-account-bank".to_string(),
            "2026-11-29T00:00:00Z".to_string(),
            1,
            account_payload_with_platform("acc-bank", "bank"),
        )
        .await
        .expect("apply account");
        assert_eq!(
            stored_platform_id(&pool, "acc-bank").as_deref(),
            Some("bank")
        );

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::Platform,
                "bank".to_string(),
                SyncOperation::Delete,
                "evt-platform-bank-delete".to_string(),
                "2026-11-29T00:00:01Z".to_string(),
                2,
                serde_json::json!({ "id": "bank" }),
            )])
            .await
            .expect("apply delete");
        assert_eq!(applied, 1);
        assert_eq!(count_platform_rows(&pool, "bank"), 0);
        assert_eq!(stored_platform_id(&pool, "acc-bank"), None);
    }

    /// The link is kept when this device has the institution.
    #[tokio::test]
    async fn replay_keeps_the_link_to_an_institution_this_device_has() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO platforms (id, name, url, kind) VALUES ('QUESTRADE', 'Questrade', '', 'BROKERAGE')",
            )
            .execute(&mut conn)
            .expect("platform");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.apply_remote_event_lww(
            SyncEntity::Account,
            "acc-connect-present".to_string(),
            SyncOperation::Create,
            "evt-account-connect-present".to_string(),
            "2026-11-29T00:00:00Z".to_string(),
            1,
            account_payload_with_platform("acc-connect-present", "QUESTRADE"),
        )
        .await
        .expect("apply");
        assert_eq!(
            stored_platform_id(&pool, "acc-connect-present").as_deref(),
            Some("QUESTRADE")
        );
    }

    #[tokio::test]
    async fn replay_batch_applies_out_of_order_account_and_platform_events() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                (
                    SyncEntity::Account,
                    "acc-batch-platform".to_string(),
                    SyncOperation::Create,
                    "evt-account-create".to_string(),
                    "2026-02-17T00:00:00Z".to_string(),
                    10,
                    serde_json::json!({
                        "id": "acc-batch-platform",
                        "name": "Batch Account",
                        "account_type": "cash",
                        "group": serde_json::Value::Null,
                        "currency": "USD",
                        "is_default": false,
                        "is_active": true,
                        "platform_id": "platform-batch",
                        "account_number": serde_json::Value::Null,
                        "meta": serde_json::Value::Null,
                        "provider": serde_json::Value::Null,
                        "provider_account_id": serde_json::Value::Null,
                        "is_archived": false,
                        "tracking_mode": "portfolio"
                    }),
                ),
                (
                    SyncEntity::Platform,
                    "platform-batch".to_string(),
                    SyncOperation::Create,
                    "evt-platform-create".to_string(),
                    "2026-02-17T00:00:01Z".to_string(),
                    11,
                    serde_json::json!({
                        "id": "platform-batch",
                        "name": "Batch Platform",
                        "url": "https://batch.example",
                        "external_id": serde_json::Value::Null,
                        "kind": "BROKERAGE",
                        "website_url": serde_json::Value::Null,
                        "logo_url": serde_json::Value::Null
                    }),
                ),
            ])
            .await
            .expect("apply replay batch");

        assert_eq!(applied, 2, "both events should apply in one batch");
        assert_eq!(count_account_rows(&pool, "acc-batch-platform"), 1);
        assert_eq!(count_platform_rows(&pool, "platform-batch"), 1);

        let mut conn = get_connection(&pool).expect("conn");
        let account_platform_id: Option<String> = accounts::table
            .filter(accounts::id.eq("acc-batch-platform"))
            .select(accounts::platform_id)
            .first(&mut conn)
            .expect("account row");
        assert_eq!(account_platform_id.as_deref(), Some("platform-batch"));
    }

    #[tokio::test]
    async fn snapshot_export_returns_sqlite_image() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-export").expect("insert account");

        let payload = repo
            .export_snapshot_sqlite_image(vec!["accounts".to_string()])
            .await
            .expect("export snapshot");
        assert!(
            payload.starts_with(b"SQLite format 3\0"),
            "expected exported payload to be sqlite image"
        );
    }

    #[tokio::test]
    async fn snapshot_round_trip_preserves_quotes_and_broker_holdings() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-export-filter").expect("insert account");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, name, display_code, notes, metadata, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, instrument_exchange_mic, provider_config, created_at, updated_at)
             VALUES ('asset-export-filter', 'INVESTMENT', 'Export Asset', 'EXPA', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert asset");

        diesel::sql_query(format!(
            "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source)
             VALUES
             ('11111111-1111-4111-8111-111111111111', 'acc-export-filter', '2026-01-01', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY'),
             ('22222222-2222-4222-8222-222222222222', 'acc-export-filter', '2026-01-02', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-02T00:00:00Z', '0', '0', '0', 'BROKER_IMPORTED'),
             ('33333333-3333-4333-8333-333333333333', 'acc-export-filter', '2026-01-03', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-03T00:00:00Z', '0', '0', '0', 'CALCULATED'),
             ('66666666-6666-4666-8666-666666666666', '{}', '2026-01-04', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-04T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY')",
            escape_sqlite_str("orphan-export-filter")
        ))
        .execute(&mut conn)
        .expect("insert snapshots");

        diesel::sql_query(
            "INSERT INTO quotes (id, asset_id, day, source, open, high, low, close, adjclose, volume, currency, notes, created_at, timestamp)
             VALUES
             ('44444444-4444-4444-8444-444444444444', 'asset-export-filter', '2026-01-01', 'MANUAL', NULL, NULL, NULL, '100', NULL, NULL, 'USD', NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
             ('55555555-5555-4555-8555-555555555555', 'asset-export-filter', '2026-01-02', 'YAHOO', NULL, NULL, NULL, '101', NULL, NULL, 'USD', NULL, '2026-01-02T00:00:00Z', '2026-01-02T00:00:00Z')",
        )
        .execute(&mut conn)
        .expect("insert quotes");

        conn.batch_execute(
            "UPDATE holdings_snapshots SET cash_balances = '{\"USD\":\"125\"}', cash_total_account_currency = '125', cash_total_base_currency = '125'
             WHERE source = 'BROKER_IMPORTED';
             INSERT INTO snapshot_positions (snapshot_id, asset_id, quantity, average_cost, total_cost_basis, currency, inception_date, is_alternative, contract_multiplier, created_at, last_updated)
             VALUES ('22222222-2222-4222-8222-222222222222', 'asset-export-filter', '3', '10', '30', 'USD', '2026-01-01T00:00:00Z', 0, '1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        ).expect("insert retained broker position and cash");

        let payload = repo
            .export_snapshot_sqlite_image(vec![
                "accounts".to_string(),
                "assets".to_string(),
                "holdings_snapshots".to_string(),
                "snapshot_positions".to_string(),
                "quotes".to_string(),
            ])
            .await
            .expect("export snapshot with filters");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");
        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");

        let snapshot_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM holdings_snapshots")
                .get_result(&mut exported_conn)
                .expect("count snapshot rows");
        assert_eq!(
            snapshot_count.c, 2,
            "manual and broker snapshots should export; calculated rows stay local"
        );

        let broker_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE source = 'BROKER_IMPORTED'",
        )
        .get_result(&mut exported_conn)
        .expect("count broker snapshots");
        assert_eq!(broker_count.c, 1, "retained broker snapshots should export");

        let calculated_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE source = 'CALCULATED'",
        )
        .get_result(&mut exported_conn)
        .expect("count calculated snapshots");
        assert_eq!(
            calculated_count.c, 0,
            "calculated snapshots should not export"
        );

        let quote_count: CountRow = diesel::sql_query("SELECT COUNT(*) AS c FROM quotes")
            .get_result(&mut exported_conn)
            .expect("count quote rows");
        assert_eq!(quote_count.c, 2, "all quotes should export");

        let provider_quote_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM quotes WHERE source != 'MANUAL'")
                .get_result(&mut exported_conn)
                .expect("count provider quote rows");
        assert_eq!(provider_quote_count.c, 1, "provider quotes should export");
        drop(exported_conn);

        use crate::market_data::QuoteDB;
        use crate::schema::quotes;

        let expected_quotes = quotes::table
            .order(quotes::id)
            .load::<QuoteDB>(&mut conn)
            .expect("source quotes");
        let (target_pool, target_writer, _target_dir) = setup_db();
        let target_repo = AppSyncRepository::new(target_pool.clone(), target_writer);
        target_repo
            .restore_snapshot_tables_from_file(
                exported_path.to_string_lossy().to_string(),
                vec![
                    "accounts".to_string(),
                    "assets".to_string(),
                    "holdings_snapshots".to_string(),
                    "snapshot_positions".to_string(),
                    "quotes".to_string(),
                ],
                0,
                "quote-restore-device".to_string(),
                Some(1),
            )
            .await
            .expect("restore into fresh database");
        let mut target_conn = get_connection(&target_pool).expect("target conn");
        let restored_quotes = quotes::table
            .order(quotes::id)
            .load::<QuoteDB>(&mut target_conn)
            .expect("restored quotes");
        assert_eq!(restored_quotes, expected_quotes);

        let restored_broker: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM holdings_snapshots h
             JOIN snapshot_positions p ON p.snapshot_id = h.id
             JOIN accounts a ON a.id = h.account_id
             WHERE h.source = 'BROKER_IMPORTED' AND h.cash_total_account_currency = '125'
               AND p.quantity = '3' AND p.total_cost_basis = '30'
               AND a.provider_account_id IS NULL",
        )
        .get_result(&mut target_conn)
        .expect("restored disconnected broker data");
        assert_eq!(restored_broker.c, 1);

        // Restoring over existing provider quotes must replace them without
        // duplicate-key failures or retaining locally changed prices.
        diesel::update(quotes::table.filter(quotes::source.eq("YAHOO")))
            .set(quotes::close.eq("999"))
            .execute(&mut target_conn)
            .expect("change target provider quote");
        drop(target_conn);
        // Each download is staged in its own file by the restore runtime.
        let next_snapshot_path = exported_dir.path().join("next-snapshot.db");
        std::fs::copy(&exported_path, &next_snapshot_path).expect("stage next snapshot");
        target_repo
            .restore_snapshot_tables_from_file(
                next_snapshot_path.to_string_lossy().to_string(),
                vec!["quotes".to_string()],
                0,
                "quote-restore-device".to_string(),
                Some(1),
            )
            .await
            .expect("restore over existing quotes");
        let mut target_conn = get_connection(&target_pool).expect("target conn");
        let restored_quotes = quotes::table
            .order(quotes::id)
            .load::<QuoteDB>(&mut target_conn)
            .expect("replaced quotes");
        assert_eq!(restored_quotes, expected_quotes);

        // Snapshot inclusion must not expand the incremental quote policy.
        use crate::sync::SyncOutboxModel;
        for quote in restored_quotes {
            assert_eq!(
                quote.should_sync_outbox(SyncOperation::Update),
                quote.source == "MANUAL"
            );
        }
    }

    #[tokio::test]
    async fn snapshot_export_skips_orphan_portfolio_accounts() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-export-portfolio").expect("insert account");
        insert_portfolio_for_test(&mut conn, "portfolio-export", "Export Portfolio")
            .expect("insert portfolio");
        insert_portfolio_account_for_test(
            &mut conn,
            "membership-export-valid",
            "portfolio-export",
            "acc-export-portfolio",
            0,
        )
        .expect("insert valid membership");
        insert_orphan_portfolio_account_for_test(
            &mut conn,
            "membership-export-orphan",
            "portfolio-export",
            "acc-export-missing",
        );
        drop(conn);

        let payload = repo
            .export_snapshot_sqlite_image(vec!["portfolio_accounts".to_string()])
            .await
            .expect("export portfolio memberships");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("portfolio-accounts-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");
        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");

        let membership_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM portfolio_accounts")
                .get_result(&mut exported_conn)
                .expect("count memberships");
        assert_eq!(membership_count.c, 1);

        let orphan_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM portfolio_accounts WHERE id = 'membership-export-orphan'",
        )
        .get_result(&mut exported_conn)
        .expect("count orphan membership");
        assert_eq!(orphan_count.c, 0);
    }

    /// A snapshot taken and restored at the same schema version keeps the
    /// source's description beside the user's note.
    #[tokio::test]
    async fn snapshot_round_trip_keeps_activity_descriptions() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-description").expect("insert account");
        insert_activity_for_snapshot_filter_test(
            &mut conn,
            "csv-description",
            "acc-description",
            "CSV",
            None,
            None,
            0,
        )
        .expect("insert activity");
        diesel::update(activities::table.find("csv-description"))
            .set((
                activities::description.eq("CARD TESCO STORES 3021"),
                activities::notes.eq("Weekly shop"),
            ))
            .execute(&mut conn)
            .expect("describe activity");
        drop(conn);

        let tables = vec!["accounts".to_string(), "activities".to_string()];
        let payload = repo
            .export_snapshot_sqlite_image(tables.clone())
            .await
            .expect("export snapshot");
        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("description-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");

        let (restored_pool, restored_writer, _restored_dir) = setup_db();
        let restored_repo = AppSyncRepository::new(restored_pool.clone(), restored_writer);
        restored_repo
            .restore_snapshot_tables_from_file(
                exported_path.to_string_lossy().to_string(),
                tables,
                1,
                "device-restored".to_string(),
                Some(1),
            )
            .await
            .expect("restore snapshot");

        let mut restored_conn = get_connection(&restored_pool).expect("conn");
        let (notes, description) = activities::table
            .find("csv-description")
            .select((activities::notes, activities::description))
            .first::<(Option<String>, Option<String>)>(&mut restored_conn)
            .expect("restored activity");
        assert_eq!(notes.as_deref(), Some("Weekly shop"));
        assert_eq!(description.as_deref(), Some("CARD TESCO STORES 3021"));
    }

    #[tokio::test]
    async fn snapshot_export_preserves_broker_activity_sidecars() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-activity-sidecar").expect("insert account");
        insert_broker_import_run_for_test(
            &mut conn,
            "broker-import-sidecar",
            "acc-activity-sidecar",
        )
        .expect("insert broker import run");
        insert_activity_for_snapshot_filter_test(
            &mut conn,
            "manual-activity-sidecar",
            "acc-activity-sidecar",
            "MANUAL",
            None,
            None,
            0,
        )
        .expect("insert manual activity");
        insert_activity_for_snapshot_filter_test(
            &mut conn,
            "broker-activity-sidecar",
            "acc-activity-sidecar",
            "SNAPTRADE",
            Some("broker-import-sidecar"),
            Some("broker-record-sidecar"),
            1,
        )
        .expect("insert user-modified broker activity");
        insert_spending_event_for_snapshot_filter_test(&mut conn, "event-sidecar")
            .expect("insert event");
        insert_activity_sidecars_for_snapshot_filter_test(
            &mut conn,
            "manual-activity-sidecar",
            "manual-sidecar",
            "event-sidecar",
        )
        .expect("insert manual sidecars");
        insert_activity_sidecars_for_snapshot_filter_test(
            &mut conn,
            "broker-activity-sidecar",
            "broker-sidecar",
            "event-sidecar",
        )
        .expect("insert broker sidecars");
        drop(conn);

        let payload = repo
            .export_snapshot_sqlite_image(vec![
                "activities".to_string(),
                "spending_event_types".to_string(),
                "spending_events".to_string(),
                "activity_taxonomy_assignments".to_string(),
                "spending_activity_events".to_string(),
            ])
            .await
            .expect("export activity sidecar snapshot");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("activity-sidecars-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");
        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");

        let activity_count: CountRow = diesel::sql_query("SELECT COUNT(*) AS c FROM activities")
            .get_result(&mut exported_conn)
            .expect("count activities");
        assert_eq!(activity_count.c, 2);

        let broker_activity_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM activities WHERE id = 'broker-activity-sidecar'",
        )
        .get_result(&mut exported_conn)
        .expect("count broker activity");
        assert_eq!(broker_activity_count.c, 1);

        let assignment_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM activity_taxonomy_assignments")
                .get_result(&mut exported_conn)
                .expect("count activity assignments");
        assert_eq!(assignment_count.c, 2);

        let broker_assignment_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM activity_taxonomy_assignments WHERE activity_id = 'broker-activity-sidecar'",
        )
        .get_result(&mut exported_conn)
        .expect("count broker activity assignment");
        assert_eq!(broker_assignment_count.c, 1);

        let event_tag_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM spending_activity_events")
                .get_result(&mut exported_conn)
                .expect("count activity event tags");
        assert_eq!(event_tag_count.c, 2);

        let broker_event_tag_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM spending_activity_events WHERE activity_id = 'broker-activity-sidecar'",
        )
        .get_result(&mut exported_conn)
        .expect("count broker activity event tag");
        assert_eq!(broker_event_tag_count.c, 1);
    }

    #[tokio::test]
    async fn snapshot_upload_validation_fails_with_portfolio_repair_message() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_portfolio_for_test(&mut conn, "portfolio-upload", "Retirement")
            .expect("insert portfolio");
        insert_orphan_portfolio_account_for_test(
            &mut conn,
            "membership-upload-orphan",
            "portfolio-upload",
            "acc-upload-missing",
        );
        drop(conn);

        let err = repo
            .validate_snapshot_upload_integrity(vec!["portfolio_accounts".to_string()])
            .await
            .expect_err("upload validation should fail");
        let message = err.to_string();

        assert!(
            message.contains("Portfolio \"Retirement\" contains a deleted account link"),
            "{message}"
        );
        assert!(message.contains("Settings > Portfolios"), "{message}");
        assert!(message.contains("acc-upload-missing"), "{message}");
    }

    #[tokio::test]
    async fn snapshot_upload_validation_ignores_missing_portfolio_memberships() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-upload-existing").expect("insert account");
        insert_missing_portfolio_account_for_test(
            &mut conn,
            "membership-upload-missing-portfolio",
            "portfolio-upload-missing",
            "acc-upload-existing",
        );
        drop(conn);

        repo.validate_snapshot_upload_integrity(vec!["portfolio_accounts".to_string()])
            .await
            .expect("missing portfolio membership should be skipped by snapshot upload validation");
    }

    #[tokio::test]
    async fn snapshot_round_trip_preserves_csv_and_broker_import_parents() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }
        #[derive(diesel::QueryableByName)]
        struct ImportRunIdRow {
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
            import_run_id: Option<String>,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-activity-broker-parent").expect("insert account");
        conn.batch_execute(
            "INSERT INTO import_runs
             (id, account_id, source_system, run_type, mode, status, started_at, finished_at,
              review_mode, applied_at, checkpoint_in, checkpoint_out, summary, warnings, error, created_at, updated_at)
             VALUES
             ('run-csv-parent', 'acc-activity-broker-parent', 'CSV', 'IMPORT',
              'INCREMENTAL', 'APPLIED', '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z',
              'NEVER', '2026-02-12T00:01:00Z', NULL, NULL, NULL, NULL, NULL,
              '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z'),
             ('run-broker-parent', 'acc-activity-broker-parent', 'SNAPTRADE', 'SYNC',
              'INCREMENTAL', 'APPLIED', '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z',
              'NEVER', '2026-02-12T00:01:00Z', NULL, NULL, NULL, NULL, NULL,
              '2026-02-12T00:00:00Z', '2026-02-12T00:01:00Z');
             INSERT INTO activities
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, status,
              activity_date, settlement_date, quantity, unit_price, amount, fee, currency, fx_rate, notes, metadata,
              source_system, source_record_id, source_group_id, idempotency_key, import_run_id, is_user_modified,
              needs_review, created_at, updated_at)
             VALUES
             ('activity-csv-imported', 'acc-activity-broker-parent', NULL, 'DEPOSIT',
              NULL, NULL, NULL, 'COMPLETED', '2026-02-12', NULL, NULL, NULL, '100.00',
              NULL, 'USD', NULL, NULL, NULL, 'CSV', 'csv-row-1', NULL, NULL,
              'run-csv-parent', 0, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z'),
             ('activity-broker-modified', 'acc-activity-broker-parent', NULL, 'DEPOSIT',
              NULL, NULL, NULL, 'COMPLETED', '2026-02-12', NULL, NULL, NULL, '100.00',
              NULL, 'USD', NULL, NULL, NULL, 'SNAPTRADE', 'broker-row-1', NULL, NULL,
              'run-broker-parent', 1, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
        )
        .expect("insert csv and broker activities");

        let payload = repo
            .export_snapshot_sqlite_image(vec![
                "accounts".to_string(),
                "import_runs".to_string(),
                "activities".to_string(),
            ])
            .await
            .expect("export snapshot");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");

        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");
        let exported_run_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM import_runs")
                .get_result(&mut exported_conn)
                .expect("count exported import runs");
        assert_eq!(exported_run_count.c, 2);
        let exported_activity_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM activities")
                .get_result(&mut exported_conn)
                .expect("count exported activities");
        assert_eq!(exported_activity_count.c, 2);
        let exported_activity: ImportRunIdRow = diesel::sql_query(
            "SELECT import_run_id FROM activities WHERE id = 'activity-csv-imported'",
        )
        .get_result(&mut exported_conn)
        .expect("load exported activity");
        assert_eq!(
            exported_activity.import_run_id.as_deref(),
            Some("run-csv-parent")
        );
        let exported_broker_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM import_runs WHERE id = 'run-broker-parent'
             UNION ALL
             SELECT COUNT(*) AS c FROM activities WHERE id = 'activity-broker-modified'",
        )
        .get_results::<CountRow>(&mut exported_conn)
        .expect("count exported broker rows")
        .into_iter()
        .fold(CountRow { c: 0 }, |mut acc, row| {
            acc.c += row.c;
            acc
        });
        assert_eq!(exported_broker_count.c, 2);
        drop(exported_conn);

        let (restore_pool, restore_writer, _restore_dir) = setup_db();
        let restore_repo = AppSyncRepository::new(restore_pool.clone(), restore_writer);
        restore_repo
            .restore_snapshot_tables_from_file(
                exported_path.to_string_lossy().to_string(),
                vec![
                    "activities".to_string(),
                    "import_runs".to_string(),
                    "accounts".to_string(),
                ],
                203,
                "device-activity-broker-parent".to_string(),
                Some(1),
            )
            .await
            .expect("restore snapshot");

        let mut restore_conn = get_connection(&restore_pool).expect("conn");
        let restored_activity: ImportRunIdRow = diesel::sql_query(
            "SELECT import_run_id FROM activities WHERE id = 'activity-csv-imported'",
        )
        .get_result(&mut restore_conn)
        .expect("load restored activity");
        assert_eq!(
            restored_activity.import_run_id.as_deref(),
            Some("run-csv-parent")
        );
        let restored_run_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM import_runs WHERE id = 'run-csv-parent'")
                .get_result(&mut restore_conn)
                .expect("count restored import run");
        assert_eq!(restored_run_count.c, 1);
        let restored_broker_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM import_runs WHERE id = 'run-broker-parent'
             UNION ALL
             SELECT COUNT(*) AS c FROM activities WHERE id = 'activity-broker-modified'",
        )
        .get_results::<CountRow>(&mut restore_conn)
        .expect("count restored broker rows")
        .into_iter()
        .fold(CountRow { c: 0 }, |mut acc, row| {
            acc.c += row.c;
            acc
        });
        assert_eq!(restored_broker_count.c, 2);
    }

    #[tokio::test]
    async fn snapshot_export_restores_allocation_weights_for_custom_taxonomy() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        conn.batch_execute(
            "INSERT INTO taxonomies
             (id, name, color, description, is_system, is_single_select, sort_order, created_at, updated_at, scope)
             VALUES ('taxonomy-allocation-custom', 'Allocation Custom', '#000000', NULL, 0, 0, 0,
                     '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z', 'asset');
             INSERT INTO taxonomy_categories
             (id, taxonomy_id, parent_id, name, key, color, description, sort_order, created_at, updated_at, icon)
             VALUES ('category-allocation-custom', 'taxonomy-allocation-custom', NULL, 'Growth', 'growth',
                     '#000000', NULL, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z', NULL);
             INSERT INTO allocation_targets
             (id, name, scope_type, scope_id, taxonomy_id, trigger_type, drift_band_bps, rebalance_goal,
              min_trade_amount, whole_shares_only, allow_sells, created_at, updated_at, archived_at)
             VALUES ('target-allocation-custom', 'Custom Allocation', 'all', NULL, 'taxonomy-allocation-custom',
                     'threshold', 500, 'nearest_band', '0', 0, 0,
                     '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z', NULL);
             INSERT INTO allocation_target_weights
             (id, target_id, taxonomy_id, category_id, target_bps, is_locked, is_required, created_at, updated_at)
             VALUES ('weight-allocation-custom', 'target-allocation-custom', 'taxonomy-allocation-custom',
                     'category-allocation-custom', 10000, 0, 1,
                     '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
        )
        .expect("insert allocation target with custom taxonomy");

        let payload = repo
            .export_snapshot_sqlite_image(vec![
                "taxonomies".to_string(),
                "taxonomy_categories".to_string(),
                "allocation_targets".to_string(),
                "allocation_target_weights".to_string(),
            ])
            .await
            .expect("export snapshot");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");

        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");
        let exported_category_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c
             FROM taxonomy_categories
             WHERE taxonomy_id = 'taxonomy-allocation-custom'
               AND id = 'category-allocation-custom'",
        )
        .get_result(&mut exported_conn)
        .expect("count exported custom taxonomy category");
        assert_eq!(exported_category_count.c, 1);
        drop(exported_conn);

        let (restore_pool, restore_writer, _restore_dir) = setup_db();
        let restore_repo = AppSyncRepository::new(restore_pool.clone(), restore_writer);
        restore_repo
            .restore_snapshot_tables_from_file(
                exported_path.to_string_lossy().to_string(),
                vec![
                    "allocation_target_weights".to_string(),
                    "allocation_targets".to_string(),
                    "taxonomy_categories".to_string(),
                    "taxonomies".to_string(),
                ],
                202,
                "device-allocation-custom".to_string(),
                Some(1),
            )
            .await
            .expect("restore allocation snapshot");

        let mut restore_conn = get_connection(&restore_pool).expect("conn");
        let weight_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c
             FROM allocation_target_weights
             WHERE id = 'weight-allocation-custom'",
        )
        .get_result(&mut restore_conn)
        .expect("count restored allocation weight");
        assert_eq!(weight_count.c, 1);
    }

    #[tokio::test]
    async fn snapshot_restore_skips_budget_rows_with_missing_category_dependencies() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        conn.batch_execute(
            "INSERT INTO taxonomy_categories
             (id, taxonomy_id, parent_id, name, key, color, description, sort_order, created_at, updated_at, icon)
             VALUES
             ('cat_future_budget', 'spending_categories', NULL, 'Future Budget Seed', 'future_budget_seed',
              '#000000', NULL, 501, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z', NULL),
             ('budget-category-custom', 'spending_categories', NULL, 'Custom Budget Category', 'custom_budget_category',
              '#000000', NULL, 502, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z', NULL);
             INSERT INTO budget_groups
             (id, name, key, color, icon, sort_order, is_system, created_at, updated_at)
             VALUES
             ('budget-group-custom', 'Custom Budget Group', 'custom-budget-group',
              '#000000', NULL, 502, 0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z');
             INSERT INTO budget_group_assignments
             (id, group_id, taxonomy_id, category_id, is_system, created_at, updated_at)
             VALUES
             ('budget-assignment-future', 'budget-group-custom', 'spending_categories', 'cat_future_budget',
              1, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z'),
             ('budget-assignment-custom', 'budget-group-custom', 'spending_categories', 'budget-category-custom',
              0, '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z');
             INSERT INTO budget_targets
             (id, period_key, target_type, taxonomy_id, category_id, group_id, amount, created_at, updated_at)
             VALUES
             ('budget-target-future', 'default', 'category', 'spending_categories', 'cat_future_budget',
              NULL, '100', '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z'),
             ('budget-target-custom', 'default', 'category', 'spending_categories', 'budget-category-custom',
              NULL, '100', '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z');
             INSERT INTO budget_rollover_settings
             (id, target_type, taxonomy_id, category_id, group_id, enabled, start_month, starting_balance, created_at, updated_at)
             VALUES
             ('budget-rollover-future', 'category', 'spending_categories', 'cat_future_budget',
              NULL, 1, '2026-01', '0', '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z'),
             ('budget-rollover-custom', 'category', 'spending_categories', 'budget-category-custom',
              NULL, 1, '2026-01', '0', '2026-02-12T00:00:00Z', '2026-02-12T00:00:00Z')",
        )
        .expect("insert budget dependency rows");

        let payload = repo
            .export_snapshot_sqlite_image(vec![
                "budget_groups".to_string(),
                "taxonomy_categories".to_string(),
                "budget_group_assignments".to_string(),
                "budget_targets".to_string(),
                "budget_rollover_settings".to_string(),
            ])
            .await
            .expect("export budget snapshot");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("budget-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");

        let (restore_pool, restore_writer, _restore_dir) = setup_db();
        let restore_repo = AppSyncRepository::new(restore_pool.clone(), restore_writer);
        restore_repo
            .restore_snapshot_tables_from_file(
                exported_path.to_string_lossy().to_string(),
                vec![
                    "budget_group_assignments".to_string(),
                    "budget_targets".to_string(),
                    "budget_rollover_settings".to_string(),
                    "taxonomy_categories".to_string(),
                    "budget_groups".to_string(),
                ],
                204,
                "device-budget-dependencies".to_string(),
                Some(1),
            )
            .await
            .expect("restore budget snapshot");

        let mut restore_conn = get_connection(&restore_pool).expect("conn");
        let custom_assignment_count: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c
             FROM budget_group_assignments
             WHERE id = 'budget-assignment-custom'",
        )
        .get_result(&mut restore_conn)
        .expect("count custom budget assignment");
        assert_eq!(custom_assignment_count.c, 1);

        let future_cat_rows: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM budget_group_assignments WHERE id = 'budget-assignment-future'
             UNION ALL
             SELECT COUNT(*) AS c FROM budget_targets WHERE id = 'budget-target-future'
             UNION ALL
             SELECT COUNT(*) AS c FROM budget_rollover_settings WHERE id = 'budget-rollover-future'",
        )
        .get_results::<CountRow>(&mut restore_conn)
        .expect("count restored budget rows for sender cat_ category")
        .into_iter()
        .fold(CountRow { c: 0 }, |mut acc, row| {
            acc.c += row.c;
            acc
        });
        assert_eq!(
            future_cat_rows.c, 3,
            "sender cat_future_budget and all three dependent budget links must survive restore"
        );
    }

    #[tokio::test]
    async fn snapshot_restore_clears_receiver_orphan_budget_rows_and_skips_missing_incoming_parents(
    ) {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        // Export a clean valid snapshot from sender.
        let (sender_pool, sender_writer, _sender_dir) = setup_db();
        let sender_repo = AppSyncRepository::new(sender_pool.clone(), sender_writer);
        let tables = vec![
            "budget_groups".to_string(),
            "taxonomy_categories".to_string(),
            "budget_group_assignments".to_string(),
            "budget_targets".to_string(),
            "budget_rollover_settings".to_string(),
        ];
        let payload = sender_repo
            .export_snapshot_sqlite_image(tables.clone())
            .await
            .expect("export valid budget snapshot");
        let dir = tempdir().expect("tempdir");
        let valid_path = dir.path().join("valid-budget.db");
        std::fs::write(&valid_path, &payload).expect("write valid snapshot");

        // Plant orphaned rows on the receiver (with FKs temporarily off) and verify
        // restore clears all three stale links cleanly and passes FK checks.
        let (recv_pool, recv_writer, _recv_dir) = setup_db();
        let recv_repo = AppSyncRepository::new(recv_pool.clone(), recv_writer);
        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            conn.batch_execute(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO budget_group_assignments (id, group_id, taxonomy_id, category_id, is_system, created_at, updated_at)
                 VALUES ('orphan-assign', 'missing-group', 'spending_categories', 'missing-cat', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO budget_targets (id, period_key, target_type, taxonomy_id, category_id, group_id, amount, created_at, updated_at)
                 VALUES ('orphan-target', 'default', 'category', 'spending_categories', 'missing-cat', NULL, '50', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 INSERT INTO budget_rollover_settings (id, target_type, taxonomy_id, category_id, group_id, enabled, start_month, starting_balance, created_at, updated_at)
                 VALUES ('orphan-rollover', 'category', 'spending_categories', 'missing-cat', NULL, 1, '2026-01', '0', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
                 PRAGMA foreign_keys = ON;",
            )
            .expect("plant receiver orphans");
        }

        recv_repo
            .restore_snapshot_tables_from_file(
                valid_path.to_string_lossy().to_string(),
                tables.clone(),
                205,
                "device-clear-orphans".to_string(),
                Some(1),
            )
            .await
            .expect("restore clears orphaned budget rows");

        {
            let mut conn = get_connection(&recv_pool).expect("recv conn");
            let remaining: CountRow = diesel::sql_query(
                "SELECT (SELECT COUNT(*) FROM budget_group_assignments WHERE id = 'orphan-assign')
                      + (SELECT COUNT(*) FROM budget_targets WHERE id = 'orphan-target')
                      + (SELECT COUNT(*) FROM budget_rollover_settings WHERE id = 'orphan-rollover') AS c",
            )
            .get_result(&mut conn)
            .expect("count remaining orphans");
            assert_eq!(remaining.c, 0);
        }

        // Separately, mutate the snapshot DB to contain an incoming budget target referencing
        // a truly absent category and verify copy filtering skips only the invalid row.
        let bad_incoming_path = dir.path().join("bad-incoming-budget.db");
        std::fs::write(&bad_incoming_path, &payload).expect("write snapshot copy");
        {
            let mut snap_conn =
                SqliteConnection::establish(bad_incoming_path.to_str().expect("path"))
                    .expect("open snapshot");
            snap_conn
                .batch_execute(
                    "INSERT INTO budget_targets (id, period_key, target_type, taxonomy_id, category_id, group_id, amount, created_at, updated_at)
                     VALUES
                     ('incoming-missing-parent', 'default', 'category', 'spending_categories', 'truly-missing-cat', NULL, '99', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                     ('incoming-valid-target', 'default', 'category', 'spending_categories', 'cat_food', NULL, '250', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');",
                )
                .expect("insert incoming rows");
        }

        recv_repo
            .restore_snapshot_tables_from_file(
                bad_incoming_path.to_string_lossy().to_string(),
                tables,
                206,
                "device-skip-missing-incoming".to_string(),
                Some(1),
            )
            .await
            .expect("restore skips missing incoming parent");

        let mut conn = get_connection(&recv_pool).expect("recv conn");
        let missing_incoming: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM budget_targets WHERE id = 'incoming-missing-parent'",
        )
        .get_result(&mut conn)
        .expect("missing incoming count");
        let valid_incoming: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM budget_targets WHERE id = 'incoming-valid-target'",
        )
        .get_result(&mut conn)
        .expect("valid incoming count");
        assert_eq!(missing_incoming.c, 0);
        assert_eq!(valid_incoming.c, 1);
    }

    #[tokio::test]
    async fn snapshot_export_only_includes_allowlisted_settings() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        diesel::replace_into(app_settings::table)
            .values(vec![
                (
                    app_settings::setting_key.eq("spending.enabled"),
                    app_settings::setting_value.eq("true"),
                ),
                (
                    app_settings::setting_key.eq("spending.account_ids"),
                    app_settings::setting_value.eq("[\"acc-1\"]"),
                ),
                (
                    app_settings::setting_key.eq(INSIGHTS_OVERVIEW_LAYOUT_KEY),
                    app_settings::setting_value.eq(r#"{"version":6,"hiddenWidgets":["regions"]}"#),
                ),
                (
                    app_settings::setting_key.eq("spending.excluded_category_ids"),
                    app_settings::setting_value.eq("[\"cat-1\"]"),
                ),
                (
                    app_settings::setting_key.eq(GAIN_COLORS_KEY),
                    app_settings::setting_value.eq("red-up"),
                ),
                (
                    app_settings::setting_key.eq(ACCOUNT_ORDER_KEY),
                    app_settings::setting_value.eq(r#"["b","a"]"#),
                ),
                (
                    app_settings::setting_key.eq(ACCOUNT_GROUP_ORDER_KEY),
                    app_settings::setting_value.eq(r#"["grp:Retirement"]"#),
                ),
                (
                    app_settings::setting_key.eq("theme"),
                    app_settings::setting_value.eq("dark"),
                ),
            ])
            .execute(&mut conn)
            .expect("insert app settings");

        let payload = repo
            .export_snapshot_sqlite_image(vec!["app_settings".to_string()])
            .await
            .expect("export app_settings");

        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("settings-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");
        let mut exported_conn =
            SqliteConnection::establish(exported_path.to_string_lossy().as_ref())
                .expect("open snapshot db");

        let settings_count: CountRow = diesel::sql_query("SELECT COUNT(*) AS c FROM app_settings")
            .get_result(&mut exported_conn)
            .expect("count settings");
        assert_eq!(settings_count.c, 6);

        let theme_count: CountRow =
            diesel::sql_query("SELECT COUNT(*) AS c FROM app_settings WHERE setting_key = 'theme'")
                .get_result(&mut exported_conn)
                .expect("count theme setting");
        assert_eq!(theme_count.c, 0);
        diesel::insert_into(app_settings::table)
            .values((
                app_settings::setting_key.eq("theme"),
                app_settings::setting_value.eq("malicious-remote-theme"),
            ))
            .execute(&mut exported_conn)
            .unwrap();
        drop(exported_conn);
        diesel::update(
            app_settings::table.filter(app_settings::setting_key.eq(INSIGHTS_OVERVIEW_LAYOUT_KEY)),
        )
        .set(app_settings::setting_value.eq(r#"{"version":6,"hiddenWidgets":[]}"#))
        .execute(&mut conn)
        .unwrap();
        diesel::update(app_settings::table.filter(app_settings::setting_key.eq(GAIN_COLORS_KEY)))
            .set(app_settings::setting_value.eq("green-up"))
            .execute(&mut conn)
            .unwrap();
        diesel::update(app_settings::table.filter(app_settings::setting_key.eq(ACCOUNT_ORDER_KEY)))
            .set(app_settings::setting_value.eq("[]"))
            .execute(&mut conn)
            .unwrap();
        diesel::update(
            app_settings::table.filter(app_settings::setting_key.eq(ACCOUNT_GROUP_ORDER_KEY)),
        )
        .set(app_settings::setting_value.eq("[]"))
        .execute(&mut conn)
        .unwrap();
        repo.restore_snapshot_tables_from_file(
            exported_path.to_string_lossy().to_string(),
            vec!["app_settings".to_string()],
            88,
            "settings-device".to_string(),
            Some(1),
        )
        .await
        .unwrap();
        let restored: String = app_settings::table
            .filter(app_settings::setting_key.eq(INSIGHTS_OVERVIEW_LAYOUT_KEY))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(restored, r#"{"version":6,"hiddenWidgets":["regions"]}"#);
        let gain_colors: String = app_settings::table
            .filter(app_settings::setting_key.eq(GAIN_COLORS_KEY))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(gain_colors, "red-up");
        let account_order: String = app_settings::table
            .filter(app_settings::setting_key.eq(ACCOUNT_ORDER_KEY))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(account_order, r#"["b","a"]"#);
        let account_group_order: String = app_settings::table
            .filter(app_settings::setting_key.eq(ACCOUNT_GROUP_ORDER_KEY))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(account_group_order, r#"["grp:Retirement"]"#);
        let excluded_categories: String = app_settings::table
            .filter(app_settings::setting_key.eq("spending.excluded_category_ids"))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(excluded_categories, r#"["cat-1"]"#);
        let theme: String = app_settings::table
            .filter(app_settings::setting_key.eq("theme"))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(
            theme, "dark",
            "Snapshot restore must keep device-local settings"
        );
    }

    #[test]
    fn quote_identifier_escapes_backticks() {
        assert_eq!(quote_identifier("col`name"), "`col``name`");
    }

    #[test]
    fn escape_sqlite_str_escapes_single_quotes() {
        assert_eq!(escape_sqlite_str("O'Brien"), "O''Brien");
    }

    #[test]
    fn json_value_to_sql_literal_handles_injection_attempt() {
        let malicious = serde_json::Value::String("'; DROP TABLE accounts; --".to_string());
        let sql = json_value_to_sql_literal(&malicious);
        assert_eq!(sql, "'''; DROP TABLE accounts; --'");
    }

    #[tokio::test]
    async fn replay_rejects_unknown_columns() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let result = repo
            .apply_remote_event_lww(
                SyncEntity::Account,
                "acc-unknown-col".to_string(),
                SyncOperation::Create,
                "evt-unk-col".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "acc-unknown-col",
                    "nonexistent_column": "value"
                }),
            )
            .await;

        assert!(result.is_err(), "expected unknown column to be rejected");
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("nonexistent_column"),
            "error should mention the bad column: {}",
            err_msg
        );
    }

    #[test]
    fn observed_snapshot_outbox_payloads_are_accepted_by_the_legacy_column_catalog() {
        use crate::portfolio::snapshot::AccountStateSnapshotDB;
        use crate::sync::app_sync::ProjectedChange;
        use crate::sync::SyncOutboxModel;
        use wealthfolio_core::portfolio::snapshot::{AccountStateSnapshot, SnapshotSource};

        let mut conn = SqliteConnection::establish(":memory:").unwrap();
        // The snapshot table on a peer predating basis provenance metadata.
        diesel::sql_query(
            "CREATE TABLE holdings_snapshots (
            id TEXT PRIMARY KEY, account_id TEXT, snapshot_date TEXT,
            currency TEXT, positions TEXT, cash_balances TEXT, cost_basis TEXT,
            net_contribution TEXT, calculated_at TEXT, net_contribution_base TEXT,
            cash_total_account_currency TEXT, cash_total_base_currency TEXT, source TEXT
        )",
        )
        .execute(&mut conn)
        .unwrap();
        for source in [SnapshotSource::ManualEntry, SnapshotSource::CsvImport] {
            let snapshot = AccountStateSnapshot {
                id: uuid::Uuid::new_v4().to_string(),
                source,
                base_currency: None,
                ..Default::default()
            };
            let row = AccountStateSnapshotDB::from(snapshot);
            assert!(row.should_sync_outbox(SyncOperation::Create));
            let change = ProjectedChange::for_model(&row, SyncOperation::Create).unwrap();
            let fields = change
                .payload
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            normalize_payload_fields(&mut conn, "holdings_snapshots", fields)
                .expect("an observed snapshot outbox event must remain readable by older peers");
            assert!(change.payload.get("baseCurrency").is_none());
            assert!(change.payload.get("base_currency").is_none());
            assert_eq!(change.payload.as_object().unwrap().len(), 13);
        }
    }

    #[tokio::test]
    async fn replay_app_preference_is_allowlisted_and_uses_lww_without_echo() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let layout = r#"{"version":6,"hiddenWidgets":["regions"]}"#;
        let applied = repo.apply_remote_event_lww(SyncEntity::AppPreference, INSIGHTS_OVERVIEW_LAYOUT_KEY.to_string(), SyncOperation::Update, "pref-1".to_string(), "2026-09-17T00:00:02Z".to_string(), 2, serde_json::json!({"settingKey": INSIGHTS_OVERVIEW_LAYOUT_KEY, "settingValue": layout})).await.unwrap();
        assert!(applied);
        let stale = repo.apply_remote_event_lww(SyncEntity::AppPreference, INSIGHTS_OVERVIEW_LAYOUT_KEY.to_string(), SyncOperation::Update, "pref-stale".to_string(), "2026-09-17T00:00:01Z".to_string(), 3, serde_json::json!({"settingKey": INSIGHTS_OVERVIEW_LAYOUT_KEY, "settingValue": "{}"})).await.unwrap();
        assert!(!stale);
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::AppPreference,
                GAIN_COLORS_KEY.to_string(),
                SyncOperation::Update,
                "pref-gain-colors".to_string(),
                "2026-09-17T00:00:03Z".to_string(),
                3,
                serde_json::json!({"settingKey": GAIN_COLORS_KEY, "settingValue": "red-up"})
            )
            .await
            .unwrap());
        for key in ["theme", "theme_id", "sync_enabled", "spending.enabled"] {
            assert!(!repo
                .apply_remote_event_lww(
                    SyncEntity::AppPreference,
                    key.to_string(),
                    SyncOperation::Update,
                    format!("bad-{key}"),
                    "2026-09-17T00:00:04Z".to_string(),
                    4,
                    serde_json::json!({"settingKey": key, "settingValue": "false"})
                )
                .await
                .unwrap());
        }
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::AppPreference,
                INSIGHTS_OVERVIEW_LAYOUT_KEY.to_string(),
                SyncOperation::Update,
                "mismatch".to_string(),
                "2026-09-17T00:00:05Z".to_string(),
                5,
                serde_json::json!({"settingKey": "theme", "settingValue": "dark"})
            )
            .await
            .is_err());
        let mut conn = get_connection(&pool).unwrap();
        let stored: String = app_settings::table
            .filter(app_settings::setting_key.eq(INSIGHTS_OVERVIEW_LAYOUT_KEY))
            .select(app_settings::setting_value)
            .first(&mut conn)
            .unwrap();
        assert_eq!(stored, layout);
        let outbox_count: i64 = sync_outbox::table.count().get_result(&mut conn).unwrap();
        assert_eq!(
            outbox_count, 0,
            "Remote preferences must not echo to the outbox"
        );
        let deleted = repo
            .apply_remote_event_lww(
                SyncEntity::AppPreference,
                INSIGHTS_OVERVIEW_LAYOUT_KEY.to_string(),
                SyncOperation::Delete,
                "pref-delete".to_string(),
                "2026-09-17T00:00:06Z".to_string(),
                6,
                serde_json::json!({"settingKey": INSIGHTS_OVERVIEW_LAYOUT_KEY}),
            )
            .await
            .unwrap();
        assert!(deleted);
        let remaining: i64 = app_settings::table
            .filter(app_settings::setting_key.eq(INSIGHTS_OVERVIEW_LAYOUT_KEY))
            .count()
            .get_result(&mut conn)
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn replay_spending_setting_skips_non_spending_keys() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingSetting,
                "spending.enabled".to_string(),
                SyncOperation::Update,
                "evt-spending-setting".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "settingKey": "spending.enabled",
                    "settingValue": "true"
                }),
            )
            .await
            .expect("apply spending setting");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let value = app_settings::table
            .filter(app_settings::setting_key.eq("spending.enabled"))
            .select(app_settings::setting_value)
            .first::<String>(&mut conn)
            .expect("spending setting value");
        assert_eq!(value, "true");

        let skipped = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingSetting,
                "theme".to_string(),
                SyncOperation::Update,
                "evt-theme-setting".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "settingKey": "theme",
                    "settingValue": "dark"
                }),
            )
            .await
            .expect("unsupported app setting should be skipped, not fatal");
        assert!(
            !skipped,
            "unsupported app setting should not apply an entity change"
        );

        let applied_event_count: i64 = sync_applied_events::table
            .filter(sync_applied_events::event_id.eq("evt-theme-setting"))
            .count()
            .get_result(&mut conn)
            .expect("applied event count");
        assert_eq!(applied_event_count, 1);

        let theme_count: i64 = app_settings::table
            .filter(app_settings::setting_key.eq("theme"))
            .count()
            .get_result(&mut conn)
            .expect("theme setting count");
        assert_eq!(theme_count, 0);
    }

    #[tokio::test]
    async fn replay_spending_preset_rule_deletion_applies_and_deletes() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let entity_id = preset_rule_deletion_id("ca", "groceries");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                entity_id.clone(),
                SyncOperation::Update,
                "evt-preset-rule-deletion-upsert".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries",
                    "ruleId": "rule-ca-groceries",
                    "deletedAt": "2026-02-15T00:00:00Z"
                }),
            )
            .await
            .expect("apply preset rule deletion");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let tombstone_count: i64 = spending_preset_rule_deletions::table
            .filter(spending_preset_rule_deletions::preset_id.eq("ca"))
            .filter(spending_preset_rule_deletions::preset_rule_key.eq("groceries"))
            .count()
            .get_result(&mut conn)
            .expect("count preset deletion");
        assert_eq!(tombstone_count, 1);
        drop(conn);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                entity_id,
                SyncOperation::Delete,
                "evt-preset-rule-deletion-delete".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries"
                }),
            )
            .await
            .expect("delete preset rule deletion");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let tombstone_count: i64 = spending_preset_rule_deletions::table
            .filter(spending_preset_rule_deletions::preset_id.eq("ca"))
            .filter(spending_preset_rule_deletions::preset_rule_key.eq("groceries"))
            .count()
            .get_result(&mut conn)
            .expect("count preset deletion");
        assert_eq!(tombstone_count, 0);
    }

    #[tokio::test]
    async fn replay_spending_preset_rule_deletion_recreates_after_delete() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let entity_id = preset_rule_deletion_id("ca", "groceries");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                entity_id.clone(),
                SyncOperation::Update,
                "evt-preset-rule-deletion-upsert".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries",
                    "ruleId": "rule-ca-groceries",
                    "deletedAt": "2026-02-15T00:00:00Z"
                }),
            )
            .await
            .expect("apply preset rule deletion");
        assert!(applied);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                entity_id.clone(),
                SyncOperation::Delete,
                "evt-preset-rule-deletion-delete".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries"
                }),
            )
            .await
            .expect("delete preset rule deletion");
        assert!(applied);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                entity_id,
                SyncOperation::Update,
                "evt-preset-rule-deletion-recreate".to_string(),
                "2026-02-15T00:00:02Z".to_string(),
                3,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries",
                    "ruleId": "rule-ca-groceries",
                    "deletedAt": "2026-02-15T00:00:02Z"
                }),
            )
            .await
            .expect("recreate preset rule deletion");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let tombstone_count: i64 = spending_preset_rule_deletions::table
            .filter(spending_preset_rule_deletions::preset_id.eq("ca"))
            .filter(spending_preset_rule_deletions::preset_rule_key.eq("groceries"))
            .count()
            .get_result(&mut conn)
            .expect("count preset deletion");
        assert_eq!(tombstone_count, 1);
    }

    #[tokio::test]
    async fn replay_spending_preset_rule_deletion_rejects_mismatched_entity_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let err = repo
            .apply_remote_event_lww(
                SyncEntity::SpendingPresetRuleDeletion,
                "wrong-entity-id".to_string(),
                SyncOperation::Update,
                "evt-preset-rule-deletion-mismatch".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "presetId": "ca",
                    "presetRuleKey": "groceries",
                    "ruleId": "rule-ca-groceries",
                    "deletedAt": "2026-02-15T00:00:00Z"
                }),
            )
            .await
            .expect_err("mismatched entity id should fail replay");

        assert!(err.to_string().contains("does not match payload key"));

        let mut conn = get_connection(&pool).expect("conn");
        let tombstone_count: i64 = spending_preset_rule_deletions::table
            .count()
            .get_result(&mut conn)
            .expect("count preset deletion");
        assert_eq!(tombstone_count, 0);
    }

    #[tokio::test]
    async fn replay_addon_storage_applies_and_deletes() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let entity_id = addon_storage_id("addon-a", "prefs");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id.clone(),
                SyncOperation::Update,
                "evt-addon-storage-upsert".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "addonId": "addon-a",
                    "key": "prefs",
                    "value": "v1"
                }),
            )
            .await
            .expect("apply addon storage upsert");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let value: Option<String> = addon_storage::table
            .filter(addon_storage::addon_id.eq("addon-a"))
            .filter(addon_storage::key.eq("prefs"))
            .select(addon_storage::value)
            .first::<String>(&mut conn)
            .optional()
            .expect("query addon storage");
        assert_eq!(value.as_deref(), Some("v1"));
        drop(conn);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id,
                SyncOperation::Delete,
                "evt-addon-storage-delete".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                2,
                serde_json::json!({
                    "addonId": "addon-a",
                    "key": "prefs"
                }),
            )
            .await
            .expect("apply addon storage delete");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let count: i64 = addon_storage::table
            .filter(addon_storage::addon_id.eq("addon-a"))
            .filter(addon_storage::key.eq("prefs"))
            .count()
            .get_result(&mut conn)
            .expect("count addon storage");
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn replay_addon_storage_stale_delete_does_not_clobber_newer_value() {
        // A delete is just another write for a reusable key: an older delete must
        // NOT wipe a newer value. (Under the old tombstone logic a delete always
        // won over a prior non-delete regardless of timestamp.)
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let entity_id = addon_storage_id("addon-a", "prefs");

        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id.clone(),
                SyncOperation::Update,
                "evt-update-new".to_string(),
                "2026-02-15T00:00:05Z".to_string(),
                1,
                serde_json::json!({ "addonId": "addon-a", "key": "prefs", "value": "v2" }),
            )
            .await
            .expect("apply newer update"));

        // Older delete arrives after the newer update — must be rejected by LWW.
        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id,
                SyncOperation::Delete,
                "evt-delete-stale".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                2,
                serde_json::json!({ "addonId": "addon-a", "key": "prefs" }),
            )
            .await
            .expect("apply stale delete");
        assert!(!applied, "a stale delete must not be applied");

        let mut conn = get_connection(&pool).expect("conn");
        let value: Option<String> = addon_storage::table
            .filter(addon_storage::addon_id.eq("addon-a"))
            .filter(addon_storage::key.eq("prefs"))
            .select(addon_storage::value)
            .first::<String>(&mut conn)
            .optional()
            .expect("query addon storage");
        assert_eq!(
            value.as_deref(),
            Some("v2"),
            "newer value must survive a stale delete"
        );
    }

    #[tokio::test]
    async fn replay_addon_storage_newer_update_after_older_delete_reapplies() {
        // A deleted key can be legitimately re-created: a newer update after an
        // older delete must apply. (Under the old tombstone logic, once last_op
        // was Delete, every later create/update was permanently swallowed.)
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let entity_id = addon_storage_id("addon-a", "prefs");

        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id.clone(),
                SyncOperation::Delete,
                "evt-delete-old".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                1,
                serde_json::json!({ "addonId": "addon-a", "key": "prefs" }),
            )
            .await
            .expect("apply older delete"));

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                entity_id,
                SyncOperation::Update,
                "evt-update-newer".to_string(),
                "2026-02-15T00:00:05Z".to_string(),
                2,
                serde_json::json!({ "addonId": "addon-a", "key": "prefs", "value": "v3" }),
            )
            .await
            .expect("apply newer update");
        assert!(
            applied,
            "a newer update after an older delete must be applied"
        );

        let mut conn = get_connection(&pool).expect("conn");
        let value: Option<String> = addon_storage::table
            .filter(addon_storage::addon_id.eq("addon-a"))
            .filter(addon_storage::key.eq("prefs"))
            .select(addon_storage::value)
            .first::<String>(&mut conn)
            .optional()
            .expect("query addon storage");
        assert_eq!(
            value.as_deref(),
            Some("v3"),
            "re-created key must hold the newer value"
        );
    }

    /// An `asset_logo` row as apps before the move to `entity_images` sent it.
    fn asset_logo_payload(asset_id: &str, data: &str, updated_at: &str) -> serde_json::Value {
        serde_json::json!({
            "asset_id": asset_id,
            "mime_type": "image/png",
            "data": data,
            "sha256": format!("sha-{data}"),
            "width": 1,
            "height": 1,
            "created_at": "2026-09-02T00:00:00+00:00",
            "updated_at": updated_at,
        })
    }

    /// An `entity_image` row as the outbox sends it.
    fn entity_image_payload(
        entity_type: &str,
        entity_id: &str,
        role: &str,
        data: &str,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": format!("{entity_type}:{entity_id}:{role}"),
            "entity_type": entity_type,
            "entity_id": entity_id,
            "role": role,
            "mime_type": "image/png",
            "data": data,
            "sha256": format!("sha-{data}"),
            "width": 1,
            "height": 1,
            "created_at": "2026-11-29T00:00:00+00:00",
            "updated_at": "2026-11-29T00:00:00+00:00",
        })
    }

    fn image_data(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        image_id: &str,
    ) -> Option<String> {
        let mut conn = get_connection(pool).expect("conn");
        entity_images::table
            .find(image_id)
            .select(entity_images::data)
            .first::<String>(&mut conn)
            .optional()
            .expect("query entity image")
    }

    fn asset_logo_data(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        asset_id: &str,
    ) -> Option<String> {
        image_data(pool, &format!("asset:{asset_id}:logo"))
    }

    fn image_clock(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        image_id: &str,
    ) -> Option<(String, String)> {
        let mut conn = get_connection(pool).expect("conn");
        sync_entity_metadata::table
            .filter(sync_entity_metadata::entity.eq("entity_image"))
            .filter(sync_entity_metadata::entity_id.eq(image_id))
            .select((
                sync_entity_metadata::last_client_timestamp,
                sync_entity_metadata::last_op,
            ))
            .first::<(String, String)>(&mut conn)
            .optional()
            .expect("query image clock")
    }

    fn insert_platform_for_test(conn: &mut SqliteConnection, platform_id: &str) {
        diesel::sql_query(format!(
            "INSERT INTO platforms (id, name, url, kind) VALUES ('{}', 'Broker', 'https://broker.example', 'BROKERAGE')",
            escape_sqlite_str(platform_id)
        ))
        .execute(conn)
        .expect("insert platform");
    }

    /// A legacy `asset_logo` create, update and delete are translated and
    /// applied to the `entity_images` row, with the clock kept under the new
    /// entity and id.
    #[tokio::test]
    async fn replay_translates_legacy_asset_logo_events() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "asset-logo-a", "INVESTMENT").expect("asset");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AssetLogo,
                "asset-logo-a".to_string(),
                SyncOperation::Create,
                "evt-logo-create".to_string(),
                "2026-09-02T00:00:00Z".to_string(),
                1,
                asset_logo_payload("asset-logo-a", "AAAA", "2026-09-02T00:00:00+00:00"),
            )
            .await
            .expect("apply logo create");
        assert!(applied);
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("AAAA")
        );
        {
            let mut conn = get_connection(&pool).expect("conn");
            let row: (String, String, String) = entity_images::table
                .find("asset:asset-logo-a:logo")
                .select((
                    entity_images::entity_type,
                    entity_images::entity_id,
                    entity_images::role,
                ))
                .first(&mut conn)
                .expect("moved row");
            assert_eq!(row, ("asset".into(), "asset-logo-a".into(), "logo".into()));
            let legacy_clocks: i64 = sync_entity_metadata::table
                .filter(sync_entity_metadata::entity.eq("asset_logo"))
                .count()
                .get_result(&mut conn)
                .expect("legacy clocks");
            assert_eq!(legacy_clocks, 0, "clocks are kept under entity_image only");
        }
        assert_eq!(
            image_clock(&pool, "asset:asset-logo-a:logo"),
            Some(("2026-09-02T00:00:00Z".into(), "create".into()))
        );

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AssetLogo,
                "asset-logo-a".to_string(),
                SyncOperation::Update,
                "evt-logo-update".to_string(),
                "2026-09-02T00:00:01Z".to_string(),
                2,
                asset_logo_payload("asset-logo-a", "BBBB", "2026-09-02T00:00:01+00:00"),
            )
            .await
            .expect("apply logo update");
        assert!(applied);
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("BBBB")
        );

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::AssetLogo,
                "asset-logo-a".to_string(),
                SyncOperation::Delete,
                "evt-logo-delete".to_string(),
                "2026-09-02T00:00:02Z".to_string(),
                3,
                serde_json::json!({ "asset_id": "asset-logo-a" }),
            )
            .await
            .expect("apply logo delete");
        assert!(applied);
        assert_eq!(asset_logo_data(&pool, "asset-logo-a"), None);
    }

    /// A moved logo carries the clock its `asset_logo` row had, rekeyed by the
    /// migration. A legacy event older than that clock is rejected, a newer
    /// one applied, and a re-upload after a delete applied.
    #[tokio::test]
    async fn replay_checks_legacy_asset_logo_events_against_the_moved_clock() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "asset-logo-a", "INVESTMENT").expect("asset");
            // The state the migration leaves for a logo last written at :05.
            conn.batch_execute(
                "INSERT INTO entity_images VALUES ('asset:asset-logo-a:logo', 'asset', 'asset-logo-a', 'logo', 'image/png', 'MOVED', 'sha-MOVED', 1, 1, 't', 't');
                 INSERT INTO sync_entity_metadata (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq)
                 VALUES ('entity_image', 'asset:asset-logo-a:logo', 'evt-before-move', '2026-09-02T00:00:05Z', 'update', 5)",
            )
            .expect("moved row and clock");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let legacy = |op, event: &str, at: &str, data: &str| {
            let payload = if op == SyncOperation::Delete {
                serde_json::json!({ "asset_id": "asset-logo-a" })
            } else {
                asset_logo_payload("asset-logo-a", data, at)
            };
            repo.apply_remote_event_lww(
                SyncEntity::AssetLogo,
                "asset-logo-a".to_string(),
                op,
                event.to_string(),
                at.to_string(),
                9,
                payload,
            )
        };

        let stale = legacy(
            SyncOperation::Update,
            "evt-stale",
            "2026-09-02T00:00:03Z",
            "STALE",
        )
        .await
        .expect("stale event");
        assert!(!stale, "an event older than the moved clock is rejected");
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("MOVED")
        );

        let stale_delete = legacy(
            SyncOperation::Delete,
            "evt-stale-delete",
            "2026-09-02T00:00:04Z",
            "",
        )
        .await
        .expect("stale delete");
        assert!(!stale_delete);
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("MOVED")
        );

        let newer = legacy(
            SyncOperation::Update,
            "evt-newer",
            "2026-09-02T00:00:06Z",
            "NEWER",
        )
        .await
        .expect("newer event");
        assert!(newer);
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("NEWER")
        );

        legacy(
            SyncOperation::Delete,
            "evt-delete",
            "2026-09-02T00:00:07Z",
            "",
        )
        .await
        .expect("delete");
        assert_eq!(asset_logo_data(&pool, "asset-logo-a"), None);
        let reupload = legacy(
            SyncOperation::Create,
            "evt-reupload",
            "2026-09-02T00:00:08Z",
            "AGAIN",
        )
        .await
        .expect("re-upload");
        assert!(
            reupload,
            "image ids are reusable: a re-upload after delete wins"
        );
        assert_eq!(
            asset_logo_data(&pool, "asset-logo-a").as_deref(),
            Some("AGAIN")
        );
        assert_eq!(
            image_clock(&pool, "asset:asset-logo-a:logo"),
            Some(("2026-09-02T00:00:08Z".into(), "create".into()))
        );
    }

    #[tokio::test]
    async fn replay_rejects_an_image_whose_id_does_not_match_its_slot() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let id = "asset:logo-a:logo";
        for (index, (field, value)) in [
            ("entity_type", serde_json::json!("account")),
            ("entity_id", serde_json::json!("logo-b")),
            ("role", serde_json::json!("cover")),
        ]
        .into_iter()
        .enumerate()
        {
            for op in [SyncOperation::Create, SyncOperation::Update] {
                let mut payload = entity_image_payload("asset", "logo-a", "logo", "AAAA");
                payload[field] = value.clone();
                let err = repo
                    .apply_remote_event_lww(
                        SyncEntity::EntityImage,
                        id.to_string(),
                        op,
                        format!("evt-slot-{index}-{op:?}"),
                        "2026-11-29T00:00:00Z".to_string(),
                        1,
                        payload,
                    )
                    .await
                    .expect_err("slot mismatch should fail");
                assert!(err.to_string().contains("does not match its slot"), "{err}");
                assert_eq!(image_data(&pool, id), None, "{field}");
            }
        }
    }

    /// A colon is allowed in the owner id only; in the type or role, another
    /// slot could build the same id.
    #[tokio::test]
    async fn replay_rejects_an_image_whose_type_or_role_has_a_colon() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let id = "asset:a:b:logo";
        let apply = |owner: &str, entity_id: &str, role: &str| {
            repo.apply_remote_event_lww(
                SyncEntity::EntityImage,
                id.to_string(),
                SyncOperation::Create,
                format!("evt-colon-{owner}-{role}"),
                "2026-11-29T00:00:00Z".to_string(),
                1,
                entity_image_payload(owner, entity_id, role, "AAAA"),
            )
        };

        for (owner, entity_id, role) in [("asset:a", "b", "logo"), ("asset", "a", "b:logo")] {
            let err = apply(owner, entity_id, role)
                .await
                .expect_err("ambiguous slot should fail");
            assert!(err.to_string().contains("does not match its slot"), "{err}");
            assert_eq!(image_data(&pool, id), None);
        }

        assert!(apply("asset", "a:b", "logo").await.expect("valid slot"));
        assert_eq!(image_data(&pool, id).as_deref(), Some("AAAA"));
    }

    #[tokio::test]
    async fn replay_legacy_asset_logo_rejects_pk_mismatch() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "asset-logo-a", "INVESTMENT").expect("asset");
            insert_asset_kind_for_test(&mut conn, "asset-logo-b", "INVESTMENT").expect("asset");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let err = repo
            .apply_remote_event_lww(
                SyncEntity::AssetLogo,
                "asset-logo-a".to_string(),
                SyncOperation::Create,
                "evt-logo-mismatch".to_string(),
                "2026-09-02T00:00:00Z".to_string(),
                1,
                asset_logo_payload("asset-logo-b", "AAAA", "2026-09-02T00:00:00+00:00"),
            )
            .await
            .expect_err("pk mismatch should fail");
        assert!(
            err.to_string().contains("does not match entity_id"),
            "{err}"
        );
        assert_eq!(asset_logo_data(&pool, "asset-logo-a"), None);
        assert_eq!(asset_logo_data(&pool, "asset-logo-b"), None);
    }

    /// `entity_id` has no foreign key: an image that arrives after its owner
    /// was deleted is stored, not dead-lettered, and no read returns it.
    #[tokio::test]
    async fn late_image_after_owner_delete_is_stored_but_invisible() {
        use crate::entity_images::EntityImageRepository;
        use wealthfolio_core::entity_images::{
            EntityImageKey, EntityImageOwner, EntityImageRepositoryTrait,
        };

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        let images = EntityImageRepository::new(pool.clone(), writer);

        for (entity, id) in [
            (SyncEntity::AssetLogo, "ghost-asset"),
            (SyncEntity::EntityImage, "account:ghost-account:logo"),
            (SyncEntity::EntityImage, "payee:ghost-payee:logo"),
        ] {
            let payload = match id {
                "account:ghost-account:logo" => {
                    entity_image_payload("account", "ghost-account", "logo", "LATE")
                }
                "payee:ghost-payee:logo" => {
                    entity_image_payload("payee", "ghost-payee", "logo", "LATE")
                }
                _ => asset_logo_payload("ghost-asset", "LATE", "2026-09-02T00:00:00+00:00"),
            };
            let applied = repo
                .apply_remote_events_lww_batch(vec![(
                    entity,
                    id.to_string(),
                    SyncOperation::Create,
                    format!("evt-late-{id}"),
                    "2026-11-29T00:00:00Z".to_string(),
                    1,
                    payload,
                )])
                .await
                .expect("late image");
            assert_eq!(applied, 1, "{id} is applied, not dead-lettered");
        }

        assert_eq!(
            asset_logo_data(&pool, "ghost-asset").as_deref(),
            Some("LATE")
        );
        assert_eq!(
            image_data(&pool, "account:ghost-account:logo").as_deref(),
            Some("LATE")
        );
        assert_eq!(
            image_data(&pool, "payee:ghost-payee:logo").as_deref(),
            Some("LATE")
        );
        assert!(images.list_summaries().expect("list").is_empty());
        for (owner, id) in [
            (EntityImageOwner::Account, "ghost-account"),
            (EntityImageOwner::Payee, "ghost-payee"),
        ] {
            let key = EntityImageKey::new(owner, id, owner.role()).expect("key");
            assert_eq!(images.get(&key).expect("get"), None);
        }
    }

    /// Applying a synced owner delete removes that owner's image through the
    /// owner table's trigger, for every owner table.
    #[tokio::test]
    async fn replayed_owner_delete_removes_its_image() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "owner-asset", "INVESTMENT").expect("asset");
            insert_platform_for_test(&mut conn, "OWNER_PLATFORM");
            insert_account_for_test(&mut conn, "owner-account").expect("account");
            insert_goal_for_test(&mut conn, "owner-goal").expect("goal");
            insert_payee_for_test(&mut conn, "owner-payee").expect("payee");
        }
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let owners = [
            (SyncEntity::Asset, "asset", "owner-asset", "logo"),
            (SyncEntity::Platform, "platform", "OWNER_PLATFORM", "logo"),
            (SyncEntity::Account, "account", "owner-account", "logo"),
            (SyncEntity::Goal, "goal", "owner-goal", "cover"),
            (SyncEntity::SpendingPayee, "payee", "owner-payee", "logo"),
        ];
        for (_, entity_type, entity_id, role) in owners {
            let image_id = format!("{entity_type}:{entity_id}:{role}");
            repo.apply_remote_event_lww(
                SyncEntity::EntityImage,
                image_id.clone(),
                SyncOperation::Create,
                format!("evt-image-{image_id}"),
                "2026-11-29T00:00:00Z".to_string(),
                1,
                entity_image_payload(entity_type, entity_id, role, "AAAA"),
            )
            .await
            .expect("image create");
            assert_eq!(image_data(&pool, &image_id).as_deref(), Some("AAAA"));
        }

        for (entity, entity_type, entity_id, role) in owners {
            let applied = repo
                .apply_remote_event_lww(
                    entity,
                    entity_id.to_string(),
                    SyncOperation::Delete,
                    format!("evt-owner-delete-{entity_id}"),
                    "2026-11-29T00:00:01Z".to_string(),
                    2,
                    serde_json::json!({ "id": entity_id }),
                )
                .await
                .expect("owner delete");
            assert!(applied, "{entity_type} delete applied");
            assert_eq!(
                image_data(&pool, &format!("{entity_type}:{entity_id}:{role}")),
                None,
                "{entity_type} image removed"
            );
        }
    }

    /// An `asset_logo` event queued before the move stays in the outbox and is
    /// still read, so it is pushed under its old name and peers translate it.
    #[tokio::test]
    async fn pending_legacy_asset_logo_outbox_event_is_still_sent() {
        let (pool, writer, _dir) = setup_db();
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(format!(
                "INSERT INTO sync_outbox (event_id, entity, entity_id, op, client_timestamp, payload, payload_key_version, sent, status, retry_count, created_at)
                 VALUES ('evt-queued-logo', 'asset_logo', 'asset-a', 'update', '2026-11-28T00:00:00Z', '{}', 1, 0, 'pending', 0, '2026-11-28T00:00:00Z')",
                escape_sqlite_str(&asset_logo_payload("asset-a", "QUEUED", "2026-11-28T00:00:00+00:00").to_string())
            ))
            .execute(&mut conn)
            .expect("queued legacy event");
        }
        let repo = AppSyncRepository::new(pool, writer);
        let pending = repo.list_pending_outbox(10).expect("pending outbox");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].entity, SyncEntity::AssetLogo);
        assert_eq!(pending[0].entity_id, "asset-a");
    }

    /// A snapshot taken and restored at the same schema version keeps every
    /// owner's image, after the owners' delete triggers ran during the clear.
    #[tokio::test]
    async fn snapshot_round_trip_keeps_entity_images() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let image_rows = [
            ("asset", "snap-asset", "logo"),
            ("platform", "SNAP_PLATFORM", "logo"),
            ("account", "snap-account", "logo"),
            ("goal", "snap-goal", "cover"),
            ("payee", "snap-payee", "logo"),
        ];
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_asset_kind_for_test(&mut conn, "snap-asset", "INVESTMENT").expect("asset");
            insert_platform_for_test(&mut conn, "SNAP_PLATFORM");
            insert_account_for_test(&mut conn, "snap-account").expect("account");
            insert_goal_for_test(&mut conn, "snap-goal").expect("goal");
            insert_payee_for_test(&mut conn, "snap-payee").expect("payee");
            for (entity_type, entity_id, role) in image_rows {
                diesel::sql_query(format!(
                    "INSERT INTO entity_images VALUES ('{entity_type}:{entity_id}:{role}', '{entity_type}', '{entity_id}', '{role}', 'image/png', 'DATA-{entity_id}', 'sha', 1, 1, 't', 't')"
                ))
                .execute(&mut conn)
                .expect("insert image");
            }
        }

        let payload = repo
            .export_snapshot_sqlite_image(Vec::new())
            .await
            .expect("export snapshot");
        let exported_dir = tempdir().expect("tempdir");
        let exported_path = exported_dir.path().join("images-snapshot.db");
        std::fs::write(&exported_path, payload).expect("write snapshot db");

        // Restore over the same device: every owner and image is cleared first.
        repo.restore_snapshot_tables_from_file(
            exported_path.to_string_lossy().to_string(),
            Vec::new(),
            1,
            "device-restored".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        for (entity_type, entity_id, role) in image_rows {
            assert_eq!(
                image_data(&pool, &format!("{entity_type}:{entity_id}:{role}")),
                Some(format!("DATA-{entity_id}")),
                "{entity_type} image kept"
            );
        }
    }

    #[tokio::test]
    async fn replay_addon_storage_rejects_mismatched_entity_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let err = repo
            .apply_remote_event_lww(
                SyncEntity::AddonStorage,
                "wrong-entity-id".to_string(),
                SyncOperation::Update,
                "evt-addon-storage-mismatch".to_string(),
                "2026-02-15T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "addonId": "addon-a",
                    "key": "prefs",
                    "value": "v1"
                }),
            )
            .await
            .expect_err("mismatched entity id should fail replay");

        assert!(err.to_string().contains("does not match payload key"));

        let mut conn = get_connection(&pool).expect("conn");
        let count: i64 = addon_storage::table
            .count()
            .get_result(&mut conn)
            .expect("count addon storage");
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn replay_batch_skips_unsupported_spending_setting_without_aborting() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                (
                    SyncEntity::SpendingSetting,
                    "theme".to_string(),
                    SyncOperation::Update,
                    "evt-theme-setting-batch".to_string(),
                    "2026-02-15T00:00:00Z".to_string(),
                    1,
                    serde_json::json!({
                        "settingKey": "theme",
                        "settingValue": "dark"
                    }),
                ),
                (
                    SyncEntity::SpendingSetting,
                    "spending.enabled".to_string(),
                    SyncOperation::Update,
                    "evt-spending-setting-batch".to_string(),
                    "2026-02-15T00:00:01Z".to_string(),
                    2,
                    serde_json::json!({
                        "settingKey": "spending.enabled",
                        "settingValue": "true"
                    }),
                ),
            ])
            .await
            .expect("batch should not abort on unsupported app setting");

        assert_eq!(applied, 1);

        let mut conn = get_connection(&pool).expect("conn");
        let applied_event_count: i64 = sync_applied_events::table
            .filter(
                sync_applied_events::event_id
                    .eq_any(["evt-theme-setting-batch", "evt-spending-setting-batch"]),
            )
            .count()
            .get_result(&mut conn)
            .expect("applied event count");
        assert_eq!(applied_event_count, 2);

        let value = app_settings::table
            .filter(app_settings::setting_key.eq("spending.enabled"))
            .select(app_settings::setting_value)
            .first::<String>(&mut conn)
            .expect("spending setting value");
        assert_eq!(value, "true");
    }

    #[tokio::test]
    async fn replay_budget_target_rejects_invalid_decimal_amount() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let err = repo
            .apply_remote_event_lww(
                SyncEntity::BudgetTarget,
                "target-invalid".to_string(),
                SyncOperation::Create,
                "evt-budget-target-invalid".to_string(),
                "2026-02-15T00:00:01Z".to_string(),
                1,
                serde_json::json!({
                    "id": "target-invalid",
                    "periodKey": "2026-05",
                    "targetType": "category",
                    "taxonomyId": "spending_categories",
                    "categoryId": "cat_food",
                    "groupId": null,
                    "amount": "bad",
                    "createdAt": "2026-02-15T00:00:01Z",
                    "updatedAt": "2026-02-15T00:00:01Z"
                }),
            )
            .await
            .expect_err("invalid decimal should fail replay");

        assert!(err.to_string().contains("valid decimal"));
    }

    #[tokio::test]
    async fn replay_rejects_conflicting_alias_columns() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        let result = repo
            .apply_remote_event_lww(
                SyncEntity::Goal,
                "goal-conflict".to_string(),
                SyncOperation::Create,
                "evt-goal-conflict".to_string(),
                "2026-02-19T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "goal-conflict",
                    "title": "Conflicting Goal",
                    "description": serde_json::Value::Null,
                    "targetAmount": 10.0,
                    "statusLifecycle": "active",
                    "status_lifecycle": "archived"
                }),
            )
            .await;

        assert!(
            result.is_err(),
            "expected conflicting aliases to be rejected"
        );
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("multiple values"),
            "error should mention conflicting alias values: {}",
            err_msg
        );
    }

    #[tokio::test]
    async fn replay_custom_taxonomy_create_upserts_taxonomy_and_categories() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "tax-custom-1".to_string(),
                SyncOperation::Create,
                "evt-tax-create".to_string(),
                "2026-03-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "taxonomy": {
                        "id": "tax-custom-1",
                        "name": "My Sectors",
                        "color": "#ff0000",
                        "description": null,
                        "isSystem": 0,
                        "isSingleSelect": 0,
                        "sortOrder": 99,
                        "createdAt": "2026-03-01T00:00:00+00:00",
                        "updatedAt": "2026-03-01T00:00:00+00:00"
                    },
                    "categories": [
                        {
                            "id": "cat-a",
                            "taxonomyId": "tax-custom-1",
                            "parentId": null,
                            "name": "Tech",
                            "key": "tech",
                            "color": "#00ff00",
                            "description": null,
                            "sortOrder": 1,
                            "createdAt": "2026-03-01T00:00:00+00:00",
                            "updatedAt": "2026-03-01T00:00:00+00:00"
                        },
                        {
                            "id": "cat-b",
                            "taxonomyId": "tax-custom-1",
                            "parentId": null,
                            "name": "Finance",
                            "key": "finance",
                            "color": "#0000ff",
                            "description": "Financial sector",
                            "sortOrder": 2,
                            "createdAt": "2026-03-01T00:00:00+00:00",
                            "updatedAt": "2026-03-01T00:00:00+00:00"
                        }
                    ]
                }),
            )
            .await
            .expect("apply custom taxonomy create");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");
        let tax_name: String = taxonomies::table
            .find("tax-custom-1")
            .select(taxonomies::name)
            .first(&mut conn)
            .expect("taxonomy row");
        assert_eq!(tax_name, "My Sectors");

        let cat_count: i64 = taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq("tax-custom-1"))
            .select(count_star())
            .first(&mut conn)
            .expect("category count");
        assert_eq!(cat_count, 2);
    }

    #[tokio::test]
    async fn replay_custom_taxonomy_update_adds_and_removes_categories() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        // First: create with two categories
        repo.apply_remote_event_lww(
            SyncEntity::CustomTaxonomy,
            "tax-upd-1".to_string(),
            SyncOperation::Create,
            "evt-1".to_string(),
            "2026-03-01T00:00:00Z".to_string(),
            1,
            serde_json::json!({
                "taxonomy": {
                    "id": "tax-upd-1", "name": "Original", "color": "#aaa",
                    "description": null, "isSystem": 0, "isSingleSelect": 0,
                    "sortOrder": 1,
                    "createdAt": "2026-03-01T00:00:00+00:00",
                    "updatedAt": "2026-03-01T00:00:00+00:00"
                },
                "categories": [
                    { "id": "c1", "taxonomyId": "tax-upd-1", "parentId": null,
                      "name": "Cat1", "key": "c1", "color": "#111",
                      "description": null, "sortOrder": 1,
                      "createdAt": "2026-03-01T00:00:00+00:00",
                      "updatedAt": "2026-03-01T00:00:00+00:00" },
                    { "id": "c2", "taxonomyId": "tax-upd-1", "parentId": null,
                      "name": "Cat2", "key": "c2", "color": "#222",
                      "description": null, "sortOrder": 2,
                      "createdAt": "2026-03-01T00:00:00+00:00",
                      "updatedAt": "2026-03-01T00:00:00+00:00" }
                ]
            }),
        )
        .await
        .expect("create");

        // Update: remove c2, add c3, rename taxonomy
        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "tax-upd-1".to_string(),
                SyncOperation::Update,
                "evt-2".to_string(),
                "2026-03-02T00:00:00Z".to_string(),
                2,
                serde_json::json!({
                    "taxonomy": {
                        "id": "tax-upd-1", "name": "Renamed", "color": "#bbb",
                        "description": "Now with description", "isSystem": 0,
                        "isSingleSelect": 1, "sortOrder": 1,
                        "createdAt": "2026-03-01T00:00:00+00:00",
                        "updatedAt": "2026-03-02T00:00:00+00:00"
                    },
                    "categories": [
                        { "id": "c1", "taxonomyId": "tax-upd-1", "parentId": null,
                          "name": "Cat1-updated", "key": "c1", "color": "#111",
                          "description": null, "sortOrder": 1,
                          "createdAt": "2026-03-01T00:00:00+00:00",
                          "updatedAt": "2026-03-02T00:00:00+00:00" },
                        { "id": "c3", "taxonomyId": "tax-upd-1", "parentId": null,
                          "name": "Cat3-new", "key": "c3", "color": "#333",
                          "description": null, "sortOrder": 2,
                          "createdAt": "2026-03-02T00:00:00+00:00",
                          "updatedAt": "2026-03-02T00:00:00+00:00" }
                    ]
                }),
            )
            .await
            .expect("update");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");

        // Taxonomy was renamed
        let name: String = taxonomies::table
            .find("tax-upd-1")
            .select(taxonomies::name)
            .first(&mut conn)
            .expect("taxonomy");
        assert_eq!(name, "Renamed");

        // c1 was updated, c2 was deleted, c3 was added
        let cat_ids: Vec<String> = taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq("tax-upd-1"))
            .select(taxonomy_categories::id)
            .order(taxonomy_categories::sort_order.asc())
            .load(&mut conn)
            .expect("cats");
        assert_eq!(cat_ids, vec!["c1", "c3"]);

        // c1 name was updated
        let c1_name: String = taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq("tax-upd-1"))
            .filter(taxonomy_categories::id.eq("c1"))
            .select(taxonomy_categories::name)
            .first(&mut conn)
            .expect("c1");
        assert_eq!(c1_name, "Cat1-updated");
    }

    #[tokio::test]
    async fn replay_custom_taxonomy_delete_cascades() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        // Create a taxonomy with categories
        repo.apply_remote_event_lww(
            SyncEntity::CustomTaxonomy,
            "tax-del-1".to_string(),
            SyncOperation::Create,
            "evt-del-1".to_string(),
            "2026-03-01T00:00:00Z".to_string(),
            1,
            serde_json::json!({
                "taxonomy": {
                    "id": "tax-del-1", "name": "ToDelete", "color": "#000",
                    "description": null, "isSystem": 0, "isSingleSelect": 0,
                    "sortOrder": 1,
                    "createdAt": "2026-03-01T00:00:00+00:00",
                    "updatedAt": "2026-03-01T00:00:00+00:00"
                },
                "categories": [
                    { "id": "dc1", "taxonomyId": "tax-del-1", "parentId": null,
                      "name": "D1", "key": "d1", "color": "#111",
                      "description": null, "sortOrder": 1,
                      "createdAt": "2026-03-01T00:00:00+00:00",
                      "updatedAt": "2026-03-01T00:00:00+00:00" }
                ]
            }),
        )
        .await
        .expect("create for delete test");

        // Delete the taxonomy
        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "tax-del-1".to_string(),
                SyncOperation::Delete,
                "evt-del-2".to_string(),
                "2026-03-02T00:00:00Z".to_string(),
                2,
                serde_json::json!({ "id": "tax-del-1" }),
            )
            .await
            .expect("delete");
        assert!(applied);

        let mut conn = get_connection(&pool).expect("conn");

        // Taxonomy gone
        let tax_count: i64 = taxonomies::table
            .filter(taxonomies::id.eq("tax-del-1"))
            .select(count_star())
            .first(&mut conn)
            .expect("tax count");
        assert_eq!(tax_count, 0);

        // Categories cascaded
        let cat_count: i64 = taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq("tax-del-1"))
            .select(count_star())
            .first(&mut conn)
            .expect("cat count");
        assert_eq!(cat_count, 0);
    }

    #[tokio::test]
    async fn replay_custom_taxonomy_rejects_system_payload() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let result = repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "instrument_type".to_string(),
                SyncOperation::Update,
                "evt-system-hack".to_string(),
                "2026-03-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "taxonomy": {
                        "id": "instrument_type", "name": "Hacked", "color": "#000",
                        "description": null, "isSystem": 1, "isSingleSelect": 0,
                        "sortOrder": 1,
                        "createdAt": "2026-03-01T00:00:00+00:00",
                        "updatedAt": "2026-03-01T00:00:00+00:00"
                    },
                    "categories": []
                }),
            )
            .await;

        assert!(result.is_err(), "should reject system taxonomy payload");
        assert!(
            result.unwrap_err().to_string().contains("system taxonomy"),
            "error should mention system taxonomy"
        );
    }

    #[tokio::test]
    async fn replay_import_run_upserts_user_initiated_run() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-import-run").expect("insert account");

        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::ImportRun,
                "run-csv-1".to_string(),
                SyncOperation::Create,
                "evt-run-1".to_string(),
                "2026-03-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": "run-csv-1",
                    "account_id": "acc-import-run",
                    "source_system": "csv",
                    "run_type": "IMPORT",
                    "mode": "INCREMENTAL",
                    "status": "APPLIED",
                    "started_at": "2026-03-01T00:00:00+00:00",
                    "finished_at": "2026-03-01T00:01:00+00:00",
                    "review_mode": "NEVER",
                    "applied_at": "2026-03-01T00:01:00+00:00",
                    "checkpoint_in": null,
                    "checkpoint_out": null,
                    "summary": null,
                    "warnings": null,
                    "error": null,
                    "created_at": "2026-03-01T00:00:00+00:00",
                    "updated_at": "2026-03-01T00:01:00+00:00"
                }),
            )
            .await
            .expect("apply import run create");
        assert!(applied);

        let source: String = crate::schema::import_runs::table
            .find("run-csv-1")
            .select(crate::schema::import_runs::source_system)
            .first(&mut conn)
            .expect("import run row");
        assert_eq!(source, "csv");
    }

    /// Regression: sync upsert on `holdings_snapshots` updates the JSON
    /// `positions` column in place, but SQLite does not cascade-update the
    /// sibling `snapshot_positions` rows. Replay must rebuild the relational
    /// rows so reads do not keep returning the receiving device's old state.
    #[tokio::test]
    async fn replay_snapshot_rebuilds_stale_snapshot_positions() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }
        #[derive(diesel::QueryableByName)]
        struct AssetIdRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            asset_id: String,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account_for_test(&mut conn, "acc-sync-snap").expect("insert account");
        diesel::sql_query(
            "INSERT INTO assets (id, kind, name, display_code, notes, metadata, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, instrument_exchange_mic, provider_config, created_at, updated_at)
             VALUES ('asset-sync-snap-old', 'INVESTMENT', 'Old Asset', 'OLD', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
                    ('asset-sync-snap-new', 'INVESTMENT', 'New Asset', 'NEW', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert assets");

        let snap_id = "snap-sync-stale";
        // Seed: receiving device already has the snapshot + relational
        // positions for "old asset".
        diesel::sql_query(format!(
            "INSERT INTO holdings_snapshots (id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis, net_contribution, calculated_at, net_contribution_base, cash_total_account_currency, cash_total_base_currency, source) \
             VALUES ('{}', 'acc-sync-snap', '2026-01-01', 'USD', '{{}}', '{{}}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', 'MANUAL_ENTRY')",
            snap_id
        ))
        .execute(&mut conn)
        .expect("insert snapshot");

        diesel::sql_query(format!(
            "INSERT INTO snapshot_positions (snapshot_id, asset_id, quantity, average_cost, total_cost_basis, currency, inception_date, is_alternative, contract_multiplier, created_at, last_updated) \
             VALUES ('{}', 'asset-sync-snap-old', '5', '100', '500', 'USD', '2026-01-01T00:00:00Z', 0, '1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            snap_id
        ))
        .execute(&mut conn)
        .expect("insert stale snapshot_positions");

        // Sanity check: relational row exists.
        let before: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM snapshot_positions WHERE snapshot_id = '{}'",
            snap_id
        ))
        .get_result(&mut conn)
        .expect("count before");
        assert_eq!(before.c, 1);

        drop(conn);

        // Remote sync sends an updated snapshot for the same id with
        // positions JSON referencing the new asset.
        let applied = repo
            .apply_remote_event_lww(
                SyncEntity::Snapshot,
                snap_id.to_string(),
                SyncOperation::Update,
                "evt-snap-update".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                serde_json::json!({
                    "id": snap_id,
                    "accountId": "acc-sync-snap",
                    "snapshotDate": "2026-01-01",
                    "currency": "USD",
                    "positions": "{\"asset-sync-snap-new\":{\"id\":\"POS-asset-sync-snap-new-acc-sync-snap\",\"accountId\":\"acc-sync-snap\",\"assetId\":\"asset-sync-snap-new\",\"quantity\":\"7\",\"averageCost\":\"110\",\"totalCostBasis\":\"770\",\"currency\":\"USD\",\"inceptionDate\":\"2026-01-01T00:00:00Z\",\"contractMultiplier\":\"1\",\"createdAt\":\"2026-01-01T00:00:00Z\",\"lastUpdated\":\"2026-01-01T00:00:00Z\"}}",
                    "cashBalances": "{}",
                    "costBasis": "0",
                    "netContribution": "0",
                    "calculatedAt": "2026-02-01T00:00:00Z",
                    "netContributionBase": "0",
                    "cashTotalAccountCurrency": "0",
                    "cashTotalBaseCurrency": "0",
                    "source": "MANUAL_ENTRY",
                }),
            )
            .await
            .expect("apply snapshot update");
        assert!(applied, "snapshot update event must apply");

        let mut conn = get_connection(&pool).expect("conn");
        // The relational rows for the snapshot must be rebuilt from the
        // freshly synced JSON, not left pointing at the old local asset.
        let after: CountRow = diesel::sql_query(format!(
            "SELECT COUNT(*) AS c FROM snapshot_positions WHERE snapshot_id = '{}'",
            snap_id
        ))
        .get_result(&mut conn)
        .expect("count after");
        assert_eq!(
            after.c, 1,
            "synced relational rows must be rebuilt on sync upsert"
        );
        let row: AssetIdRow = diesel::sql_query(format!(
            "SELECT asset_id FROM snapshot_positions WHERE snapshot_id = '{}'",
            snap_id
        ))
        .get_result(&mut conn)
        .expect("snapshot position asset");
        assert_eq!(row.asset_id, "asset-sync-snap-new");
    }

    #[tokio::test]
    async fn replay_skips_legacy_source_and_malformed_snapshot_date() {
        #[derive(diesel::QueryableByName)]
        struct CountRow {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            c: i64,
        }

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_account_for_test(&mut conn, "acc-sync-invalid").expect("insert account");
        drop(conn);

        let payload = |id: &str, source: &str, snapshot_date: &str| {
            serde_json::json!({
                "id": id,
                "accountId": "acc-sync-invalid",
                "snapshotDate": snapshot_date,
                "currency": "USD",
                "positions": "{}",
                "cashBalances": "{}",
                "costBasis": "0",
                "netContribution": "0",
                "calculatedAt": "2026-02-01T00:00:00Z",
                "netContributionBase": "0",
                "cashTotalAccountCurrency": "0",
                "cashTotalBaseCurrency": "0",
                "source": source,
            })
        };

        let legacy_applied = repo
            .apply_remote_event_lww(
                SyncEntity::Snapshot,
                "snap-legacy-source".to_string(),
                SyncOperation::Create,
                "evt-legacy-source".to_string(),
                "2026-02-01T00:00:00Z".to_string(),
                1,
                payload("snap-legacy-source", "SYNTHETIC", "2026-01-01"),
            )
            .await
            .expect("legacy snapshot event should be acknowledged");
        let malformed_applied = repo
            .apply_remote_event_lww(
                SyncEntity::Snapshot,
                "snap-malformed-date".to_string(),
                SyncOperation::Create,
                "evt-malformed-date".to_string(),
                "2026-02-01T00:00:01Z".to_string(),
                2,
                payload("snap-malformed-date", "CSV_IMPORT", "not-a-date"),
            )
            .await
            .expect("malformed snapshot event should be acknowledged");

        assert!(!legacy_applied);
        assert!(!malformed_applied);
        let mut conn = get_connection(&pool).expect("conn");
        let row: CountRow = diesel::sql_query(
            "SELECT COUNT(*) AS c FROM holdings_snapshots WHERE account_id = 'acc-sync-invalid'",
        )
        .get_result(&mut conn)
        .expect("count snapshots");
        assert_eq!(row.c, 0);
    }

    type ReplayBatchEvent = (
        SyncEntity,
        String,
        SyncOperation,
        String,
        String,
        i64,
        serde_json::Value,
    );

    fn insert_cash_activity_for_test(
        conn: &mut SqliteConnection,
        activity_id: &str,
        account_id: &str,
    ) -> Result<()> {
        let sql = format!(
            "INSERT INTO activities \
             (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
              status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
              fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
              idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('{}', '{}', NULL, 'WITHDRAWAL', NULL, NULL, NULL, 'POSTED', \
                     '2026-01-01T00:00:00Z', NULL, NULL, NULL, '25', '0', 'USD', NULL, NULL, \
                     NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, \
                     '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            escape_sqlite_str(activity_id),
            escape_sqlite_str(account_id)
        );
        diesel::sql_query(sql)
            .execute(conn)
            .map_err(StorageError::from)?;
        Ok(())
    }

    fn custom_taxonomy_bundle(
        taxonomy_id: &str,
        categories: &[(&str, Option<&str>)],
        updated_at: &str,
    ) -> serde_json::Value {
        let categories = categories
            .iter()
            .enumerate()
            .map(|(index, (category_id, parent_id))| {
                serde_json::json!({
                    "id": category_id,
                    "taxonomyId": taxonomy_id,
                    "parentId": parent_id,
                    "name": category_id,
                    "key": category_id,
                    "color": "#123456",
                    "description": null,
                    "sortOrder": index,
                    "createdAt": "2026-03-01T00:00:00+00:00",
                    "updatedAt": updated_at
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "taxonomy": {
                "id": taxonomy_id,
                "name": taxonomy_id,
                "color": "#654321",
                "description": null,
                "isSystem": 0,
                "isSingleSelect": 1,
                "sortOrder": 50,
                "createdAt": "2026-03-01T00:00:00+00:00",
                "updatedAt": updated_at
            },
            "categories": categories
        })
    }

    fn assignment_payload(
        assignment_id: &str,
        activity_id: &str,
        taxonomy_id: &str,
        category_id: &str,
        updated_at: &str,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": assignment_id,
            "activityId": activity_id,
            "taxonomyId": taxonomy_id,
            "categoryId": category_id,
            "weight": 10000,
            "source": "manual",
            "createdAt": "2026-03-01T00:00:00Z",
            "updatedAt": updated_at
        })
    }

    fn account_payload(
        account_id: &str,
        platform_id: &str,
        provider_account_id: Option<&str>,
    ) -> serde_json::Value {
        serde_json::json!({
            "id": account_id,
            "name": "Isolation Account",
            "account_type": "cash",
            "group": serde_json::Value::Null,
            "currency": "USD",
            "is_default": false,
            "is_active": true,
            "platform_id": platform_id,
            "account_number": serde_json::Value::Null,
            "meta": serde_json::Value::Null,
            "provider": provider_account_id.map(|_| "SNAPTRADE"),
            "provider_account_id": provider_account_id,
            "is_archived": false,
            "tracking_mode": "portfolio"
        })
    }

    fn account_create_event(account_id: &str, platform_id: &str, seq: i64) -> ReplayBatchEvent {
        (
            SyncEntity::Account,
            account_id.to_string(),
            SyncOperation::Create,
            format!("evt-account-{account_id}"),
            "2026-02-17T00:00:00Z".to_string(),
            seq,
            account_payload(account_id, platform_id, None),
        )
    }

    fn platform_create_event(platform_id: &str, seq: i64) -> ReplayBatchEvent {
        (
            SyncEntity::Platform,
            platform_id.to_string(),
            SyncOperation::Create,
            format!("evt-platform-{platform_id}"),
            "2026-02-17T00:00:01Z".to_string(),
            seq,
            serde_json::json!({
                "id": platform_id,
                "name": "Isolation Platform",
                "url": "https://isolation.example",
                "external_id": serde_json::Value::Null,
                "kind": "BROKERAGE",
                "website_url": serde_json::Value::Null,
                "logo_url": serde_json::Value::Null
            }),
        )
    }

    /// An event whose apply fails on its own: the payload id does not match the
    /// entity id.
    fn poison_event(seq: i64) -> ReplayBatchEvent {
        (
            SyncEntity::Account,
            "acc-poison".to_string(),
            SyncOperation::Create,
            format!("evt-poison-{seq}"),
            "2026-02-17T00:00:02Z".to_string(),
            seq,
            account_payload("acc-not-poison", "platform-unused", None),
        )
    }

    #[tokio::test]
    async fn category_removal_keeps_newer_child_metadata() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-cascade").expect("insert account");
            insert_cash_activity_for_test(&mut conn, "act-cascade", "acc-cascade")
                .expect("insert activity");
        }

        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "tax-cascade".to_string(),
                SyncOperation::Create,
                "evt-tax-cascade-10".to_string(),
                "2026-03-01T00:00:10Z".to_string(),
                1,
                custom_taxonomy_bundle(
                    "tax-cascade",
                    &[("cat-keep", None), ("cat-drop", None)],
                    "2026-03-01T00:00:10Z",
                ),
            )
            .await
            .expect("create taxonomy"));
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::ActivityTaxonomyAssignment,
                "ata-cascade".to_string(),
                SyncOperation::Create,
                "evt-ata-cascade-30".to_string(),
                "2026-03-01T00:00:30Z".to_string(),
                2,
                assignment_payload(
                    "ata-cascade",
                    "act-cascade",
                    "tax-cascade",
                    "cat-drop",
                    "2026-03-01T00:00:30Z",
                ),
            )
            .await
            .expect("assign category"));

        // A device whose clock is behind removes the category: its event is
        // older than the assignment's last write.
        assert!(repo
            .apply_remote_event_lww(
                SyncEntity::CustomTaxonomy,
                "tax-cascade".to_string(),
                SyncOperation::Update,
                "evt-tax-cascade-20".to_string(),
                "2026-03-01T00:00:20Z".to_string(),
                3,
                custom_taxonomy_bundle(
                    "tax-cascade",
                    &[("cat-keep", None)],
                    "2026-03-01T00:00:20Z"
                ),
            )
            .await
            .expect("remove category"));

        let metadata = repo
            .get_entity_metadata(SyncEntity::ActivityTaxonomyAssignment, "ata-cascade")
            .expect("load metadata")
            .expect("assignment metadata");
        assert_eq!(
            metadata.last_client_timestamp, "2026-03-01T00:00:30Z",
            "an older category removal must not lower the assignment's watermark"
        );
        assert_eq!(metadata.last_op, SyncOperation::Create);

        // The device that removed the category locally keeps the t=30 watermark,
        // so a delayed write from t=25 must be rejected here as well.
        let delayed_applied = repo
            .apply_remote_event_lww(
                SyncEntity::ActivityTaxonomyAssignment,
                "ata-cascade".to_string(),
                SyncOperation::Update,
                "evt-ata-cascade-25".to_string(),
                "2026-03-01T00:00:25Z".to_string(),
                4,
                assignment_payload(
                    "ata-cascade",
                    "act-cascade",
                    "tax-cascade",
                    "cat-keep",
                    "2026-03-01T00:00:25Z",
                ),
            )
            .await
            .expect("apply delayed write");
        assert!(!delayed_applied);
    }

    #[tokio::test]
    async fn replay_batch_skips_failing_event_and_keeps_out_of_order_events() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                account_create_event("acc-iso-error", "platform-iso-error", 10),
                poison_event(11),
                platform_create_event("platform-iso-error", 12),
            ])
            .await
            .expect("the batch isolates the failing event");

        assert_eq!(applied, 2);
        assert_eq!(count_account_rows(&pool, "acc-iso-error"), 1);
        assert_eq!(count_platform_rows(&pool, "platform-iso-error"), 1);
        assert!(!repo.has_applied_event("evt-poison-11").expect("applied"));
        assert!(repo
            .get_entity_metadata(SyncEntity::Account, "acc-poison")
            .expect("metadata")
            .is_none());
    }

    #[tokio::test]
    async fn replay_batch_skips_foreign_key_violation_and_keeps_out_of_order_events() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_portfolio_for_test(&mut conn, "pf-iso", "Isolation").expect("portfolio");
        }

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                account_create_event("acc-iso-fk", "platform-iso-fk", 20),
                (
                    SyncEntity::PortfolioAccount,
                    "pfm_pf-iso_acc-missing".to_string(),
                    SyncOperation::Create,
                    "evt-pfm-missing".to_string(),
                    "2026-02-17T00:00:00Z".to_string(),
                    21,
                    serde_json::json!({
                        "id": "pfm_pf-iso_acc-missing",
                        "portfolio_id": "pf-iso",
                        "account_id": "acc-missing",
                        "sort_order": 0,
                        "created_at": "2026-02-17T00:00:00Z"
                    }),
                ),
                platform_create_event("platform-iso-fk", 22),
            ])
            .await
            .expect("the batch isolates the foreign key violation");

        assert_eq!(applied, 2);
        assert_eq!(count_account_rows(&pool, "acc-iso-fk"), 1);
        assert_eq!(count_platform_rows(&pool, "platform-iso-fk"), 1);
        let mut conn = get_connection(&pool).expect("conn");
        let membership_count: i64 = crate::schema::portfolio_accounts::table
            .filter(crate::schema::portfolio_accounts::id.eq("pfm_pf-iso_acc-missing"))
            .select(count_star())
            .first(&mut conn)
            .expect("count memberships");
        assert_eq!(membership_count, 0);
        assert!(!repo.has_applied_event("evt-pfm-missing").expect("applied"));
        assert!(repo
            .get_entity_metadata(SyncEntity::PortfolioAccount, "pfm_pf-iso_acc-missing")
            .expect("metadata")
            .is_none());
    }

    #[tokio::test]
    async fn replay_batch_isolation_keeps_event_order() {
        // Codex round 2: a retried child must not outlive a later category removal.
        async fn replay(with_poison: bool) -> (i64, Option<SyncEntityMetadata>, Vec<String>) {
            let (pool, writer, _dir) = setup_db();
            let repo = AppSyncRepository::new(pool.clone(), writer);
            {
                let mut conn = get_connection(&pool).expect("conn");
                insert_account_for_test(&mut conn, "acc-order").expect("insert account");
                insert_cash_activity_for_test(&mut conn, "act-order", "acc-order")
                    .expect("insert activity");
            }

            let mut events = Vec::new();
            if with_poison {
                events.push(poison_event(1));
            }
            events.push((
                SyncEntity::ActivityTaxonomyAssignment,
                "ata-order".to_string(),
                SyncOperation::Create,
                "evt-ata-order-10".to_string(),
                "2026-03-01T00:00:10Z".to_string(),
                2,
                assignment_payload(
                    "ata-order",
                    "act-order",
                    "tax-order",
                    "cat-c",
                    "2026-03-01T00:00:10Z",
                ),
            ));
            for (seq, timestamp, categories) in [
                (3, "2026-03-01T00:00:05Z", vec![("cat-c", None)]),
                (4, "2026-03-01T00:00:20Z", vec![("cat-other", None)]),
                (
                    5,
                    "2026-03-01T00:00:40Z",
                    vec![("cat-other", None), ("cat-c", None)],
                ),
            ] {
                events.push((
                    SyncEntity::CustomTaxonomy,
                    "tax-order".to_string(),
                    if seq == 3 {
                        SyncOperation::Create
                    } else {
                        SyncOperation::Update
                    },
                    format!("evt-tax-order-{seq}"),
                    timestamp.to_string(),
                    seq,
                    custom_taxonomy_bundle("tax-order", &categories, timestamp),
                ));
            }

            repo.apply_remote_events_lww_batch(events)
                .await
                .expect("apply ordered batch");

            let mut conn = get_connection(&pool).expect("conn");
            let assignment_count: i64 = crate::schema::activity_taxonomy_assignments::table
                .filter(crate::schema::activity_taxonomy_assignments::activity_id.eq("act-order"))
                .select(count_star())
                .first(&mut conn)
                .expect("count assignments");
            let metadata = repo
                .get_entity_metadata(SyncEntity::ActivityTaxonomyAssignment, "ata-order")
                .expect("metadata");
            let categories: Vec<String> = taxonomy_categories::table
                .filter(taxonomy_categories::taxonomy_id.eq("tax-order"))
                .select(taxonomy_categories::id)
                .order(taxonomy_categories::id.asc())
                .load(&mut conn)
                .expect("categories");
            (assignment_count, metadata, categories)
        }

        let clean = replay(false).await;
        let poisoned = replay(true).await;
        assert_eq!(clean.0, 0, "the category removal cascades the assignment");
        assert_eq!(poisoned.0, clean.0);
        assert_eq!(
            poisoned.1.map(|m| (m.last_op, m.last_client_timestamp)),
            clean.1.map(|m| (m.last_op, m.last_client_timestamp))
        );
        assert_eq!(poisoned.2, clean.2);
    }

    #[tokio::test]
    async fn replay_batch_rollback_discards_patches_queued_by_failed_attempt() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());
        {
            let mut conn = get_connection(&pool).expect("conn");
            diesel::sql_query(
                "INSERT INTO accounts \
                 (id, name, account_type, `group`, currency, is_default, is_active, created_at, updated_at, \
                  platform_id, account_number, meta, provider, provider_account_id, is_archived, tracking_mode) \
                 VALUES ('acc-broker-iso', 'Broker Account', 'cash', NULL, 'USD', 0, 1, \
                         CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, 'SNAPTRADE', \
                         'provider-iso-1', 0, 'portfolio')",
            )
            .execute(&mut conn)
            .expect("insert broker account");
            diesel::sql_query(
                "INSERT INTO activities \
                 (id, account_id, asset_id, activity_type, activity_type_override, source_type, subtype, \
                  status, activity_date, settlement_date, quantity, unit_price, amount, fee, currency, \
                  fx_rate, notes, metadata, source_system, source_record_id, source_group_id, \
                  idempotency_key, import_run_id, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('act-broker-iso', 'acc-broker-iso', NULL, 'BUY', NULL, NULL, NULL, \
                         'POSTED', '2026-01-01T00:00:00Z', NULL, '10', '5', '50', '1', 'USD', \
                         NULL, 'Broker note', NULL, 'SNAPTRADE', 'record-iso-1', NULL, NULL, \
                         NULL, 0, 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            )
            .execute(&mut conn)
            .expect("insert broker activity");
        }
        let identity = broker_activity_identity(
            Some("SNAPTRADE"),
            Some("provider-iso-1"),
            Some("record-iso-1"),
        )
        .expect("broker identity");
        let patch_entity_id = broker_activity_user_patch_entity_id(&identity);

        // The activity update moves the activity to a missing account, so it is
        // the attempt's FK culprit. While it is applied, the patch finds no
        // target and is queued. (An account naming a missing institution is no
        // longer a culprit: replay keeps it without the link.)
        let applied = repo
            .apply_remote_events_lww_batch(vec![
                (
                    SyncEntity::Activity,
                    "act-broker-iso".to_string(),
                    SyncOperation::Update,
                    "evt-broker-iso-activity".to_string(),
                    "2026-02-01T00:00:00Z".to_string(),
                    1,
                    serde_json::json!({
                        "id": "act-broker-iso",
                        "account_id": "acc-missing-iso",
                        "asset_id": serde_json::Value::Null,
                        "activity_type": "BUY",
                        "activity_type_override": serde_json::Value::Null,
                        "source_type": serde_json::Value::Null,
                        "subtype": serde_json::Value::Null,
                        "status": "POSTED",
                        "activity_date": "2026-01-01T00:00:00Z",
                        "settlement_date": serde_json::Value::Null,
                        "quantity": "10",
                        "unit_price": "5",
                        "amount": "50",
                        "fee": "1",
                        "currency": "USD",
                        "fx_rate": serde_json::Value::Null,
                        "notes": "Broker note",
                        "metadata": serde_json::Value::Null,
                        "source_system": "SNAPTRADE",
                        "source_record_id": "record-iso-1",
                        "source_group_id": serde_json::Value::Null,
                        "idempotency_key": serde_json::Value::Null,
                        "import_run_id": serde_json::Value::Null,
                        "is_user_modified": 0,
                        "needs_review": 1,
                        "created_at": "2026-01-01T00:00:00Z",
                        "updated_at": "2026-02-01T00:00:00Z"
                    }),
                ),
                (
                    SyncEntity::BrokerActivityUserPatch,
                    patch_entity_id,
                    SyncOperation::Update,
                    "evt-broker-iso-patch".to_string(),
                    "2026-02-01T00:00:01Z".to_string(),
                    2,
                    serde_json::json!({
                        "sourceSystem": "SNAPTRADE",
                        "providerAccountId": "provider-iso-1",
                        "sourceRecordId": "record-iso-1",
                        "overlay": {
                            "notes": "Synced note",
                            "activityTypeOverride": null,
                            "subtype": null,
                            "needsReview": false
                        }
                    }),
                ),
            ])
            .await
            .expect("the batch isolates the activity update");
        assert_eq!(applied, 1, "the patch applies once the culprit is skipped");

        let mut conn = get_connection(&pool).expect("conn");
        let notes: Option<String> = activities::table
            .find("act-broker-iso")
            .select(activities::notes)
            .first(&mut conn)
            .expect("activity");
        assert_eq!(notes.as_deref(), Some("Synced note"));
        drop(conn);

        let sync_state = writer.sync_state();
        let reapplied = writer
            .exec(move |conn| {
                crate::sync::broker_activity_patch::apply_pending_broker_activity_user_patches_tx(
                    conn,
                    &sync_state.broker_activity_patches,
                )
            })
            .await
            .expect("flush pending patches");
        assert_eq!(
            reapplied, 0,
            "a patch queued by a rolled-back attempt must not stay pending"
        );
    }

    #[tokio::test]
    async fn replay_batch_dead_letters_orphan_taxonomy_categories() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        let orphan_bundle = || {
            custom_taxonomy_bundle(
                "tax-orphan",
                &[("cat-child", Some("cat-missing"))],
                "2026-03-01T00:00:00Z",
            )
        };
        let assert_nothing_persisted = |event_id: &str| {
            let mut conn = get_connection(&pool).expect("conn");
            let taxonomy_count: i64 = taxonomies::table
                .filter(taxonomies::id.eq("tax-orphan"))
                .select(count_star())
                .first(&mut conn)
                .expect("count taxonomies");
            assert_eq!(taxonomy_count, 0);
            let category_count: i64 = taxonomy_categories::table
                .filter(taxonomy_categories::taxonomy_id.eq("tax-orphan"))
                .select(count_star())
                .first(&mut conn)
                .expect("count categories");
            assert_eq!(category_count, 0);
            assert!(repo
                .get_entity_metadata(SyncEntity::CustomTaxonomy, "tax-orphan")
                .expect("metadata")
                .is_none());
            assert!(!repo.has_applied_event(event_id).expect("applied"));
        };

        let applied = repo
            .apply_remote_events_lww_batch(vec![(
                SyncEntity::CustomTaxonomy,
                "tax-orphan".to_string(),
                SyncOperation::Create,
                "evt-orphan-1".to_string(),
                "2026-03-01T00:00:00Z".to_string(),
                1,
                orphan_bundle(),
            )])
            .await
            .expect("the orphan bundle is dead-lettered");
        assert_eq!(applied, 0);
        assert_nothing_persisted("evt-orphan-1");

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                poison_event(2),
                (
                    SyncEntity::CustomTaxonomy,
                    "tax-orphan".to_string(),
                    SyncOperation::Create,
                    "evt-orphan-3".to_string(),
                    "2026-03-01T00:00:00Z".to_string(),
                    3,
                    orphan_bundle(),
                ),
            ])
            .await
            .expect("the orphan bundle is dead-lettered after an isolated event");
        assert_eq!(applied, 0);
        assert_nothing_persisted("evt-orphan-3");
    }

    #[tokio::test]
    async fn replay_batch_blames_only_the_event_that_wrote_the_row() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_account_for_test(&mut conn, "acc-blame").expect("insert account");
            insert_goal_for_test(&mut conn, "goal-blame").expect("insert goal");
        }
        let allocation_update =
            |event_id: &str, timestamp: &str, seq: i64, share: f64, account: &str| {
                (
                    SyncEntity::GoalsAllocation,
                    "alloc-blame".to_string(),
                    SyncOperation::Update,
                    event_id.to_string(),
                    timestamp.to_string(),
                    seq,
                    serde_json::json!({
                        "id": "alloc-blame",
                        "goal_id": "goal-blame",
                        "account_id": account,
                        "share_percent": share,
                        "tax_bucket": serde_json::Value::Null,
                        "created_at": "2026-02-17T00:00:00Z",
                        "updated_at": timestamp,
                    }),
                )
            };

        // The newer update points at a missing account; the older one, which
        // last-writer-wins skips while the newer one is applied, is valid.
        let applied = repo
            .apply_remote_events_lww_batch(vec![
                allocation_update(
                    "evt-blame-newer",
                    "2026-02-17T00:00:20Z",
                    1,
                    80.0,
                    "acc-missing-blame",
                ),
                allocation_update(
                    "evt-blame-older",
                    "2026-02-17T00:00:10Z",
                    2,
                    40.0,
                    "acc-blame",
                ),
            ])
            .await
            .expect("the batch isolates the invalid update");

        assert_eq!(applied, 1, "only the valid update applies");
        let mut conn = get_connection(&pool).expect("conn");
        let share: f64 = goals_allocation::table
            .find("alloc-blame")
            .select(goals_allocation::share_percent)
            .first(&mut conn)
            .expect("allocation");
        assert_eq!(share, 40.0);
        assert!(repo.has_applied_event("evt-blame-older").expect("applied"));
        assert!(!repo.has_applied_event("evt-blame-newer").expect("applied"));
    }

    #[tokio::test]
    async fn replay_batch_isolates_orphan_taxonomy_bundle() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                account_create_event("acc-bundle-iso", "platform-bundle-iso", 1),
                (
                    SyncEntity::CustomTaxonomy,
                    "tax-orphan-iso".to_string(),
                    SyncOperation::Create,
                    "evt-orphan-iso".to_string(),
                    "2026-03-01T00:00:00Z".to_string(),
                    2,
                    custom_taxonomy_bundle(
                        "tax-orphan-iso",
                        &[("cat-child", Some("cat-missing"))],
                        "2026-03-01T00:00:00Z",
                    ),
                ),
                platform_create_event("platform-bundle-iso", 3),
            ])
            .await
            .expect("the batch isolates the orphan bundle");

        assert_eq!(applied, 2);
        assert_eq!(count_account_rows(&pool, "acc-bundle-iso"), 1);
        assert_eq!(count_platform_rows(&pool, "platform-bundle-iso"), 1);
        let mut conn = get_connection(&pool).expect("conn");
        let category_count: i64 = taxonomy_categories::table
            .filter(taxonomy_categories::taxonomy_id.eq("tax-orphan-iso"))
            .select(count_star())
            .first(&mut conn)
            .expect("count categories");
        assert_eq!(category_count, 0);
        assert!(!repo.has_applied_event("evt-orphan-iso").expect("applied"));
    }

    /// This device's own copy of a broker account, as its broker sync made it.
    fn insert_broker_account_for_test(
        conn: &mut SqliteConnection,
        account_id: &str,
        provider_account_id: &str,
    ) {
        insert_account_for_test(conn, account_id).expect("insert account");
        diesel::update(accounts::table.find(account_id))
            .set((
                accounts::provider.eq("SNAPTRADE"),
                accounts::provider_account_id.eq(provider_account_id),
            ))
            .execute(conn)
            .expect("link broker account");
    }

    /// An edit another device made to its own copy of a broker account.
    fn broker_account_event(
        account_id: &str,
        provider_account_id: Option<&str>,
        op: SyncOperation,
        timestamp: &str,
        seq: i64,
    ) -> ReplayBatchEvent {
        let mut payload = account_payload(account_id, "unused", provider_account_id);
        payload["platform_id"] = serde_json::Value::Null;
        (
            SyncEntity::Account,
            account_id.to_string(),
            op,
            format!("evt-{account_id}-{seq}"),
            timestamp.to_string(),
            seq,
            payload,
        )
    }

    async fn apply_one(repo: &AppSyncRepository, event: ReplayBatchEvent) -> bool {
        let (entity, entity_id, op, event_id, timestamp, seq, payload) = event;
        repo.apply_remote_event_lww(entity, entity_id, op, event_id, timestamp, seq, payload)
            .await
            .expect("apply event")
    }

    fn count_account_activities(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) -> i64 {
        let mut conn = get_connection(pool).expect("conn");
        activities::table
            .filter(activities::account_id.eq(account_id))
            .select(count_star())
            .first(&mut conn)
            .expect("count activities")
    }

    fn stored_account_name(
        pool: &Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) -> String {
        let mut conn = get_connection(pool).expect("conn");
        accounts::table
            .find(account_id)
            .select(accounts::name)
            .first(&mut conn)
            .expect("stored account")
    }

    fn renamed_broker_account_event(
        account_id: &str,
        name: &str,
        op: SyncOperation,
        timestamp: &str,
        seq: i64,
    ) -> ReplayBatchEvent {
        let mut event = broker_account_event(account_id, Some("broker-1"), op, timestamp, seq);
        event.6["name"] = serde_json::json!(name);
        event
    }

    #[tokio::test]
    async fn replay_applies_another_devices_edit_to_this_devices_copy() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
            insert_cash_activity_for_test(&mut conn, "act-b", "acc-b").expect("activity");
        }

        // The other device renames its own copy, which this device holds as acc-b.
        let rename = renamed_broker_account_event(
            "acc-a",
            "Renamed on A",
            SyncOperation::Update,
            "2026-03-01T00:00:10Z",
            1,
        );
        assert!(apply_one(&repo, rename.clone()).await);
        assert_eq!(count_account_rows(&pool, "acc-a"), 0);
        assert_eq!(stored_account_name(&pool, "acc-b"), "Renamed on A");
        assert_eq!(count_account_activities(&pool, "acc-b"), 1);
        // The conflict clock is kept under this device's id.
        assert!(repo
            .get_entity_metadata(SyncEntity::Account, "acc-b")
            .expect("metadata")
            .is_some());
        assert!(repo
            .get_entity_metadata(SyncEntity::Account, "acc-a")
            .expect("metadata")
            .is_none());

        // The same event again changes nothing; an older edit loses to it.
        assert!(!apply_one(&repo, rename).await);
        assert!(
            !apply_one(
                &repo,
                renamed_broker_account_event(
                    "acc-a",
                    "Older name",
                    SyncOperation::Update,
                    "2026-03-01T00:00:05Z",
                    2,
                ),
            )
            .await
        );
        assert_eq!(stored_account_name(&pool, "acc-b"), "Renamed on A");

        // A create from an older version, with another provider name, also
        // lands on this device's copy.
        let mut create = renamed_broker_account_event(
            "acc-a",
            "Created on A",
            SyncOperation::Create,
            "2026-03-01T00:00:20Z",
            3,
        );
        create.6["provider"] = serde_json::json!("PLAID");
        assert!(apply_one(&repo, create).await);
        assert_eq!(count_account_rows(&pool, "acc-a"), 0);
        assert_eq!(stored_account_name(&pool, "acc-b"), "Created on A");

        // A delete names only the other device's id, so this device's account
        // and its activity stay.
        apply_one(
            &repo,
            broker_account_event(
                "acc-a",
                Some("broker-1"),
                SyncOperation::Delete,
                "2026-03-01T00:00:40Z",
                4,
            ),
        )
        .await;
        assert_eq!(count_account_rows(&pool, "acc-b"), 1);
        assert_eq!(count_account_activities(&pool, "acc-b"), 1);
    }

    #[tokio::test]
    async fn replay_keeps_a_deleted_or_mismatched_account_edit_off_this_devices_copy() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
        }
        let original_name = stored_account_name(&pool, "acc-b");

        // An event that names one account but carries another's id is refused,
        // even though its broker account matches this device's copy.
        let (entity, entity_id, op, event_id, timestamp, seq, mut payload) =
            renamed_broker_account_event(
                "acc-a",
                "Mismatched",
                SyncOperation::Update,
                "2026-03-01T00:00:05Z",
                1,
            );
        payload["id"] = serde_json::json!("acc-c");
        assert!(repo
            .apply_remote_event_lww(entity, entity_id, op, event_id, timestamp, seq, payload)
            .await
            .is_err());
        assert_eq!(stored_account_name(&pool, "acc-b"), original_name);

        // Once this device has recorded acc-a as deleted, an edit made to it
        // before the delete and delivered after it stays off this device's copy.
        apply_one(
            &repo,
            broker_account_event(
                "acc-a",
                Some("broker-1"),
                SyncOperation::Delete,
                "2026-03-01T00:00:40Z",
                2,
            ),
        )
        .await;
        assert!(
            !apply_one(
                &repo,
                renamed_broker_account_event(
                    "acc-a",
                    "Edited before the delete",
                    SyncOperation::Update,
                    "2026-03-01T00:00:10Z",
                    3,
                ),
            )
            .await
        );
        assert_eq!(stored_account_name(&pool, "acc-b"), original_name);
        assert_eq!(count_account_rows(&pool, "acc-a"), 0);
    }

    #[tokio::test]
    async fn replay_skips_an_edit_when_this_device_holds_two_copies() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
            insert_broker_account_for_test(&mut conn, "acc-dup", "broker-1");
        }

        // Neither copy can be told apart, so the edit adds no third one.
        assert!(
            !apply_one(
                &repo,
                renamed_broker_account_event(
                    "acc-a",
                    "Renamed on A",
                    SyncOperation::Update,
                    "2026-03-01T00:00:10Z",
                    1,
                ),
            )
            .await
        );
        assert_eq!(count_account_rows(&pool, "acc-a"), 0);
        assert_ne!(stored_account_name(&pool, "acc-b"), "Renamed on A");
        assert_ne!(stored_account_name(&pool, "acc-dup"), "Renamed on A");
        assert!(repo.has_applied_event("evt-acc-a-1").expect("applied"));
        assert!(repo
            .get_entity_metadata(SyncEntity::Account, "acc-a")
            .expect("metadata")
            .is_none());
    }

    #[tokio::test]
    async fn replay_applies_other_accounts_under_their_own_id() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
            // Two copies already here: an edit to one of them still applies.
            insert_broker_account_for_test(&mut conn, "acc-dup", "broker-1");
        }

        let cases = [
            // This device has the id, though another account shares its broker id.
            ("acc-dup", Some("broker-1"), "Renamed copy"),
            // A broker account this device doesn't have.
            ("acc-new", Some("broker-2"), "New broker account"),
            // A manual account, and a blank broker id.
            ("acc-manual", None, "Manual"),
            ("acc-blank", Some("  "), "Blank broker id"),
        ];
        for (seq, (account_id, provider_account_id, name)) in cases.into_iter().enumerate() {
            let mut event = broker_account_event(
                account_id,
                provider_account_id,
                SyncOperation::Update,
                "2026-03-01T00:00:10Z",
                seq as i64 + 1,
            );
            event.6["name"] = serde_json::json!(name);
            assert!(apply_one(&repo, event).await, "{account_id} applies");
            assert_eq!(stored_account_name(&pool, account_id), name);
        }
    }

    #[tokio::test]
    async fn replay_page_applies_an_edit_to_this_devices_copy() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
            insert_portfolio_for_test(&mut conn, "pf-dup", "Duplicate").expect("portfolio");
        }

        let applied = repo
            .apply_remote_events_lww_batch(vec![
                renamed_broker_account_event(
                    "acc-a",
                    "Renamed on A",
                    SyncOperation::Update,
                    "2026-03-01T00:00:10Z",
                    1,
                ),
                // A record for the other device's id still has no account to
                // point at here.
                (
                    SyncEntity::PortfolioAccount,
                    "pfm_pf-dup_acc-a".to_string(),
                    SyncOperation::Create,
                    "evt-pfm-dup".to_string(),
                    "2026-03-01T00:00:11Z".to_string(),
                    2,
                    serde_json::json!({
                        "id": "pfm_pf-dup_acc-a",
                        "portfolio_id": "pf-dup",
                        "account_id": "acc-a",
                        "sort_order": 0,
                        "created_at": "2026-03-01T00:00:11Z"
                    }),
                ),
                platform_create_event("platform-dup", 3),
            ])
            .await
            .expect("the page applies");

        assert_eq!(applied, 2);
        assert_eq!(count_account_rows(&pool, "acc-a"), 0);
        assert_eq!(stored_account_name(&pool, "acc-b"), "Renamed on A");
        assert_eq!(count_platform_rows(&pool, "platform-dup"), 1);
        assert!(repo.has_applied_event("evt-acc-a-1").expect("applied"));
        assert!(!repo.has_applied_event("evt-pfm-dup").expect("applied"));
    }

    #[tokio::test]
    async fn replay_page_adds_a_broker_account_after_deleting_the_copy_it_replaces() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        {
            let mut conn = get_connection(&pool).expect("conn");
            insert_broker_account_for_test(&mut conn, "acc-b", "broker-1");
        }

        repo.apply_remote_events_lww_batch(vec![
            broker_account_event(
                "acc-b",
                Some("broker-1"),
                SyncOperation::Delete,
                "2026-03-01T00:00:10Z",
                1,
            ),
            broker_account_event(
                "acc-a",
                Some("broker-1"),
                SyncOperation::Update,
                "2026-03-01T00:00:11Z",
                2,
            ),
        ])
        .await
        .expect("the page applies");

        assert_eq!(count_account_rows(&pool, "acc-b"), 0);
        assert_eq!(count_account_rows(&pool, "acc-a"), 1);
    }

    #[tokio::test]
    async fn known_outbox_event_ids_clears_on_snapshot_restore() {
        let (source_pool, source_writer, _source_dir) = setup_db();
        let source_repo = AppSyncRepository::new(source_pool, source_writer);
        let (snapshot_bytes, cursor) = source_repo
            .export_snapshot_sqlite_image_with_cursor(Vec::new())
            .await
            .expect("export snapshot");

        let snap_dir = tempdir().expect("tempdir");
        let snap_file = snap_dir.path().join("snap.sqlite");
        std::fs::write(&snap_file, &snapshot_bytes).expect("write snapshot");

        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer.clone());
        let event_id = "evt-local-sent-1".to_string();
        let event_id_for_insert = event_id.clone();
        writer
            .exec(move |conn| {
                let mut request = OutboxWriteRequest::new(
                    SyncEntity::Account,
                    "acc-local-1",
                    SyncOperation::Create,
                    serde_json::json!({ "id": "acc-local-1", "name": "Local" }),
                );
                request.event_id = Some(event_id_for_insert);
                insert_outbox_event(conn, request)?;
                Ok(())
            })
            .await
            .expect("insert outbox");
        repo.mark_outbox_sent(vec![event_id.clone()])
            .await
            .expect("mark sent");

        let before = repo
            .known_outbox_event_ids(&[event_id.clone(), "evt-other".to_string()])
            .expect("query before restore");
        assert!(before.contains(&event_id));
        assert!(!before.contains("evt-other"));

        repo.restore_snapshot_tables_from_file(
            snap_file.to_string_lossy().to_string(),
            Vec::new(),
            cursor,
            "device-local".to_string(),
            Some(1),
        )
        .await
        .expect("restore snapshot");

        let after = repo
            .known_outbox_event_ids(&[event_id])
            .expect("query after restore");
        assert!(after.is_empty());
    }

    #[tokio::test]
    async fn portfolio_sync_consent_defaults_off_for_fresh_and_preserves_legacy_installs() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer.clone());

        // Fresh install defaults to false.
        assert!(!repo.is_portfolio_sync_enabled().expect("fresh default"));

        // Explicit toggle persists and is reflected in engine status.
        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("enable consent");
        assert!(repo.is_portfolio_sync_enabled().expect("explicit true"));
        assert!(
            repo.get_engine_status()
                .expect("status")
                .portfolio_sync_enabled
        );

        repo.set_portfolio_sync_enabled(false)
            .await
            .expect("disable consent");
        assert!(!repo.is_portfolio_sync_enabled().expect("explicit false"));
        assert!(
            !repo
                .get_engine_status()
                .expect("status")
                .portfolio_sync_enabled
        );

        // Legacy install without the explicit setting preserves enabled=true when prior
        // sync progress (last_bootstrap_at, cursor > 0, engine timestamps, or paused) exists.
        let (legacy_pool, legacy_writer, _legacy_dir) = setup_db();
        let legacy_repo = AppSyncRepository::new(legacy_pool.clone(), legacy_writer);
        legacy_repo
            .reset_and_mark_bootstrap_complete("legacy-dev".to_string(), Some(1))
            .await
            .expect("mark bootstrap complete");
        // Remove the explicit setting row to simulate an upgrade from a version before
        // `device_sync.portfolio_sync_enabled` existed.
        {
            let mut conn = legacy_pool.get().expect("conn");
            diesel::delete(
                crate::schema::app_settings::table.filter(
                    crate::schema::app_settings::setting_key
                        .eq(DEVICE_SYNC_PORTFOLIO_ENABLED_SETTING_KEY),
                ),
            )
            .execute(&mut conn)
            .expect("delete explicit consent key");
        }
        assert!(legacy_repo
            .is_portfolio_sync_enabled()
            .expect("legacy last_bootstrap_at fallback preserved"));

        // Also verify cursor > 0 fallback when last_bootstrap_at is NULL.
        legacy_repo
            .reset_local_sync_session()
            .await
            .expect("reset session");
        legacy_repo.set_cursor(7).await.expect("set cursor");
        assert!(legacy_repo
            .is_portfolio_sync_enabled()
            .expect("legacy cursor > 0 fallback preserved"));

        // Also verify paused-setting fallback when cursor == 0 and no bootstrap row exists.
        legacy_repo
            .reset_local_sync_session()
            .await
            .expect("reset session");
        legacy_repo.set_sync_paused(true).await.expect("set paused");
        assert!(legacy_repo
            .is_portfolio_sync_enabled()
            .expect("legacy paused fallback preserved"));

        // Explicit opt-out overrides legacy fallback.
        legacy_repo
            .set_portfolio_sync_enabled(false)
            .await
            .expect("opt out");
        assert!(!legacy_repo
            .is_portfolio_sync_enabled()
            .expect("explicit opt-out wins"));

        // Full local sync session reset clears the setting back to default false.
        legacy_repo
            .reset_local_sync_session()
            .await
            .expect("reset session");
        assert!(!legacy_repo
            .is_portfolio_sync_enabled()
            .expect("cleared after reset"));
    }

    #[tokio::test]
    async fn initial_snapshot_bootstrap_preserves_post_export_outbox_edits() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool.clone(), writer);
        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("enable consent");

        // Enqueue an edit BEFORE snapshot export.
        {
            let mut conn = pool.get().expect("conn");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-pre".to_string(),
                    SyncOperation::Create,
                    serde_json::json!({"id": "goal-pre"}),
                ),
            )
            .expect("insert pre-export outbox event");
        }

        let (_bytes, _cursor, _gen, max_outbox_rowid) = repo
            .export_snapshot_sqlite_image_with_anchors(Vec::new())
            .await
            .expect("export snapshot with anchors");
        assert!(max_outbox_rowid > 0);

        // Simulate a concurrent user edit written AFTER export while the snapshot uploads.
        {
            let mut conn = pool.get().expect("conn");
            insert_outbox_event(
                &mut conn,
                OutboxWriteRequest::new(
                    SyncEntity::Goal,
                    "goal-post".to_string(),
                    SyncOperation::Create,
                    serde_json::json!({"id": "goal-post"}),
                ),
            )
            .expect("insert post-export outbox event");
        }

        repo.complete_initial_snapshot_bootstrap(
            "dev-init".to_string(),
            Some(2),
            Some(1),
            max_outbox_rowid,
        )
        .await
        .expect("complete initial snapshot bootstrap");

        assert!(
            !repo.needs_bootstrap("dev-init").expect("bootstrap check"),
            "bootstrap must be marked complete"
        );
        assert_eq!(
            repo.get_portfolio_generation().expect("generation"),
            Some(1)
        );
        let remaining = repo.list_pending_outbox(10).expect("pending outbox");
        assert_eq!(remaining.len(), 1, "post-export edit must be preserved");
        assert_eq!(remaining[0].entity_id, "goal-post");
    }

    #[tokio::test]
    async fn stale_repair_clears_obsolete_bootstrap_and_reset_preserves_explicit_opt_out() {
        let (pool, writer, _dir) = setup_db();
        let repo = AppSyncRepository::new(pool, writer);

        // Bootstrap device at key version 1.
        repo.set_portfolio_sync_enabled(true)
            .await
            .expect("enable consent");
        repo.reset_and_mark_bootstrap_complete_with_generation(
            "dev-stale".to_string(),
            Some(1),
            Some(1),
        )
        .await
        .expect("bootstrap v1");
        assert!(!repo.needs_bootstrap("dev-stale").expect("bootstrapped"));

        // Pre-credential re-pair teardown must atomically disable consent and
        // invalidate obsolete bootstrap markers BEFORE any Cloud confirmation.
        repo.prepare_local_state_for_re_pair()
            .await
            .expect("prepare for re-pair");
        assert!(
            !repo.is_portfolio_sync_enabled().expect("consent disabled"),
            "prepare_local_state_for_re_pair must disable consent before credential mutation"
        );
        assert!(
            repo.needs_bootstrap("dev-stale")
                .expect("bootstrap invalidated"),
            "prepare_local_state_for_re_pair must invalidate last_bootstrap_at before credential mutation"
        );

        // Re-pairing the same device on key version 2 must invalidate obsolete bootstrap state.
        repo.mark_device_trusted_awaiting_bootstrap("dev-stale".to_string(), Some(2))
            .await
            .expect("mark awaiting bootstrap");
        assert!(
            repo.needs_bootstrap("dev-stale")
                .expect("stale repair must require bootstrap"),
            "same-device re-pairing must invalidate prior last_bootstrap_at"
        );

        // Explicitly opting out must NOT be silently flipped back to enabled by a stream reset.
        repo.set_portfolio_sync_enabled(false)
            .await
            .expect("opt out");
        repo.reset_and_mark_bootstrap_complete_with_generation(
            "dev-stale".to_string(),
            Some(2),
            Some(2),
        )
        .await
        .expect("reset stream while opted out");
        assert!(
            !repo
                .is_portfolio_sync_enabled()
                .expect("consent preserved on reset"),
            "stream reset must not silently re-enable an explicit opt-out"
        );
    }

    #[tokio::test]
    async fn rebind_replay_invalidates_stale_cursor_and_preserves_cursor_on_rename() {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{
            AccountRepositoryTrait, AccountUpdate, BrokerAccountBinding, NewAccount, TrackingMode,
        };

        let (pool_a, writer_a, _dir_a) = setup_db();
        let (pool_b, writer_b, _dir_b) = setup_db();
        let sync_a = AppSyncRepository::new(pool_a.clone(), writer_a.clone());
        let sync_b = AppSyncRepository::new(pool_b.clone(), writer_b.clone());
        let acc_a = AccountRepository::new(pool_a.clone(), writer_a);
        let acc_b = AccountRepository::new(pool_b.clone(), writer_b);

        let mut initial = NewAccount {
            id: None,
            name: "Brokerage".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: Some("1111".to_string()),
            meta: Some(serde_json::json!({ "institution_account_id": "inst-100" }).to_string()),
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("old-prov-1".to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Holdings,
        };
        let a_row = acc_a.create(initial.clone()).await.unwrap();
        initial.id = None;
        let b_row = acc_b.create(initial).await.unwrap();
        assert_eq!(a_row.id, b_row.id);

        {
            let mut conn = get_connection(&pool_b).unwrap();
            diesel::sql_query(
                "INSERT INTO brokers_sync_state (account_id, provider, last_successful_at, sync_status, created_at, updated_at) \
                 VALUES (?, 'SNAPTRADE', '2026-12-10T00:00:00Z', 'SUCCESS', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .bind::<diesel::sql_types::Text, _>(&b_row.id)
            .execute(&mut conn)
            .unwrap();
        }

        // 1. Rename with unchanged binding preserves Device B's broker cursor.
        acc_a
            .update(AccountUpdate {
                id: Some(a_row.id.clone()),
                name: "Primary Brokerage".to_string(),
                account_type: "SECURITIES".to_string(),
                group: None,
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: None,
                tracking_mode: None,
                clear_pending_review: false,
            })
            .await
            .unwrap();
        let ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                ev.entity,
                ev.entity_id.clone(),
                ev.op,
                ev.event_id.clone(),
                ev.client_timestamp.clone(),
                1,
                serde_json::from_str(&ev.payload).unwrap(),
            )
            .await
            .unwrap();
        sync_a.mark_outbox_sent(vec![ev.event_id]).await.unwrap();

        assert_eq!(
            acc_b.get_by_id(&b_row.id).unwrap().name,
            "Primary Brokerage"
        );
        {
            let mut conn = get_connection(&pool_b).unwrap();
            let count: i64 = crate::schema::brokers_sync_state::table
                .filter(crate::schema::brokers_sync_state::account_id.eq(&b_row.id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(
                count, 1,
                "rename with same binding must preserve broker cursor"
            );
        }

        // 2. Rebind to new-prov-2 updates binding/meta and invalidates Device B's cursor.
        acc_a
            .rebind_broker_account(
                &a_row.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "new-prov-2".to_string(),
                    institution_account_id: Some("inst-100".to_string()),
                    brokerage_authorization: Some("auth-2".to_string()),
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();
        let ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                ev.entity,
                ev.entity_id.clone(),
                ev.op,
                ev.event_id.clone(),
                ev.client_timestamp.clone(),
                2,
                serde_json::from_str(&ev.payload).unwrap(),
            )
            .await
            .unwrap();

        let b_after = acc_b.get_by_id(&b_row.id).unwrap();
        assert_eq!(b_after.provider_account_id.as_deref(), Some("new-prov-2"));
        assert_eq!(
            b_after.institution_account_id().as_deref(),
            Some("inst-100")
        );
        {
            let mut conn = get_connection(&pool_b).unwrap();
            let count: i64 = crate::schema::brokers_sync_state::table
                .filter(crate::schema::brokers_sync_state::account_id.eq(&b_row.id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(
                count, 0,
                "rebind replay must invalidate stale broker cursor"
            );
        }
    }

    #[tokio::test]
    async fn rebind_replay_resolves_concurrent_derived_duplicates_and_lww_conflicts() {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{
            AccountRepositoryTrait, BrokerAccountBinding, NewAccount, TrackingMode,
        };

        let (pool_a, writer_a, _dir_a) = setup_db();
        let (pool_b, writer_b, _dir_b) = setup_db();
        let sync_a = AppSyncRepository::new(pool_a.clone(), writer_a.clone());
        let sync_b = AppSyncRepository::new(pool_b.clone(), writer_b.clone());
        let acc_a = AccountRepository::new(pool_a.clone(), writer_a);
        let acc_b = AccountRepository::new(pool_b.clone(), writer_b);

        let make_broker = |prov_id: &str| NewAccount {
            id: None,
            name: "Brokerage".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: Some(serde_json::json!({ "institution_account_id": "inst-9" }).to_string()),
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some(prov_id.to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Holdings,
        };
        let permanent_a = acc_a.create(make_broker("old-prov-1")).await.unwrap();
        let permanent_b = acc_b.create(make_broker("old-prov-1")).await.unwrap();
        assert_eq!(permanent_a.id, permanent_b.id);

        // Case A1: Empty unmodified derived duplicate on Device B is deleted on rebind replay.
        let derived_empty_b = acc_b.create(make_broker("new-prov-empty")).await.unwrap();
        acc_a
            .rebind_broker_account(
                &permanent_a.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "new-prov-empty".to_string(),
                    institution_account_id: Some("inst-9".to_string()),
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();
        let ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                ev.entity,
                ev.entity_id.clone(),
                ev.op,
                ev.event_id.clone(),
                ev.client_timestamp.clone(),
                10,
                serde_json::from_str(&ev.payload).unwrap(),
            )
            .await
            .unwrap();
        sync_a.mark_outbox_sent(vec![ev.event_id]).await.unwrap();

        assert!(
            acc_b.get_by_id(&derived_empty_b.id).is_err(),
            "empty unmodified derived duplicate should be removed"
        );
        assert_eq!(
            acc_b
                .get_by_id(&permanent_b.id)
                .unwrap()
                .provider_account_id
                .as_deref(),
            Some("new-prov-empty")
        );

        // Case A2: Populated derived duplicate on Device B is detached & archived (preserving rows).
        let derived_pop_b = acc_b.create(make_broker("new-prov-pop")).await.unwrap();
        {
            let mut conn = get_connection(&pool_b).unwrap();
            diesel::sql_query(
                "INSERT INTO activities (id, account_id, activity_type, status, activity_date, currency, amount, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('act-derived-1', ?, 'DEPOSIT', 'POSTED', '2026-12-30T00:00:00Z', 'USD', '100', 0, 0, '2026-12-30T00:00:00Z', '2026-12-30T00:00:00Z')",
            )
            .bind::<diesel::sql_types::Text, _>(&derived_pop_b.id)
            .execute(&mut conn)
            .unwrap();
        }
        acc_a
            .rebind_broker_account(
                &permanent_a.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "new-prov-pop".to_string(),
                    institution_account_id: Some("inst-9".to_string()),
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();
        let ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                ev.entity,
                ev.entity_id.clone(),
                ev.op,
                ev.event_id.clone(),
                ev.client_timestamp.clone(),
                11,
                serde_json::from_str(&ev.payload).unwrap(),
            )
            .await
            .unwrap();
        sync_a.mark_outbox_sent(vec![ev.event_id]).await.unwrap();

        let archived_dup = acc_b.get_by_id(&derived_pop_b.id).unwrap();
        assert_eq!(archived_dup.provider_account_id, None);
        assert!(archived_dup.is_archived);
        assert_eq!(
            acc_b
                .get_by_id(&permanent_b.id)
                .unwrap()
                .provider_account_id
                .as_deref(),
            Some("new-prov-pop")
        );

        // Case B: Conflicting distinct user-edited accounts resolved deterministically by LWW.
        let mut manual = NewAccount {
            id: None,
            name: "Local Winner".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: None,
            provider_account_id: None,
            is_archived: false,
            tracking_mode: TrackingMode::Transactions,
        };
        let local_winner_row = acc_b.create(manual.clone()).await.unwrap();
        manual.name = "Remote Loser".to_string();
        let remote_loser_row = acc_b.create(manual).await.unwrap();

        sync_b
            .apply_remote_event_lww(
                SyncEntity::Account,
                local_winner_row.id.clone(),
                SyncOperation::Update,
                "evt-local-win".to_string(),
                "2099-01-02T00:00:00.000Z".to_string(),
                20,
                serde_json::json!({
                    "id": local_winner_row.id,
                    "name": "Local Winner",
                    "account_type": "SECURITIES",
                    "currency": "USD",
                    "is_default": false,
                    "is_active": true,
                    "is_archived": false,
                    "tracking_mode": "TRANSACTIONS",
                    "provider": "SNAPTRADE",
                    "provider_account_id": "shared-prov"
                }),
            )
            .await
            .unwrap();

        sync_b
            .apply_remote_event_lww(
                SyncEntity::Account,
                remote_loser_row.id.clone(),
                SyncOperation::Update,
                "evt-remote-lose".to_string(),
                "2099-01-01T00:00:00.000Z".to_string(),
                21,
                serde_json::json!({
                    "id": remote_loser_row.id,
                    "name": "Remote Loser Renamed",
                    "account_type": "SECURITIES",
                    "currency": "USD",
                    "is_default": false,
                    "is_active": true,
                    "is_archived": false,
                    "tracking_mode": "TRANSACTIONS",
                    "provider": "SNAPTRADE",
                    "provider_account_id": "shared-prov"
                }),
            )
            .await
            .unwrap();

        assert_eq!(
            acc_b
                .get_by_id(&local_winner_row.id)
                .unwrap()
                .provider_account_id
                .as_deref(),
            Some("shared-prov")
        );
        let loser_after = acc_b.get_by_id(&remote_loser_row.id).unwrap();
        assert_eq!(loser_after.name, "Remote Loser Renamed");
        assert_eq!(loser_after.provider_account_id, None);

        // Newer event on remote_loser wins and detaches local_winner.
        sync_b
            .apply_remote_event_lww(
                SyncEntity::Account,
                remote_loser_row.id.clone(),
                SyncOperation::Update,
                "evt-remote-takes-over".to_string(),
                "2099-01-03T00:00:00.000Z".to_string(),
                22,
                serde_json::json!({
                    "id": remote_loser_row.id,
                    "name": "Remote Winner Now",
                    "account_type": "SECURITIES",
                    "currency": "USD",
                    "is_default": false,
                    "is_active": true,
                    "is_archived": false,
                    "tracking_mode": "TRANSACTIONS",
                    "provider": "SNAPTRADE",
                    "provider_account_id": "shared-prov"
                }),
            )
            .await
            .unwrap();

        assert_eq!(
            acc_b
                .get_by_id(&local_winner_row.id)
                .unwrap()
                .provider_account_id,
            None
        );
        assert_eq!(
            acc_b
                .get_by_id(&remote_loser_row.id)
                .unwrap()
                .provider_account_id
                .as_deref(),
            Some("shared-prov")
        );
    }

    #[tokio::test]
    async fn rebind_replay_preserves_canonical_id_when_receiver_lacks_original_and_keeps_referenced_duplicates(
    ) {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{
            AccountRepositoryTrait, BrokerAccountBinding, NewAccount, TrackingMode,
        };

        let (pool_a, writer_a, _dir_a) = setup_db();
        let (pool_b, writer_b, _dir_b) = setup_db();
        let sync_a = AppSyncRepository::new(pool_a.clone(), writer_a.clone());
        let sync_b = AppSyncRepository::new(pool_b.clone(), writer_b.clone());
        let acc_a = AccountRepository::new(pool_a.clone(), writer_a);
        let acc_b = AccountRepository::new(pool_b.clone(), writer_b);

        // Device A has an original permanent account that Device B does NOT have yet.
        let orig_a = acc_a
            .create(NewAccount {
                id: None,
                name: "Original Permanent".to_string(),
                account_type: "SECURITIES".to_string(),
                group: None,
                currency: "USD".to_string(),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: false,
                tracking_mode: TrackingMode::Holdings,
            })
            .await
            .unwrap();
        let create_ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        // Simulate Device B not having pulled the initial Create yet.
        sync_a
            .mark_outbox_sent(vec![create_ev.event_id])
            .await
            .unwrap();

        // Device B independently discovers `prov-x` under its derived ID.
        let derived_b = acc_b
            .create(NewAccount {
                id: None,
                name: "Derived Copy".to_string(),
                account_type: "SECURITIES".to_string(),
                group: None,
                currency: "USD".to_string(),
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: Some("SNAPTRADE".to_string()),
                provider_account_id: Some("prov-x".to_string()),
                is_archived: false,
                tracking_mode: TrackingMode::Holdings,
            })
            .await
            .unwrap();

        // Attach a user-configured allocation target to `derived_b` (no activities/snapshots).
        {
            let mut conn = get_connection(&pool_b).unwrap();
            diesel::sql_query(
                "INSERT INTO taxonomies (id, name, scope, is_single_select, is_system, sort_order, created_at, updated_at) \
                 VALUES ('tax-1', 'Asset Class', 'ASSET', 1, 0, 0, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .execute(&mut conn)
            .unwrap();
            diesel::sql_query(
                "INSERT INTO allocation_targets (id, name, scope_type, scope_id, taxonomy_id) \
                 VALUES ('target-1', 'Target', 'account', ?, 'tax-1')",
            )
            .bind::<diesel::sql_types::Text, _>(&derived_b.id)
            .execute(&mut conn)
            .unwrap();
        }

        // Device A explicitly rebinds `orig_a -> prov-x` and Device B replays it.
        acc_a
            .rebind_broker_account(
                &orig_a.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "prov-x".to_string(),
                    institution_account_id: Some("inst-x".to_string()),
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();
        let rebind_ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                rebind_ev.entity,
                rebind_ev.entity_id.clone(),
                rebind_ev.op,
                rebind_ev.event_id.clone(),
                rebind_ev.client_timestamp.clone(),
                30,
                serde_json::from_str(&rebind_ev.payload).unwrap(),
            )
            .await
            .unwrap();
        sync_a
            .mark_outbox_sent(vec![rebind_ev.event_id])
            .await
            .unwrap();

        // Device B must preserve canonical `orig_a.id` bound to `prov-x` (NOT remap onto `derived_b`).
        let orig_on_b = acc_b
            .get_by_id(&orig_a.id)
            .expect("canonical permanent account ID must exist on Device B");
        assert_eq!(orig_on_b.provider_account_id.as_deref(), Some("prov-x"));

        // `derived_b` had an allocation target, so it must be detached & archived (not deleted),
        // keeping its allocation target intact.
        let derived_after = acc_b
            .get_by_id(&derived_b.id)
            .expect("referenced derived duplicate must be preserved detached/archived");
        assert_eq!(derived_after.provider_account_id, None);
        assert!(derived_after.is_archived);
        {
            let mut conn = get_connection(&pool_b).unwrap();
            let target_count: i64 = crate::schema::allocation_targets::table
                .filter(crate::schema::allocation_targets::scope_id.eq(&derived_b.id))
                .count()
                .get_result(&mut conn)
                .unwrap();
            assert_eq!(
                target_count, 1,
                "user allocation target must not be deleted"
            );
        }

        // Now Device A detaches `orig_a` -> Device B detaches `orig_a` cleanly, leaving ZERO
        // accounts connected to `prov-x`.
        acc_a.detach_broker_account(&orig_a.id).await.unwrap();
        let detach_ev = sync_a.list_pending_outbox(10).unwrap().pop().unwrap();
        sync_b
            .apply_remote_event_lww(
                detach_ev.entity,
                detach_ev.entity_id.clone(),
                detach_ev.op,
                detach_ev.event_id.clone(),
                detach_ev.client_timestamp.clone(),
                31,
                serde_json::from_str(&detach_ev.payload).unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            acc_b.get_by_id(&orig_a.id).unwrap().provider_account_id,
            None
        );
        let connected: Vec<_> = acc_b
            .list(None, None, None)
            .unwrap()
            .into_iter()
            .filter(|account| account.provider_account_id.as_deref() == Some("prov-x"))
            .collect();
        assert!(
            connected.is_empty(),
            "no account should remain connected to prov-x"
        );
    }

    #[tokio::test]
    async fn local_identity_backfill_cannot_overwrite_peer_rename_or_rebind() {
        use crate::accounts::AccountRepository;
        use wealthfolio_core::accounts::{
            AccountRepositoryTrait, AccountUpdate, BrokerAccountBinding, NewAccount, TrackingMode,
        };

        let (pool_a, writer_a, _dir_a) = setup_db();
        let (pool_b, writer_b, _dir_b) = setup_db();
        let sync_a = AppSyncRepository::new(pool_a.clone(), writer_a.clone());
        let sync_b = AppSyncRepository::new(pool_b.clone(), writer_b.clone());
        let acc_a = AccountRepository::new(pool_a.clone(), writer_a);
        let acc_b = AccountRepository::new(pool_b.clone(), writer_b);

        let make_initial = || NewAccount {
            id: None,
            name: "Brokerage".to_string(),
            account_type: "SECURITIES".to_string(),
            group: None,
            currency: "USD".to_string(),
            is_default: false,
            is_active: true,
            platform_id: None,
            account_number: None,
            meta: None,
            provider: Some("SNAPTRADE".to_string()),
            provider_account_id: Some("prov-1".to_string()),
            is_archived: false,
            tracking_mode: TrackingMode::Holdings,
        };
        let a_row = acc_a.create(make_initial()).await.unwrap();
        let b_row = acc_b.create(make_initial()).await.unwrap();
        assert_eq!(a_row.id, b_row.id);

        // Device A renames and rebinds the account before Device B pulls.
        acc_a
            .update(AccountUpdate {
                id: Some(a_row.id.clone()),
                name: "User Renamed".to_string(),
                account_type: "SECURITIES".to_string(),
                group: None,
                is_default: false,
                is_active: true,
                platform_id: None,
                account_number: None,
                meta: None,
                provider: None,
                provider_account_id: None,
                is_archived: None,
                tracking_mode: None,
                clear_pending_review: false,
            })
            .await
            .unwrap();
        acc_a
            .rebind_broker_account(
                &a_row.id,
                BrokerAccountBinding {
                    provider: "SNAPTRADE".to_string(),
                    provider_account_id: "prov-2".to_string(),
                    institution_account_id: Some("inst-1".to_string()),
                    brokerage_authorization: None,
                    platform_id: None,
                    account_number: None,
                    reactivate_if_archived: false,
                    replace_existing_binding: false,
                },
            )
            .await
            .unwrap();

        // Device B runs opportunistic background backfill locally AFTER Device A's edits.
        acc_b
            .backfill_broker_identity(&b_row.id, "prov-1", Some("inst-1".to_string()))
            .await
            .unwrap();

        // Device B must emit ZERO sync outbox events from background backfill.
        assert!(sync_b.list_pending_outbox(10).unwrap().is_empty());

        // When Device B pulls Device A's events, A's rename and rebind win cleanly.
        for (idx, ev) in sync_a
            .list_pending_outbox(10)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            sync_b
                .apply_remote_event_lww(
                    ev.entity,
                    ev.entity_id,
                    ev.op,
                    ev.event_id,
                    ev.client_timestamp,
                    (idx + 1) as i64,
                    serde_json::from_str(&ev.payload).unwrap(),
                )
                .await
                .unwrap();
        }
        let b_after = acc_b.get_by_id(&b_row.id).unwrap();
        assert_eq!(b_after.name, "User Renamed");
        assert_eq!(b_after.provider_account_id.as_deref(), Some("prov-2"));
    }
}
