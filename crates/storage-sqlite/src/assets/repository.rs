use async_trait::async_trait;
use diesel::prelude::*;
use diesel::r2d2::{self, Pool};
use diesel::sqlite::SqliteConnection;
use std::sync::Arc;

use wealthfolio_core::assets::{Asset, AssetRepositoryTrait, NewAsset, UpdateAssetProfile};
use wealthfolio_core::{Error, Result};

use super::model::{AssetDB, InsertableAssetDB};
use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::portfolio::allocation_targets::AllocationTargetAssetWeightDB;
use crate::schema::{activities, allocation_target_asset_weights, assets, quotes};
use crate::utils::chunk_for_sqlite;

/// Repository for managing asset data in the database
pub struct AssetRepository {
    pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl AssetRepository {
    /// Creates a new AssetRepository instance
    pub fn new(
        pool: Arc<Pool<r2d2::ConnectionManager<SqliteConnection>>>,
        writer: WriteHandle,
    ) -> Self {
        Self { pool, writer }
    }

    /// Retrieves an asset by its ID
    pub fn get_by_id_impl(&self, asset_id: &str) -> Result<Asset> {
        let mut conn = get_connection(&self.pool)?;

        let result = assets::table
            .select(AssetDB::as_select())
            .find(asset_id)
            .first::<AssetDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(result.into())
    }

    /// Lists all assets in the database
    pub fn list_impl(&self) -> Result<Vec<Asset>> {
        let mut conn = get_connection(&self.pool)?;

        let results = assets::table
            .select(AssetDB::as_select())
            .load::<AssetDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(results.into_iter().map(Asset::from).collect())
    }

    pub fn list_by_asset_ids_impl(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
        if asset_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let mut all_results = Vec::new();

        // Chunk the asset_ids to avoid SQLite parameter limits
        for chunk in chunk_for_sqlite(asset_ids) {
            let results = assets::table
                .select(AssetDB::as_select())
                .filter(assets::id.eq_any(chunk))
                .load::<AssetDB>(&mut conn)
                .map_err(StorageError::from)?;

            all_results.extend(results.into_iter().map(Asset::from));
        }

        Ok(all_results)
    }

    /// Search for assets by display_code or name (case-insensitive partial match).
    pub fn search_by_symbol_impl(&self, query: &str) -> Result<Vec<Asset>> {
        let mut conn = get_connection(&self.pool)?;

        let pattern = format!("%{}%", query.to_uppercase());

        let results = assets::table
            .select(AssetDB::as_select())
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(&format!(
                "UPPER(display_code) LIKE '{}'",
                pattern.replace('\'', "''")
            )))
            .or_filter(diesel::dsl::sql::<diesel::sql_types::Bool>(&format!(
                "UPPER(instrument_symbol) LIKE '{}'",
                pattern.replace('\'', "''")
            )))
            .or_filter(diesel::dsl::sql::<diesel::sql_types::Bool>(&format!(
                "UPPER(name) LIKE '{}'",
                pattern.replace('\'', "''")
            )))
            .order(assets::display_code.asc())
            .limit(50)
            .load::<AssetDB>(&mut conn)
            .map_err(StorageError::from)?;

        Ok(results.into_iter().map(Asset::from).collect())
    }
}

#[async_trait]
impl AssetRepositoryTrait for AssetRepository {
    /// Creates a new asset in the database
    async fn create(&self, new_asset: NewAsset) -> Result<Asset> {
        new_asset.validate()?;
        let asset_db: InsertableAssetDB = new_asset.into();

        self.writer
            .exec_tx(move |tx| -> Result<Asset> {
                let result_db = diesel::insert_into(assets::table)
                    .values(&asset_db)
                    .get_result::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let payload_db = result_db.clone();
                let asset: Asset = result_db.into();
                tx.insert(&payload_db)?;
                Ok(asset)
            })
            .await
    }

    async fn create_batch(&self, new_assets: Vec<NewAsset>) -> Result<Vec<Asset>> {
        if new_assets.is_empty() {
            return Ok(Vec::new());
        }
        for asset in &new_assets {
            asset.validate()?;
        }
        let assets_db: Vec<InsertableAssetDB> = new_assets.into_iter().map(|a| a.into()).collect();
        self.writer
            .exec_tx(move |tx| -> Result<Vec<Asset>> {
                let mut inserted = Vec::with_capacity(assets_db.len());
                for asset_db in &assets_db {
                    let result = diesel::insert_into(assets::table)
                        .values(asset_db)
                        .on_conflict(assets::id)
                        .do_nothing()
                        .returning(AssetDB::as_returning())
                        .get_result(tx.conn())
                        .optional()
                        .map_err(StorageError::from)?;
                    if let Some(result) = result {
                        tx.insert(&result)?;
                        inserted.push(result.into());
                    }
                }
                Ok(inserted)
            })
            .await
    }

    /// Updates an existing asset in the database
    async fn update_profile(&self, asset_id: &str, payload: UpdateAssetProfile) -> Result<Asset> {
        payload.validate()?;
        let asset_id_owned = asset_id.to_string();
        let payload_owned = payload.clone();

        self.writer
            .exec_tx(move |tx| -> Result<Asset> {
                // First, get the existing asset to preserve fields if not provided
                let existing: AssetDB = assets::table
                    .filter(assets::id.eq(&asset_id_owned))
                    .first(tx.conn())
                    .map_err(StorageError::from)?;

                // Use payload metadata if provided, otherwise preserve existing
                let metadata_json = match &payload_owned.metadata {
                    Some(new_metadata) => {
                        Some(serde_json::to_string(new_metadata).unwrap_or_default())
                    }
                    None => existing.metadata.clone(),
                };

                // Serialize kind to string if present
                let kind_str = payload_owned
                    .kind
                    .as_ref()
                    .map(|k| k.as_db_str().to_string());

                // Serialize quote_mode to string if present
                let quote_mode_str = payload_owned
                    .quote_mode
                    .as_ref()
                    .map(|qm| qm.as_db_str().to_string());

                // Serialize provider_config to JSON string if present
                let provider_config_str = payload_owned
                    .provider_config
                    .as_ref()
                    .map(|pc| serde_json::to_string(pc).unwrap_or_default());

                // Instrument fields - use payload if present, otherwise keep existing
                let instrument_type_value = payload_owned
                    .instrument_type
                    .as_ref()
                    .map(|t| Some(t.as_db_str().to_string()))
                    .unwrap_or_else(|| existing.instrument_type.clone());

                let instrument_symbol_value = if payload_owned.instrument_symbol.is_some() {
                    payload_owned.instrument_symbol.clone()
                } else {
                    existing.instrument_symbol.clone()
                };

                // `Some(None)` is an explicit clear.
                let instrument_exchange_mic_value = payload_owned
                    .instrument_exchange_mic
                    .clone()
                    .unwrap_or_else(|| existing.instrument_exchange_mic.clone());
                let quote_ccy_value = payload_owned
                    .quote_ccy
                    .clone()
                    .unwrap_or_else(|| existing.quote_ccy.clone());

                // Build the update query
                let result_db = if let Some(kind_value) = kind_str {
                    diesel::update(assets::table.filter(assets::id.eq(&asset_id_owned)))
                        .set((
                            assets::name.eq(&payload_owned.name),
                            assets::kind.eq(kind_value),
                            assets::display_code.eq(&payload_owned.display_code),
                            assets::notes.eq(&payload_owned.notes),
                            assets::metadata.eq(&metadata_json),
                            assets::quote_mode.eq(quote_mode_str
                                .clone()
                                .unwrap_or_else(|| "MARKET".to_string())),
                            assets::quote_ccy.eq(&quote_ccy_value),
                            assets::instrument_type.eq(&instrument_type_value),
                            assets::instrument_symbol.eq(&instrument_symbol_value),
                            assets::instrument_exchange_mic.eq(&instrument_exchange_mic_value),
                            assets::provider_config.eq(&provider_config_str),
                        ))
                        .get_result::<AssetDB>(tx.conn())
                        .map_err(StorageError::from)?
                } else {
                    diesel::update(assets::table.filter(assets::id.eq(&asset_id_owned)))
                        .set((
                            assets::name.eq(&payload_owned.name),
                            assets::display_code.eq(&payload_owned.display_code),
                            assets::notes.eq(&payload_owned.notes),
                            assets::metadata.eq(&metadata_json),
                            assets::quote_mode
                                .eq(quote_mode_str.unwrap_or_else(|| "MARKET".to_string())),
                            assets::quote_ccy.eq(&quote_ccy_value),
                            assets::instrument_type.eq(&instrument_type_value),
                            assets::instrument_symbol.eq(&instrument_symbol_value),
                            assets::instrument_exchange_mic.eq(&instrument_exchange_mic_value),
                            assets::provider_config.eq(&provider_config_str),
                        ))
                        .get_result::<AssetDB>(tx.conn())
                        .map_err(StorageError::from)?
                };
                let payload_db = result_db.clone();
                let asset: Asset = result_db.into();
                tx.update(&payload_db)?;
                Ok(asset)
            })
            .await
    }

    async fn update_metadata(&self, asset_id: &str, metadata: serde_json::Value) -> Result<Asset> {
        let asset_id_owned = asset_id.to_string();
        let metadata_json = serde_json::to_string(&metadata)?;

        self.writer
            .exec_tx(move |tx| -> Result<Asset> {
                let result_db = diesel::update(assets::table.filter(assets::id.eq(asset_id_owned)))
                    .set(assets::metadata.eq(metadata_json))
                    .get_result::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let payload_db = result_db.clone();
                tx.update(&payload_db)?;
                Ok(result_db.into())
            })
            .await
    }

    /// Updates the quote mode of an asset (MARKET, MANUAL)
    async fn update_quote_mode(&self, asset_id: &str, quote_mode: &str) -> Result<Asset> {
        let asset_id_owned = asset_id.to_string();
        let quote_mode_owned = quote_mode.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<Asset> {
                let result_db = diesel::update(assets::table.filter(assets::id.eq(asset_id_owned)))
                    .set(assets::quote_mode.eq(quote_mode_owned))
                    .get_result::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                let payload_db = result_db.clone();
                tx.update(&payload_db)?;
                Ok(result_db.into())
            })
            .await
    }

    /// Retrieves an asset by its ID
    fn get_by_id(&self, asset_id: &str) -> Result<Asset> {
        self.get_by_id_impl(asset_id)
    }

    /// Lists all assets in the database
    fn list(&self) -> Result<Vec<Asset>> {
        self.list_impl()
    }

    /// Lists assets by their asset IDs
    fn list_by_asset_ids(&self, asset_ids: &[String]) -> Result<Vec<Asset>> {
        self.list_by_asset_ids_impl(asset_ids)
    }

    async fn delete(&self, asset_id: &str) -> Result<()> {
        let asset_id_owned = asset_id.to_string();
        let asset_id_for_event = asset_id_owned.clone();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                // Check for activities constraint
                let activity_count: i64 = activities::table
                    .filter(activities::asset_id.eq(&asset_id_owned))
                    .count()
                    .get_result(tx.conn())
                    .map_err(StorageError::from)?;

                if activity_count > 0 {
                    return Err(Error::ConstraintViolation(
                        "Cannot delete asset: it has existing activities. Please delete all associated activities first.".to_string()
                    ));
                }

                let target_weight_count: i64 = allocation_target_asset_weights::table
                    .filter(allocation_target_asset_weights::asset_id.eq(&asset_id_owned))
                    .count()
                    .get_result(tx.conn())
                    .map_err(StorageError::from)?;

                if target_weight_count > 0 {
                    return Err(Error::ConstraintViolation(
                        "Cannot delete asset: it is used by an allocation target. Remove it from the target first.".to_string()
                    ));
                }

                // Delete all quotes for this asset (by asset_id)
                diesel::delete(quotes::table.filter(quotes::asset_id.eq(&asset_id_owned)))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                // Delete the asset
                diesel::delete(assets::table.filter(assets::id.eq(&asset_id_owned)))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                tx.delete::<AssetDB>(asset_id_for_event.clone());

                Ok(())
            })
            .await
    }

    fn search_by_symbol(&self, query: &str) -> Result<Vec<Asset>> {
        self.search_by_symbol_impl(query)
    }

    /// Find an asset by its instrument_key
    fn find_by_instrument_key(&self, instrument_key: &str) -> Result<Option<Asset>> {
        let mut conn = get_connection(&self.pool)?;

        let result = assets::table
            .select(AssetDB::as_select())
            .filter(assets::instrument_key.eq(instrument_key))
            .first::<AssetDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        Ok(result.map(Asset::from))
    }

    async fn cleanup_legacy_metadata(&self, asset_id: &str) -> Result<()> {
        let asset_id_owned = asset_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                // Get current metadata
                let existing: AssetDB = assets::table
                    .filter(assets::id.eq(&asset_id_owned))
                    .first(tx.conn())
                    .map_err(StorageError::from)?;

                // Remove $.legacy and keep every other namespace. Allow-listing
                // `identifiers` here would silently drop `option`, `bond`,
                // `contractMultiplier` and `profile` — including user-set values.
                let new_metadata: Option<String> = existing.metadata.and_then(|meta_str| {
                    let mut meta = serde_json::from_str::<serde_json::Value>(&meta_str).ok()?;
                    let obj = meta.as_object_mut()?;
                    obj.remove("legacy");
                    if obj.is_empty() {
                        return None;
                    }
                    serde_json::to_string(&meta).ok()
                });

                // Update the asset
                diesel::update(assets::table.filter(assets::id.eq(&asset_id_owned)))
                    .set(assets::metadata.eq(new_metadata))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                let updated = assets::table
                    .filter(assets::id.eq(&asset_id_owned))
                    .first::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&updated)?;

                Ok(())
            })
            .await
    }

    async fn deactivate(&self, asset_id: &str) -> Result<()> {
        let asset_id_owned = asset_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                let updated = diesel::update(assets::table.filter(assets::id.eq(&asset_id_owned)))
                    .set(assets::is_active.eq(0))
                    .get_result::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&updated)?;
                Ok(())
            })
            .await
    }

    async fn reactivate(&self, asset_id: &str) -> Result<()> {
        let asset_id_owned = asset_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                let updated = diesel::update(assets::table.filter(assets::id.eq(&asset_id_owned)))
                    .set(assets::is_active.eq(1))
                    .get_result::<AssetDB>(tx.conn())
                    .map_err(StorageError::from)?;
                tx.update(&updated)?;
                Ok(())
            })
            .await
    }

    async fn reactivate_batch(&self, asset_ids: &[String]) -> Result<()> {
        if asset_ids.is_empty() {
            return Ok(());
        }

        let asset_ids = asset_ids.to_vec();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                for chunk in chunk_for_sqlite(&asset_ids) {
                    diesel::update(assets::table.filter(assets::id.eq_any(chunk)))
                        .set(assets::is_active.eq(1))
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;

                    let updated_rows = assets::table
                        .filter(assets::id.eq_any(chunk))
                        .select(AssetDB::as_select())
                        .load::<AssetDB>(tx.conn())
                        .map_err(StorageError::from)?;
                    for updated in updated_rows {
                        tx.update(&updated)?;
                    }
                }

                Ok(())
            })
            .await
    }

    async fn copy_user_metadata(&self, source_id: &str, target_id: &str) -> Result<()> {
        let source_id_owned = source_id.to_string();
        let target_id_owned = target_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                // Get source asset
                let source: AssetDB = assets::table
                    .filter(assets::id.eq(&source_id_owned))
                    .first(tx.conn())
                    .map_err(StorageError::from)?;

                // Only copy notes (user-editable field) if source has content
                // Don't overwrite target's notes if source is empty
                if let Some(ref notes) = source.notes {
                    if !notes.trim().is_empty() {
                        let updated =
                            diesel::update(assets::table.filter(assets::id.eq(&target_id_owned)))
                                .set(assets::notes.eq(notes))
                                .get_result::<AssetDB>(tx.conn())
                                .map_err(StorageError::from)?;
                        tx.update(&updated)?;
                    }
                }

                Ok(())
            })
            .await
    }

    async fn reassign_allocation_target_weights(
        &self,
        source_id: &str,
        target_id: &str,
    ) -> Result<()> {
        let source_id_owned = source_id.to_string();
        let target_id_owned = target_id.to_string();
        self.writer
            .exec_tx(move |tx| -> Result<()> {
                let moving: Vec<AllocationTargetAssetWeightDB> =
                    allocation_target_asset_weights::table
                        .filter(allocation_target_asset_weights::asset_id.eq(&source_id_owned))
                        .load(tx.conn())
                        .map_err(StorageError::from)?;
                let now = chrono::Utc::now().to_rfc3339();

                for weight in moving {
                    let existing: Option<AllocationTargetAssetWeightDB> =
                        allocation_target_asset_weights::table
                            .filter(
                                allocation_target_asset_weights::target_id.eq(&weight.target_id),
                            )
                            .filter(allocation_target_asset_weights::asset_id.eq(&target_id_owned))
                            .first(tx.conn())
                            .optional()
                            .map_err(StorageError::from)?;

                    let updated = match existing {
                        Some(mut merged) => {
                            diesel::delete(allocation_target_asset_weights::table.find(&weight.id))
                                .execute(tx.conn())
                                .map_err(StorageError::from)?;
                            tx.delete::<AllocationTargetAssetWeightDB>(weight.id.clone());
                            // No clamp: a valid target sums to 10000, so the sum stays in range;
                            // invalid data fails the column CHECK instead of being hidden.
                            merged.target_bps += weight.target_bps;
                            merged.is_locked = merged.is_locked.max(weight.is_locked);
                            merged.is_required = merged.is_required.max(weight.is_required);
                            merged
                        }
                        None => AllocationTargetAssetWeightDB {
                            asset_id: target_id_owned.clone(),
                            ..weight
                        },
                    };
                    let updated = AllocationTargetAssetWeightDB {
                        updated_at: now.clone(),
                        ..updated
                    };
                    diesel::update(allocation_target_asset_weights::table.find(&updated.id))
                        .set(&updated)
                        .execute(tx.conn())
                        .map_err(StorageError::from)?;
                    tx.update(&updated)?;
                }
                Ok(())
            })
            .await
    }

    async fn deactivate_orphaned_investments(&self) -> Result<Vec<String>> {
        self.writer
            .exec_tx(move |tx| -> Result<Vec<String>> {
                // Find active INVESTMENT assets with no activities and no holdings history in
                // non-archived accounts. Any historical snapshot reference is enough to keep
                // the asset active because old valuations may still need its quote history.
                let orphan_ids: Vec<String> = assets::table
                    .select(assets::id)
                    .filter(assets::kind.eq("INVESTMENT"))
                    .filter(assets::is_active.eq(1))
                    .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                        r#"
                        NOT EXISTS (
                            SELECT 1
                            FROM activities activity
                            WHERE activity.asset_id = assets.id
                        )
                        AND assets.id NOT IN (
                            SELECT DISTINCT position.key
                            FROM holdings_snapshots snapshot
                            JOIN accounts account ON account.id = snapshot.account_id
                            JOIN json_each(snapshot.positions) position
                            WHERE account.is_archived = 0
                        )
                        "#,
                    ))
                    .load::<String>(tx.conn())
                    .map_err(StorageError::from)?;

                if !orphan_ids.is_empty() {
                    for chunk in chunk_for_sqlite(&orphan_ids) {
                        diesel::update(assets::table.filter(assets::id.eq_any(chunk)))
                            .set(assets::is_active.eq(0))
                            .execute(tx.conn())
                            .map_err(StorageError::from)?;

                        let updated_rows = assets::table
                            .filter(assets::id.eq_any(chunk))
                            .select(AssetDB::as_select())
                            .load::<AssetDB>(tx.conn())
                            .map_err(StorageError::from)?;
                        for updated in updated_rows {
                            tx.update(&updated)?;
                        }
                    }
                }

                Ok(orphan_ids)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        create_pool, get_connection, init, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::utils::SQLITE_MAX_PARAMS_CHUNK;
    use diesel::r2d2::ConnectionManager;
    use diesel::sql_query;
    use diesel::sql_types::Text;
    use std::sync::Arc;

    fn setup_db() -> (
        Arc<Pool<ConnectionManager<SqliteConnection>>>,
        WriteHandle,
        TestDir,
    ) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let app_data = dir.path().to_string_lossy().to_string();
        let db_path = init(&app_data).expect("init db");
        run_migrations(&db_path).expect("migrate db");
        let pool = create_pool(&db_path).expect("create pool");
        let writer = spawn_writer(pool.as_ref().clone()).expect("spawn writer");
        (pool, writer, dir)
    }

    fn insert_asset(conn: &mut SqliteConnection, asset_id: &str) {
        sql_query(
            "INSERT INTO assets (
                id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                created_at, updated_at
             ) VALUES (?, 'INVESTMENT', ?, ?, 1, 'MARKET', 'USD', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .bind::<Text, _>(asset_id)
        .bind::<Text, _>(asset_id)
        .bind::<Text, _>(asset_id)
        .execute(conn)
        .expect("insert asset");
    }

    fn insert_account(conn: &mut SqliteConnection, account_id: &str, archived: bool) {
        sql_query(format!(
            "INSERT INTO accounts (id, name, account_type, `group`, currency, is_default, is_active, \
             created_at, updated_at, platform_id, account_number, meta, provider, provider_account_id, \
             is_archived, tracking_mode) VALUES ('{}', 'Test', 'cash', NULL, 'USD', 1, 1, \
             CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, NULL, NULL, NULL, NULL, NULL, {}, 'portfolio')",
            account_id,
            if archived { 1 } else { 0 }
        ))
        .execute(conn)
        .expect("insert account");
    }

    fn insert_activity(
        conn: &mut SqliteConnection,
        activity_id: &str,
        account_id: &str,
        asset_id: &str,
    ) {
        sql_query(
            "INSERT INTO activities (
                id, account_id, asset_id, activity_type, status, activity_date,
                quantity, unit_price, amount, fee, currency,
                is_user_modified, needs_review, created_at, updated_at
             ) VALUES (?, ?, ?, 'BUY', 'POSTED', '2026-01-01T00:00:00Z',
                '1', '1', '1', '0', 'USD', 0, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind::<Text, _>(activity_id)
        .bind::<Text, _>(account_id)
        .bind::<Text, _>(asset_id)
        .execute(conn)
        .expect("insert activity");
    }

    fn insert_holdings_snapshot(
        conn: &mut SqliteConnection,
        account_id: &str,
        snapshot_date: &str,
        positions: &str,
    ) {
        insert_holdings_snapshot_with_source(
            conn,
            account_id,
            snapshot_date,
            positions,
            "CALCULATED",
        );
    }

    fn insert_holdings_snapshot_with_source(
        conn: &mut SqliteConnection,
        account_id: &str,
        snapshot_date: &str,
        positions: &str,
        source: &str,
    ) {
        let snapshot_id = format!("{}_{}", account_id, snapshot_date);
        sql_query(
            "INSERT INTO holdings_snapshots (
                id, account_id, snapshot_date, currency, positions, cash_balances, cost_basis,
                net_contribution, calculated_at, net_contribution_base,
                cash_total_account_currency, cash_total_base_currency, source
             ) VALUES (?, ?, ?, 'USD', ?, '{}', '0', '0', '2026-01-01T00:00:00Z', '0', '0', '0', ?)",
        )
        .bind::<Text, _>(snapshot_id)
        .bind::<Text, _>(account_id)
        .bind::<Text, _>(snapshot_date)
        .bind::<Text, _>(positions)
        .bind::<Text, _>(source)
        .execute(conn)
        .expect("insert holdings snapshot");
    }

    fn is_active(conn: &mut SqliteConnection, asset_id: &str) -> i32 {
        assets::table
            .filter(assets::id.eq(asset_id))
            .select(assets::is_active)
            .first(conn)
            .expect("asset active flag")
    }

    fn insert_asset_target_weight(conn: &mut SqliteConnection, asset_id: &str) {
        sql_query(
            "INSERT INTO allocation_targets (id, name, scope_type, target_type)
             VALUES ('target-1', 'Target', 'all', 'asset')",
        )
        .execute(conn)
        .expect("insert allocation target");
        sql_query(
            "INSERT INTO allocation_target_asset_weights (id, target_id, asset_id, target_bps)
             VALUES ('weight-1', 'target-1', ?, 10000)",
        )
        .bind::<Text, _>(asset_id)
        .execute(conn)
        .expect("insert allocation target asset weight");
    }

    #[tokio::test]
    async fn delete_rejects_asset_used_by_allocation_target() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_asset(&mut conn, "targeted-asset");
        insert_asset_target_weight(&mut conn, "targeted-asset");
        drop(conn);

        let err = repo.delete("targeted-asset").await.unwrap_err();

        assert!(matches!(err, Error::ConstraintViolation(_)));
        assert!(err.to_string().contains("allocation target"));
        assert!(repo.get_by_id("targeted-asset").is_ok());
    }

    #[tokio::test]
    async fn reassign_allocation_target_weights_moves_and_merges_weights() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        for asset_id in ["unknown", "resolved", "other"] {
            insert_asset(&mut conn, asset_id);
        }
        // t1 holds only the unknown asset; t2 already holds the resolved one.
        sql_query(
            "INSERT INTO allocation_targets (id, name, scope_type, target_type) VALUES
             ('t1', 'T1', 'all', 'asset'), ('t2', 'T2', 'all', 'asset')",
        )
        .execute(&mut conn)
        .expect("insert targets");
        sql_query(
            "INSERT INTO allocation_target_asset_weights
             (id, target_id, asset_id, target_bps, is_locked) VALUES
             ('t1-unknown', 't1', 'unknown', 4000, 0),
             ('t1-other', 't1', 'other', 6000, 0),
             ('t2-unknown', 't2', 'unknown', 3000, 1),
             ('t2-resolved', 't2', 'resolved', 2000, 0),
             ('t2-other', 't2', 'other', 5000, 0)",
        )
        .execute(&mut conn)
        .expect("insert weights");

        repo.reassign_allocation_target_weights("unknown", "resolved")
            .await
            .expect("reassign");

        let mut rows: Vec<(String, String, i32, i32)> = allocation_target_asset_weights::table
            .filter(allocation_target_asset_weights::asset_id.eq_any(["unknown", "resolved"]))
            .select((
                allocation_target_asset_weights::id,
                allocation_target_asset_weights::asset_id,
                allocation_target_asset_weights::target_bps,
                allocation_target_asset_weights::is_locked,
            ))
            .load(&mut conn)
            .expect("load weights");
        rows.sort();
        assert_eq!(
            rows,
            vec![
                ("t1-unknown".into(), "resolved".into(), 4000, 0),
                ("t2-resolved".into(), "resolved".into(), 5000, 1),
            ]
        );
    }

    #[tokio::test]
    async fn create_batch_returns_only_inserted_assets() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool, writer);
        let new_asset = |id: Option<&str>, symbol: &str, name: &str| NewAsset {
            id: id.map(str::to_string),
            name: Some(name.to_string()),
            instrument_symbol: Some(symbol.to_string()),
            instrument_type: Some(wealthfolio_core::assets::InstrumentType::Equity),
            quote_ccy: "USD".to_string(),
            is_active: true,
            ..Default::default()
        };
        repo.create(new_asset(Some("existing"), "TSTOLD", "User name"))
            .await
            .expect("seed existing asset");

        let inserted = repo
            .create_batch(vec![
                new_asset(Some("existing"), "TSTOLD", "Broker name"),
                new_asset(None, "TSTNEW", "New position"),
            ])
            .await
            .expect("insert batch");

        assert_eq!(inserted.len(), 1);
        assert_eq!(inserted[0].instrument_key.as_deref(), Some("EQUITY:TSTNEW"));
        let existing = repo.get_by_id("existing").expect("reload existing asset");
        assert_eq!(existing.name.as_deref(), Some("User name"));
        let persisted = repo.get_by_id(&inserted[0].id).expect("reload new asset");
        assert_eq!(persisted.instrument_key, inserted[0].instrument_key);
    }

    #[tokio::test]
    async fn metadata_update_preserves_asset_identity() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_asset(&mut conn, "custom-display");
        diesel::update(assets::table.filter(assets::id.eq("custom-display")))
            .set((
                assets::name.eq("User name"),
                assets::display_code.eq("MY-CODE"),
                assets::instrument_symbol.eq("BROKER-SYMBOL"),
            ))
            .execute(&mut conn)
            .expect("customize asset");
        drop(conn);

        let updated = repo
            .update_metadata(
                "custom-display",
                serde_json::json!({ "contractMultiplier": "50" }),
            )
            .await
            .expect("update metadata");

        assert_eq!(updated.name.as_deref(), Some("User name"));
        assert_eq!(updated.display_code.as_deref(), Some("MY-CODE"));
        assert_eq!(updated.instrument_symbol.as_deref(), Some("BROKER-SYMBOL"));
        assert_eq!(
            updated
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("contractMultiplier")),
            Some(&serde_json::json!("50"))
        );
    }

    #[tokio::test]
    async fn legacy_mic_profile_update_succeeds_when_canonical_twin_exists() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        for (id, mic) in [("legacy", "CXE"), ("canonical", "BCXE")] {
            sql_query(
                "INSERT INTO assets (
                    id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                    instrument_type, instrument_symbol, instrument_exchange_mic,
                    created_at, updated_at
                 ) VALUES (?, 'INVESTMENT', ?, 'VWRP', 1, 'MARKET', 'GBP',
                    'EQUITY', 'VWRP', ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            )
            .bind::<Text, _>(id)
            .bind::<Text, _>(id)
            .bind::<Text, _>(mic)
            .execute(&mut conn)
            .expect("insert colliding legacy/canonical pair");
        }
        drop(conn);

        let updated = repo
            .update_profile(
                "legacy",
                UpdateAssetProfile {
                    name: Some("Renamed legacy".to_string()),
                    display_code: Some("VWRP".to_string()),
                    notes: "edited".to_string(),
                    kind: None,
                    quote_mode: None,
                    quote_ccy: None,
                    instrument_type: None,
                    instrument_symbol: Some("VWRP".to_string()),
                    instrument_exchange_mic: Some(Some("CXE".to_string())),
                    provider_config: None,
                    metadata: None,
                },
            )
            .await
            .expect("preserving the guarded legacy MIC must remain editable");

        assert_eq!(updated.name.as_deref(), Some("Renamed legacy"));
        assert_eq!(updated.instrument_exchange_mic.as_deref(), Some("CXE"));
        assert_eq!(updated.instrument_key.as_deref(), Some("EQUITY:VWRP@CXE"));
    }

    #[tokio::test]
    async fn profile_update_clears_the_exchange_only_when_asked() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        sql_query(
            "INSERT INTO assets (
                id, kind, name, display_code, is_active, quote_mode, quote_ccy,
                instrument_type, instrument_symbol, instrument_exchange_mic,
                created_at, updated_at
             ) VALUES ('oaa1', 'INVESTMENT', 'Power Metals Corp.', 'OAA1', 1, 'MARKET', 'EUR',
                'EQUITY', 'OAA1', 'XSTU', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
        )
        .execute(&mut conn)
        .expect("insert asset");
        drop(conn);
        let profile = |instrument_exchange_mic| UpdateAssetProfile {
            name: Some("Power Metals Corp.".to_string()),
            display_code: Some("OAA1".to_string()),
            notes: String::new(),
            kind: None,
            quote_mode: None,
            quote_ccy: Some("USD".to_string()),
            instrument_type: None,
            instrument_symbol: Some("OAA1".to_string()),
            instrument_exchange_mic,
            provider_config: None,
            metadata: None,
        };

        let kept = repo.update_profile("oaa1", profile(None)).await.unwrap();
        assert_eq!(kept.instrument_key.as_deref(), Some("EQUITY:OAA1@XSTU"));

        let cleared = repo
            .update_profile("oaa1", profile(Some(None)))
            .await
            .unwrap();
        assert_eq!(cleared.instrument_exchange_mic, None);
        assert_eq!(cleared.instrument_key.as_deref(), Some("EQUITY:OAA1"));
    }

    async fn cleanup_legacy_metadata_for(metadata: serde_json::Value) -> Option<serde_json::Value> {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        insert_asset(&mut conn, "legacy-asset");
        diesel::update(assets::table.filter(assets::id.eq("legacy-asset")))
            .set(assets::metadata.eq(metadata.to_string()))
            .execute(&mut conn)
            .expect("seed metadata");
        drop(conn);

        repo.cleanup_legacy_metadata("legacy-asset")
            .await
            .expect("cleanup");

        repo.get_by_id("legacy-asset").expect("reload").metadata
    }

    #[tokio::test]
    async fn cleanup_legacy_metadata_keeps_every_other_namespace() {
        let metadata = cleanup_legacy_metadata_for(serde_json::json!({
            "legacy": { "sectors": "[]", "countries": "[]", "old_id": "AAPL" },
            "identifiers": { "isin": "US0378331005" },
            "option": { "multiplier": 10.0, "right": "CALL" },
            "bond": { "couponRate": 0.04375 },
            "contractMultiplier": 50.0,
            "profile": { "marketCap": 1 },
        }))
        .await
        .expect("metadata retained");

        assert!(metadata.get("legacy").is_none(), "legacy should be removed");
        assert_eq!(
            metadata.get("contractMultiplier"),
            Some(&serde_json::json!(50.0)),
            "a user-set multiplier must survive the legacy cleanup"
        );
        for key in ["identifiers", "option", "bond", "profile"] {
            assert!(metadata.get(key).is_some(), "{key} should be preserved");
        }
    }

    #[tokio::test]
    async fn cleanup_legacy_metadata_keeps_multiplier_without_identifiers() {
        let metadata = cleanup_legacy_metadata_for(serde_json::json!({
            "legacy": { "sectors": "[]" },
            "contractMultiplier": 5.0,
        }))
        .await
        .expect("metadata retained");

        assert_eq!(
            metadata.get("contractMultiplier"),
            Some(&serde_json::json!(5.0))
        );
    }

    #[tokio::test]
    async fn cleanup_legacy_metadata_nulls_column_when_only_legacy_remains() {
        let metadata = cleanup_legacy_metadata_for(serde_json::json!({
            "legacy": { "sectors": "[]", "countries": "[]" },
        }))
        .await;

        assert!(metadata.is_none(), "expected metadata column to be NULL");
    }

    #[tokio::test]
    async fn orphan_cleanup_preserves_non_archived_snapshot_history() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");

        insert_account(&mut conn, "acc-open", false);
        insert_account(&mut conn, "acc-archived", true);
        for asset_id in [
            "snapshot_only",
            "archived_only",
            "with_activity",
            "plain_orphan",
        ] {
            insert_asset(&mut conn, asset_id);
        }

        insert_holdings_snapshot(
            &mut conn,
            "acc-open",
            "2026-01-01",
            r#"{"snapshot_only":{"quantity":"0"}}"#,
        );
        insert_holdings_snapshot(
            &mut conn,
            "acc-archived",
            "2026-01-01",
            r#"{"archived_only":{"quantity":"5"}}"#,
        );
        insert_activity(&mut conn, "activity-1", "acc-open", "with_activity");
        drop(conn);

        let orphan_ids = repo
            .deactivate_orphaned_investments()
            .await
            .expect("cleanup orphans");

        assert!(!orphan_ids.contains(&"snapshot_only".to_string()));
        assert!(!orphan_ids.contains(&"with_activity".to_string()));
        assert!(orphan_ids.contains(&"archived_only".to_string()));
        assert!(orphan_ids.contains(&"plain_orphan".to_string()));

        let mut conn = get_connection(&pool).expect("conn");
        assert_eq!(is_active(&mut conn, "snapshot_only"), 1);
        assert_eq!(is_active(&mut conn, "with_activity"), 1);
        assert_eq!(is_active(&mut conn, "archived_only"), 0);
        assert_eq!(is_active(&mut conn, "plain_orphan"), 0);
    }

    #[tokio::test]
    async fn reactivate_batch_handles_more_than_one_sqlite_chunk() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        let asset_ids: Vec<String> = (0..(SQLITE_MAX_PARAMS_CHUNK * 2 + 1))
            .map(|i| format!("asset-{i}"))
            .collect();

        for asset_id in &asset_ids {
            insert_asset(&mut conn, asset_id);
            diesel::update(assets::table.filter(assets::id.eq(asset_id)))
                .set(assets::is_active.eq(0))
                .execute(&mut conn)
                .expect("deactivate asset");
        }
        drop(conn);

        repo.reactivate_batch(&asset_ids)
            .await
            .expect("reactivate assets");

        let mut conn = get_connection(&pool).expect("conn");
        for asset_id in &asset_ids {
            assert_eq!(is_active(&mut conn, asset_id), 1);
        }
    }

    #[tokio::test]
    async fn orphan_cleanup_handles_more_than_one_sqlite_chunk() {
        let (pool, writer, _dir) = setup_db();
        let repo = AssetRepository::new(pool.clone(), writer);
        let mut conn = get_connection(&pool).expect("conn");
        let asset_ids: Vec<String> = (0..(SQLITE_MAX_PARAMS_CHUNK * 2 + 1))
            .map(|i| format!("orphan-{i}"))
            .collect();

        for asset_id in &asset_ids {
            insert_asset(&mut conn, asset_id);
        }
        drop(conn);

        let orphan_ids = repo
            .deactivate_orphaned_investments()
            .await
            .expect("cleanup orphans");

        assert_eq!(orphan_ids.len(), asset_ids.len());

        let mut conn = get_connection(&pool).expect("conn");
        for asset_id in &asset_ids {
            assert_eq!(is_active(&mut conn, asset_id), 0);
        }
    }
}
