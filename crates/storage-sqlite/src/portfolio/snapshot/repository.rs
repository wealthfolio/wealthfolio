use async_trait::async_trait;
use chrono::NaiveDate;
use diesel::prelude::*;
use diesel::r2d2::{ConnectionManager, Pool};
use diesel::sql_query;
use diesel::sql_types::Text;
use diesel::sqlite::Sqlite;
use diesel::SqliteConnection;
use log::{debug, warn};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::model::{AccountStateSnapshotDB, NewSnapshotPositionRecord, SnapshotPositionRecord};
use crate::db::{get_connection, WriteHandle};
use crate::errors::StorageError;
use crate::utils::chunk_for_sqlite;
use wealthfolio_core::errors::{Error, Result};
use wealthfolio_core::portfolio::snapshot::{
    AccountStateSnapshot, Position, SnapshotMetadata, SnapshotRepositoryTrait,
};

/// Position rows per multi-row insert: 14 columns each, well under SQLite's
/// bound-parameter limit.
const POSITION_INSERT_CHUNK: usize = 1000;

pub struct SnapshotRepository {
    pool: Arc<Pool<ConnectionManager<SqliteConnection>>>,
    writer: WriteHandle,
}

impl SnapshotRepository {
    pub fn new(pool: Arc<Pool<ConnectionManager<SqliteConnection>>>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }

    fn decode_snapshots(rows: Vec<AccountStateSnapshotDB>) -> Result<Vec<AccountStateSnapshot>> {
        rows.into_iter()
            .map(|row| AccountStateSnapshot::try_from(row).map_err(Error::from))
            .collect()
    }

    // --- Implement Snapshot Storage/Retrieval Logic ---
    // Methods adapted from the intended ValuationRepository implementation

    pub async fn save_snapshots(&self, snapshots: &[AccountStateSnapshot]) -> Result<()> {
        use crate::schema::holdings_snapshots::dsl::*;

        let snapshots_to_save: Vec<AccountStateSnapshot> = snapshots.to_vec();

        if snapshots_to_save.is_empty() {
            debug!("save_snapshots called with no snapshots. Nothing to save.");
            return Ok(());
        }

        // Capture positions for the snapshot_positions dual-write. Include
        // empty maps so replacing a snapshot with no positions clears stale
        // relational rows for that snapshot.
        let positions_to_write: Vec<(String, HashMap<String, Position>)> = snapshots_to_save
            .iter()
            .map(|s| (s.id.clone(), s.positions.clone()))
            .collect();

        let db_models: Vec<AccountStateSnapshotDB> = snapshots_to_save
            .iter()
            .cloned()
            .map(AccountStateSnapshotDB::from)
            .collect();
        debug!(
            "Saving {} snapshots to DB via SnapshotRepository",
            db_models.len()
        );
        self.writer
            .exec(move |conn| {
                diesel::replace_into(holdings_snapshots)
                    .values(&db_models)
                    .execute(conn)
                    .map_err(StorageError::from)?;

                // Dual-write positions to the relational table.
                for (snap_id, pos_map) in &positions_to_write {
                    Self::write_snapshot_positions(conn, snap_id, pos_map)?;
                }

                Ok(())
            })
            .await
    }

    pub fn get_snapshots_by_account(
        &self,
        input_account_id: &str,
        start_date_opt: Option<NaiveDate>,
        end_date_opt: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;
        let mut query = holdings_snapshots
            .into_boxed()
            .filter(account_id.eq(input_account_id));
        if let Some(start) = start_date_opt {
            query = query.filter(snapshot_date.ge(start.format("%Y-%m-%d").to_string()));
        }
        if let Some(end) = end_date_opt {
            query = query.filter(snapshot_date.le(end.format("%Y-%m-%d").to_string()));
        }
        let result_db = query
            .order(snapshot_date.asc())
            .load::<AccountStateSnapshotDB>(&mut conn)
            .map_err(StorageError::from)?;
        if !result_db.is_empty() {
            debug!(
                "Loaded {} snapshots for account {} from DB via SnapshotRepository (range: {:?}..={:?})",
                result_db.len(),
                input_account_id,
                start_date_opt,
                end_date_opt
            );
        }
        Self::decode_snapshots(result_db)
    }

    pub fn get_snapshot_metadata_by_account(
        &self,
        input_account_id: &str,
        start_date_opt: Option<NaiveDate>,
        end_date_opt: Option<NaiveDate>,
    ) -> Result<Vec<SnapshotMetadata>> {
        #[derive(QueryableByName)]
        struct SnapshotMetadataRow {
            #[diesel(sql_type = Text)]
            id: String,
            #[diesel(sql_type = Text)]
            account_id: String,
            #[diesel(sql_type = Text)]
            snapshot_date: String,
            #[diesel(sql_type = Text)]
            source: String,
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            position_count: i64,
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            cash_currency_count: i64,
            #[diesel(sql_type = Text)]
            cash_total_account_currency: String,
        }

        let mut conn = get_connection(&self.pool)?;
        // Count object entries in SQLite so metadata reads do not copy the full
        // positions JSON payload for every historical snapshot into memory.
        let mut sql = String::from(
            "SELECT id, account_id, snapshot_date, source, cash_total_account_currency, \
             CASE WHEN json_valid(positions) AND json_type(positions) = 'object' \
                  THEN (SELECT COUNT(DISTINCT key) FROM json_each(positions)) ELSE 0 END AS position_count, \
             CASE WHEN json_valid(cash_balances) AND json_type(cash_balances) = 'object' \
                  THEN (SELECT COUNT(DISTINCT key) FROM json_each(cash_balances)) ELSE 0 END AS cash_currency_count \
             FROM holdings_snapshots WHERE account_id = ?",
        );
        if start_date_opt.is_some() {
            sql.push_str(" AND snapshot_date >= ?");
        }
        if end_date_opt.is_some() {
            sql.push_str(" AND snapshot_date <= ?");
        }
        sql.push_str(" ORDER BY snapshot_date ASC");

        let mut query = sql_query(sql)
            .into_boxed::<Sqlite>()
            .bind::<Text, _>(input_account_id);
        if let Some(start) = start_date_opt {
            query = query.bind::<Text, _>(start.format("%Y-%m-%d").to_string());
        }
        if let Some(end) = end_date_opt {
            query = query.bind::<Text, _>(end.format("%Y-%m-%d").to_string());
        }

        let rows: Vec<SnapshotMetadataRow> = query.load(&mut conn).map_err(StorageError::from)?;
        Ok(rows
            .into_iter()
            .map(|row| SnapshotMetadata {
                id: row.id,
                account_id: row.account_id,
                snapshot_date: row.snapshot_date,
                source: row.source,
                position_count: usize::try_from(row.position_count).unwrap_or_default(),
                cash_currency_count: usize::try_from(row.cash_currency_count).unwrap_or_default(),
                cash_total_account_currency: row.cash_total_account_currency,
            })
            .collect())
    }

    pub fn get_latest_snapshot_before_date(
        &self,
        input_account_id: &str,
        target_date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;
        let target_date_str = target_date.format("%Y-%m-%d").to_string();
        let result_db = holdings_snapshots
            .filter(account_id.eq(input_account_id))
            .filter(snapshot_date.le(&target_date_str))
            .order(snapshot_date.desc())
            .first::<AccountStateSnapshotDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        result_db
            .map(|row| AccountStateSnapshot::try_from(row).map_err(Error::from))
            .transpose()
    }

    pub fn get_latest_snapshots_before_date(
        &self,
        account_ids_vec: &[String],
        target_date: NaiveDate,
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        if account_ids_vec.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = get_connection(&self.pool)?;
        let target_date_str = target_date.format("%Y-%m-%d").to_string();

        // Seek each account's latest date via (account_id, snapshot_date) and
        // load only the winning primary keys instead of ranking full JSON rows.
        // Multi-chunk reads share one read transaction for a consistent WAL view.
        let chunk_size = crate::utils::SQLITE_MAX_PARAMS_CHUNK
            .saturating_sub(1)
            .max(1);
        let run_chunks = |conn: &mut diesel::SqliteConnection| -> std::result::Result<Vec<AccountStateSnapshotDB>, StorageError> {
            let mut rows = Vec::with_capacity(account_ids_vec.len());
            for chunk in account_ids_vec.chunks(chunk_size) {
                let values = vec!["(?)"; chunk.len()].join(", ");
                let sql = format!(
                    "WITH Requested(account_id) AS (VALUES {values}), \
                     LatestDays AS ( \
                         SELECT r.account_id, \
                                (SELECT MAX(h.snapshot_date) FROM holdings_snapshots h \
                                 WHERE h.account_id = r.account_id AND h.snapshot_date <= ?) AS latest_date \
                         FROM (SELECT DISTINCT account_id FROM Requested) r \
                     ), \
                     LatestIds AS ( \
                         SELECT ( \
                             SELECT h.id FROM holdings_snapshots h \
                             WHERE h.account_id = l.account_id AND h.snapshot_date = l.latest_date \
                             ORDER BY h.id DESC \
                             LIMIT 1 \
                         ) AS snapshot_id \
                         FROM LatestDays l \
                         WHERE l.latest_date IS NOT NULL \
                     ) \
                     SELECT \
                         h.id, h.account_id, h.snapshot_date, h.currency, h.positions, \
                         h.cash_balances, h.cost_basis, h.net_contribution, h.calculated_at, h.net_contribution_base, \
                         h.cash_total_account_currency, h.cash_total_base_currency, h.source, h.base_currency \
                     FROM LatestIds l \
                     JOIN holdings_snapshots h ON h.id = l.snapshot_id"
                );

                let mut query_builder = sql_query(sql).into_boxed::<Sqlite>();
                for acc_id_str in chunk {
                    query_builder = query_builder.bind::<Text, _>(acc_id_str);
                }
                query_builder = query_builder.bind::<Text, _>(&target_date_str);

                rows.extend(
                    query_builder
                        .load::<AccountStateSnapshotDB>(conn)
                        .map_err(StorageError::from)?,
                );
            }
            Ok(rows)
        };
        let latest_snapshots_db = if account_ids_vec.len() > chunk_size {
            conn.transaction(|tx| run_chunks(tx))?
        } else {
            run_chunks(&mut conn)?
        };

        let mut results_map = HashMap::with_capacity(latest_snapshots_db.len());
        for db_item in latest_snapshots_db {
            let account_id = db_item.account_id.clone();
            results_map.insert(
                account_id,
                AccountStateSnapshot::try_from(db_item).map_err(Error::from)?,
            );
        }

        Ok(results_map)
    }

    pub fn get_all_latest_snapshots(
        &self,
        account_ids_vec: &[String],
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        if account_ids_vec.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = get_connection(&self.pool)?;

        // Seek each account's newest date through the covering index so full
        // snapshot JSON payloads are read only for the winning rows.
        // Multi-chunk reads share one read transaction for a consistent WAL view.
        let run_chunks = |conn: &mut diesel::SqliteConnection| -> std::result::Result<Vec<AccountStateSnapshotDB>, StorageError> {
            let mut rows = Vec::with_capacity(account_ids_vec.len());
            for chunk in chunk_for_sqlite(account_ids_vec) {
                let values = vec!["(?)"; chunk.len()].join(", ");
                let sql = format!(
                    "WITH Requested(account_id) AS (VALUES {values}), \
                     LatestDays AS ( \
                         SELECT r.account_id, \
                                (SELECT MAX(h.snapshot_date) FROM holdings_snapshots h \
                                 WHERE h.account_id = r.account_id) AS latest_date \
                         FROM (SELECT DISTINCT account_id FROM Requested) r \
                     ), \
                     LatestIds AS ( \
                         SELECT ( \
                             SELECT h.id FROM holdings_snapshots h \
                             WHERE h.account_id = l.account_id AND h.snapshot_date = l.latest_date \
                             ORDER BY h.id DESC \
                             LIMIT 1 \
                         ) AS snapshot_id \
                         FROM LatestDays l \
                         WHERE l.latest_date IS NOT NULL \
                     ) \
                     SELECT \
                         h.id, h.account_id, h.snapshot_date, h.currency, h.positions, \
                         h.cash_balances, h.cost_basis, h.net_contribution, h.calculated_at, h.net_contribution_base, \
                         h.cash_total_account_currency, h.cash_total_base_currency, h.source, h.base_currency \
                     FROM LatestIds l \
                     JOIN holdings_snapshots h ON h.id = l.snapshot_id"
                );

                let mut query_builder = sql_query(sql).into_boxed::<Sqlite>();
                for acc_id_str in chunk {
                    query_builder = query_builder.bind::<Text, _>(acc_id_str);
                }

                rows.extend(
                    query_builder
                        .load::<AccountStateSnapshotDB>(conn)
                        .map_err(StorageError::from)?,
                );
            }
            Ok(rows)
        };
        let latest_snapshots_db = if account_ids_vec.len() > crate::utils::SQLITE_MAX_PARAMS_CHUNK {
            conn.transaction(|tx| run_chunks(tx))?
        } else {
            run_chunks(&mut conn)?
        };

        let mut results_map = HashMap::with_capacity(latest_snapshots_db.len());
        for db_item in latest_snapshots_db {
            let account_id = db_item.account_id.clone();
            results_map.insert(
                account_id,
                AccountStateSnapshot::try_from(db_item).map_err(Error::from)?,
            );
        }

        Ok(results_map)
    }

    /// Deletes all snapshots for the given account IDs.
    pub async fn delete_snapshots_by_account_ids(
        &self,
        account_ids_to_delete: &[String],
    ) -> Result<usize> {
        use crate::schema::holdings_snapshots::dsl::*;
        if account_ids_to_delete.is_empty() {
            return Ok(0);
        }

        // Clone the input slice
        let final_ids = account_ids_to_delete.to_vec();

        self.writer
            .exec(move |conn| {
                let deleted_count =
                    diesel::delete(holdings_snapshots.filter(account_id.eq_any(final_ids)))
                        .execute(conn)
                        .map_err(StorageError::from)?;
                Ok(deleted_count)
            })
            .await
    }

    pub async fn delete_snapshots_for_account_and_dates(
        &self,
        input_account_id: &str,
        dates_to_delete: &[NaiveDate],
    ) -> Result<()> {
        use crate::schema::holdings_snapshots::dsl::*;
        if dates_to_delete.is_empty() {
            debug!("delete_snapshots_for_account_and_dates: No dates specified for account {}. Nothing to delete.", input_account_id);
            return Ok(());
        }

        let account_id_owned = input_account_id.to_string();
        let date_strings: Vec<String> = dates_to_delete
            .iter()
            .map(|d| d.format("%Y-%m-%d").to_string())
            .collect();

        self.writer
            .exec_tx(move |tx| {
                debug!(
                    "Deleting snapshots for account {} on dates: {:?} via SnapshotRepository",
                    account_id_owned,
                    date_strings // Use the moved date_strings
                );

                // Capture existing rows before delete; writer-side outbox model policy decides emission.
                let existing_rows: Vec<AccountStateSnapshotDB> = holdings_snapshots
                    .filter(account_id.eq(&account_id_owned))
                    .filter(snapshot_date.eq_any(&date_strings))
                    .load::<AccountStateSnapshotDB>(tx.conn())
                    .map_err(StorageError::from)?;

                diesel::delete(
                    holdings_snapshots
                        .filter(account_id.eq(&account_id_owned))
                        .filter(snapshot_date.eq_any(&date_strings)),
                )
                .execute(tx.conn())
                .map_err(StorageError::from)?;

                for row in &existing_rows {
                    tx.delete_model(row);
                }

                Ok(())
            })
            .await
    }

    pub async fn delete_snapshot_for_account_by_id(
        &self,
        input_account_id: &str,
        input_snapshot_id: &str,
    ) -> Result<()> {
        use crate::schema::holdings_snapshots::dsl::*;

        let account_id_owned = input_account_id.to_string();
        let snapshot_id_owned = input_snapshot_id.to_string();
        self.writer
            .exec_tx(move |tx| {
                let existing_row = holdings_snapshots
                    .filter(account_id.eq(&account_id_owned))
                    .filter(id.eq(&snapshot_id_owned))
                    .first::<AccountStateSnapshotDB>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?
                    .ok_or(StorageError::QueryFailed(diesel::result::Error::NotFound))?;

                diesel::delete(
                    holdings_snapshots
                        .filter(account_id.eq(&account_id_owned))
                        .filter(id.eq(&snapshot_id_owned)),
                )
                .execute(tx.conn())
                .map_err(StorageError::from)?;
                tx.delete_model(&existing_row);
                Ok(())
            })
            .await
    }

    pub fn get_all_non_archived_account_snapshots(
        &self,
        start_date_opt: Option<NaiveDate>,
        end_date_opt: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        use crate::schema::accounts::dsl as accounts_dsl;
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;
        // Use is_archived=false instead of is_active=true to include closed accounts.
        let non_archived_account_ids: Vec<String> = accounts_dsl::accounts
            .filter(accounts_dsl::is_archived.eq(false))
            .select(accounts_dsl::id)
            .load::<String>(&mut conn)
            .map_err(StorageError::from)?;
        if non_archived_account_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = holdings_snapshots
            .into_boxed()
            .filter(account_id.eq_any(non_archived_account_ids));
        if let Some(start) = start_date_opt {
            query = query.filter(snapshot_date.ge(start.format("%Y-%m-%d").to_string()));
        }
        if let Some(end) = end_date_opt {
            query = query.filter(snapshot_date.le(end.format("%Y-%m-%d").to_string()));
        }
        let result_db = query
            .order(snapshot_date.asc())
            .load::<AccountStateSnapshotDB>(&mut conn)
            .map_err(StorageError::from)?;
        Self::decode_snapshots(result_db)
    }

    pub fn get_earliest_snapshot_date(&self, input_account_id: &str) -> Result<Option<NaiveDate>> {
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;

        let earliest_date_str = holdings_snapshots
            .filter(account_id.eq(input_account_id))
            .select(snapshot_date)
            .order(snapshot_date.asc())
            .first::<String>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;

        match earliest_date_str {
            Some(date_str) => NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
                .map(Some)
                .map_err(|e| {
                    Error::Unexpected(format!(
                        "Failed to parse earliest date '{}': {}",
                        date_str, e
                    ))
                }),
            None => Ok(None), // No snapshots found for this account
        }
    }

    /// Delete CALCULATED snapshots only for account in a date range.
    /// Preserves MANUAL_ENTRY, BROKER_IMPORTED, CSV_IMPORT snapshots.
    pub async fn delete_calculated_snapshots_for_account_in_range(
        &self,
        input_account_id: &str,
        start_date_val: NaiveDate,
        end_date_val: NaiveDate,
    ) -> Result<usize> {
        use crate::schema::holdings_snapshots::dsl::*;

        let account_id_owned = input_account_id.to_string();
        let start_date_str = start_date_val.format("%Y-%m-%d").to_string();
        let end_date_str = end_date_val.format("%Y-%m-%d").to_string();

        self.writer
            .exec(move |conn| {
                let deleted_count = diesel::delete(
                    holdings_snapshots
                        .filter(account_id.eq(&account_id_owned))
                        .filter(snapshot_date.ge(&start_date_str))
                        .filter(snapshot_date.le(&end_date_str))
                        .filter(source.eq(SOURCE_CALCULATED)),
                )
                .execute(conn)
                .map_err(StorageError::from)?;

                debug!(
                    "Deleted {} CALCULATED snapshots for account {} in range {} to {}",
                    deleted_count, account_id_owned, start_date_str, end_date_str
                );
                Ok(deleted_count)
            })
            .await
    }

    pub async fn overwrite_all_snapshots_for_account(
        &self,
        target_account_id: &str,
        snapshots_to_save: &[AccountStateSnapshot],
    ) -> Result<()> {
        use crate::schema::holdings_snapshots::dsl::*;
        let account_id_owned = target_account_id.to_string();

        // Capture positions for the snapshot_positions dual-write before the
        // AccountStateSnapshotDB::from conversion. Mirrors save_snapshots:
        // without this, the FK ON DELETE CASCADE wipes snapshot_positions rows
        // tied to deleted snapshots, and the replacement INSERT below never
        // repopulates them.
        let positions_to_write: Vec<(String, HashMap<String, Position>)> = snapshots_to_save
            .iter()
            .map(|s| (s.id.clone(), s.positions.clone()))
            .collect();

        let db_models: Vec<AccountStateSnapshotDB> = snapshots_to_save
            .iter()
            .cloned()
            .map(AccountStateSnapshotDB::from)
            .collect();

        self.writer
            .exec(move |conn| {
                diesel::delete(holdings_snapshots.filter(account_id.eq(&account_id_owned)))
                    .execute(conn)
                    .map_err(StorageError::from)?;

                // Save new ones (using replace_into to handle conflicts)
                if !db_models.is_empty() {
                    diesel::replace_into(holdings_snapshots)
                        .values(&db_models)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }

                // Dual-write positions to the relational table.
                for (snap_id, pos_map) in &positions_to_write {
                    Self::write_snapshot_positions(conn, snap_id, pos_map)?;
                }

                Ok(())
            })
            .await
    }

    /// Save or update a single snapshot.
    /// Uses replace_into to handle both insert and update cases.
    /// If a snapshot with the same id (account_id + date) exists, it is replaced.
    pub async fn save_or_update_snapshot_impl(
        &self,
        snapshot: &AccountStateSnapshot,
    ) -> Result<()> {
        use crate::schema::holdings_snapshots::dsl::*;

        let snap_id = snapshot.id.clone();
        let positions_to_write = snapshot.positions.clone();
        let db_model = AccountStateSnapshotDB::from(snapshot.clone());
        debug!(
            "Saving/updating snapshot for account {} on date {}",
            snapshot.account_id, snapshot.snapshot_date
        );

        self.writer
            .exec_tx(move |tx| {
                diesel::replace_into(holdings_snapshots)
                    .values(&db_model)
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                tx.insert(&db_model)?;

                // Dual-write positions to the relational table. Empty maps
                // intentionally clear any stale relational rows.
                Self::write_snapshot_positions(tx.conn(), &snap_id, &positions_to_write)?;

                Ok(())
            })
            .await
    }

    // --- snapshot_positions helpers ---
    //
    // The relational table is dual-written alongside the legacy positions JSON.
    // Reads prefer the relational table and fall back to the JSON column when
    // no rows exist for a snapshot — keeps older snapshots, synced peers on
    // prior schema versions, and rollback scenarios working.

    /// Load positions from the `snapshot_positions` table for a single
    /// snapshot, with a JSON-column fallback.
    fn get_snapshot_positions_impl(
        &self,
        snapshot_id_param: &str,
    ) -> Result<HashMap<String, Position>> {
        use crate::schema::snapshot_positions::dsl::*;

        let mut conn = get_connection(&self.pool)?;

        let rows: Vec<SnapshotPositionRecord> = snapshot_positions
            .filter(snapshot_id.eq(snapshot_id_param))
            .load(&mut conn)
            .map_err(StorageError::from)?;

        // account_id is needed to reconstruct Position.id; positions JSON is
        // the fallback when the relational table has no rows for this
        // snapshot (e.g. snapshot written before this PR landed).
        let snap_meta: Option<(String, String)> = {
            use crate::schema::holdings_snapshots::dsl as hs;
            hs::holdings_snapshots
                .select((hs::account_id, hs::positions))
                .filter(hs::id.eq(snapshot_id_param))
                .first::<(String, String)>(&mut conn)
                .optional()
                .map_err(StorageError::from)?
        };
        let (acct_id, positions_json) = snap_meta.unwrap_or_default();

        if rows.is_empty() {
            return Ok(deserialize_positions_json(&positions_json, &acct_id));
        }

        let mut map = HashMap::new();
        for row in rows {
            let pos = row.to_position(&acct_id);
            map.insert(pos.asset_id.clone(), pos);
        }
        Ok(map)
    }

    /// Batch-load positions for multiple snapshot IDs. Uses the same
    /// JSON-fallback semantics as `get_snapshot_positions_impl`.
    fn get_snapshot_positions_batch_impl(
        &self,
        snapshot_ids_param: &[String],
    ) -> Result<HashMap<String, HashMap<String, Position>>> {
        use crate::schema::snapshot_positions::dsl::*;

        if snapshot_ids_param.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = get_connection(&self.pool)?;

        let rows: Vec<SnapshotPositionRecord> = snapshot_positions
            .filter(snapshot_id.eq_any(snapshot_ids_param))
            .load(&mut conn)
            .map_err(StorageError::from)?;

        let snap_meta: HashMap<String, (String, String)> = {
            use crate::schema::holdings_snapshots::dsl as hs;
            let triples: Vec<(String, String, String)> = hs::holdings_snapshots
                .select((hs::id, hs::account_id, hs::positions))
                .filter(hs::id.eq_any(snapshot_ids_param))
                .load(&mut conn)
                .map_err(StorageError::from)?;
            triples
                .into_iter()
                .map(|(sid, acct, pj)| (sid, (acct, pj)))
                .collect()
        };

        let mut result: HashMap<String, HashMap<String, Position>> = HashMap::new();
        for row in rows {
            let acct_id = snap_meta
                .get(&row.snapshot_id)
                .map(|(a, _)| a.clone())
                .unwrap_or_default();
            let snap_id = row.snapshot_id.clone();
            let pos = row.to_position(&acct_id);
            result
                .entry(snap_id)
                .or_default()
                .insert(pos.asset_id.clone(), pos);
        }

        // Fallback for snapshots without any rows in the relational table.
        for sid in snapshot_ids_param {
            if result.contains_key(sid) {
                continue;
            }
            if let Some((acct, pj)) = snap_meta.get(sid) {
                let map = deserialize_positions_json(pj, acct);
                if !map.is_empty() {
                    result.insert(sid.clone(), map);
                }
            }
        }

        Ok(result)
    }

    /// Replace the rows in `snapshot_positions` for a given snapshot_id.
    /// Deletes existing rows first, then inserts new ones. Called inside the
    /// same transaction as the holdings_snapshots write so both representations
    /// move together.
    ///
    /// Positions whose `asset_id` no longer exists in `assets` are silently
    /// dropped with a warning. The legacy positions JSON has no FK constraint,
    /// so a snapshot can carry references to assets that have since been
    /// deleted; the relational table does enforce the FK, so attempting to
    /// insert an orphan row would abort the whole save. Drop them here so the
    /// JSON write (which still happens in AccountStateSnapshotDB) keeps the
    /// historical reference while the relational view stays clean.
    pub(crate) fn write_snapshot_positions(
        conn: &mut SqliteConnection,
        snap_id: &str,
        positions: &HashMap<String, Position>,
    ) -> std::result::Result<(), StorageError> {
        Self::write_snapshots_positions(conn, &[(snap_id, positions)])
    }

    /// [`Self::write_snapshot_positions`] for many snapshots at once: one
    /// delete and one asset check per chunk instead of per snapshot.
    pub(crate) fn write_snapshots_positions(
        conn: &mut SqliteConnection,
        snapshots: &[(&str, &HashMap<String, Position>)],
    ) -> std::result::Result<(), StorageError> {
        use crate::schema::snapshot_positions::dsl::*;

        let ids: Vec<&str> = snapshots.iter().map(|(snap_id, _)| *snap_id).collect();
        for chunk in chunk_for_sqlite(&ids) {
            diesel::delete(snapshot_positions.filter(snapshot_id.eq_any(chunk)))
                .execute(conn)
                .map_err(StorageError::from)?;
        }

        let existing_asset_ids = Self::existing_asset_ids(
            conn,
            snapshots
                .iter()
                .flat_map(|(_, positions)| positions.values().map(|p| p.asset_id.as_str())),
        )?;

        let mut records: Vec<NewSnapshotPositionRecord> = Vec::new();
        for (snap_id, positions) in snapshots {
            for pos in positions.values() {
                if !existing_asset_ids.contains(pos.asset_id.as_str()) {
                    warn!(
                        "Dropping snapshot position for missing asset {} (snapshot {})",
                        pos.asset_id, snap_id
                    );
                    continue;
                }
                records.push(NewSnapshotPositionRecord::from_position(snap_id, pos));
            }
        }

        for chunk in records.chunks(POSITION_INSERT_CHUNK) {
            diesel::insert_into(snapshot_positions)
                .values(chunk)
                .execute(conn)
                .map_err(StorageError::from)?;
        }

        Ok(())
    }

    /// Returns the subset of `candidate_ids` that exist in `assets`.
    /// Used by write paths that mirror data from the legacy positions JSON
    /// (which has no FK constraint) into FK-enforced relational tables.
    fn existing_asset_ids<'a, I>(
        conn: &mut SqliteConnection,
        candidate_ids: I,
    ) -> std::result::Result<HashSet<String>, StorageError>
    where
        I: IntoIterator<Item = &'a str>,
    {
        use crate::schema::assets::dsl as a;

        let unique: HashSet<String> = candidate_ids.into_iter().map(|s| s.to_string()).collect();
        if unique.is_empty() {
            return Ok(HashSet::new());
        }
        let needles: Vec<String> = unique.iter().cloned().collect();
        let found: Vec<String> = a::assets
            .select(a::id)
            .filter(a::id.eq_any(&needles))
            .load(conn)
            .map_err(StorageError::from)?;
        Ok(found.into_iter().collect())
    }
}

/// Deserialize the legacy `holdings_snapshots.positions` JSON column into a
/// position map. Returns empty for "{}" or unparseable input. `acct_id` is
/// stamped onto each Position so callers see a consistent account_id even
/// if older serialized payloads lacked the field.
fn deserialize_positions_json(json: &str, acct_id: &str) -> HashMap<String, Position> {
    if json.is_empty() || json == "{}" {
        return HashMap::new();
    }
    match serde_json::from_str::<HashMap<String, Position>>(json) {
        Ok(mut map) => {
            for pos in map.values_mut() {
                if pos.account_id.is_empty() {
                    pos.account_id = acct_id.to_string();
                }
            }
            map
        }
        Err(e) => {
            warn!(
                "Failed to parse positions JSON fallback (acct {}): {}",
                acct_id, e
            );
            HashMap::new()
        }
    }
}

// --- Constant for CALCULATED source ---
const SOURCE_CALCULATED: &str = "CALCULATED";

// Implement the trait methods for SnapshotRepository
#[async_trait]
impl SnapshotRepositoryTrait for SnapshotRepository {
    async fn save_snapshots(&self, snapshots: &[AccountStateSnapshot]) -> Result<()> {
        SnapshotRepository::save_snapshots(self, snapshots).await
    }

    fn get_snapshots_by_account(
        &self,
        account_id_param: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        self.get_snapshots_by_account(account_id_param, start_date, end_date)
    }

    fn get_latest_calculated_snapshot_on_or_before(
        &self,
        account_id_param: &str,
        date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;
        let rows = holdings_snapshots
            .filter(account_id.eq(account_id_param))
            .filter(source.eq("CALCULATED"))
            .filter(snapshot_date.le(date.format("%Y-%m-%d").to_string()))
            .order(snapshot_date.desc())
            .limit(1)
            .load::<AccountStateSnapshotDB>(&mut conn)
            .map_err(StorageError::from)?;
        Ok(Self::decode_snapshots(rows)?.into_iter().next())
    }

    fn get_latest_saved_snapshot_on_or_before(
        &self,
        account_id_param: &str,
        date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        use crate::schema::holdings_snapshots::dsl::*;
        let mut conn = get_connection(&self.pool)?;
        let rows = holdings_snapshots
            .filter(account_id.eq(account_id_param))
            .filter(source.ne("CALCULATED"))
            .filter(snapshot_date.le(date.format("%Y-%m-%d").to_string()))
            .order(snapshot_date.desc())
            .limit(1)
            .load::<AccountStateSnapshotDB>(&mut conn)
            .map_err(StorageError::from)?;
        Ok(Self::decode_snapshots(rows)?.into_iter().next())
    }

    fn get_snapshot_metadata_by_account(
        &self,
        account_id_param: &str,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<SnapshotMetadata>> {
        self.get_snapshot_metadata_by_account(account_id_param, start_date, end_date)
    }

    fn get_latest_snapshot_before_date(
        &self,
        account_id_param: &str,
        date: NaiveDate,
    ) -> Result<Option<AccountStateSnapshot>> {
        self.get_latest_snapshot_before_date(account_id_param, date)
    }

    fn get_latest_snapshots_before_date(
        &self,
        account_ids_param: &[String],
        date: NaiveDate,
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        self.get_latest_snapshots_before_date(account_ids_param, date)
    }

    fn get_all_latest_snapshots(
        &self,
        account_ids_param: &[String],
    ) -> Result<HashMap<String, AccountStateSnapshot>> {
        self.get_all_latest_snapshots(account_ids_param)
    }

    async fn delete_snapshots_by_account_ids(&self, account_ids_param: &[String]) -> Result<usize> {
        Ok(self
            .delete_snapshots_by_account_ids(account_ids_param)
            .await?)
    }

    async fn delete_snapshots_for_account_and_dates(
        &self,
        account_id_param: &str,
        dates_to_delete: &[NaiveDate],
    ) -> Result<()> {
        self.delete_snapshots_for_account_and_dates(account_id_param, dates_to_delete)
            .await
    }

    async fn delete_snapshot_for_account_by_id(
        &self,
        account_id_param: &str,
        snapshot_id: &str,
    ) -> Result<()> {
        self.delete_snapshot_for_account_by_id(account_id_param, snapshot_id)
            .await
    }

    fn get_all_non_archived_account_snapshots(
        &self,
        start_date: Option<NaiveDate>,
        end_date: Option<NaiveDate>,
    ) -> Result<Vec<AccountStateSnapshot>> {
        self.get_all_non_archived_account_snapshots(start_date, end_date)
    }

    fn get_earliest_snapshot_date(&self, account_id_param: &str) -> Result<Option<NaiveDate>> {
        self.get_earliest_snapshot_date(account_id_param)
    }

    async fn overwrite_all_snapshots_for_account(
        &self,
        account_id: &str,
        snapshots_to_save: &[AccountStateSnapshot],
    ) -> Result<()> {
        self.overwrite_all_snapshots_for_account(account_id, snapshots_to_save)
            .await
    }

    async fn save_or_update_snapshot(&self, snapshot: &AccountStateSnapshot) -> Result<()> {
        self.save_or_update_snapshot_impl(snapshot).await
    }

    fn get_snapshot_positions(&self, snapshot_id: &str) -> Result<HashMap<String, Position>> {
        self.get_snapshot_positions_impl(snapshot_id)
    }

    fn get_snapshot_positions_batch(
        &self,
        snapshot_ids: &[String],
    ) -> Result<HashMap<String, HashMap<String, Position>>> {
        self.get_snapshot_positions_batch_impl(snapshot_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        create_pool, get_connection, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::schema::sync_outbox;
    use chrono::NaiveDate;
    use diesel::dsl::count_star;
    use diesel::RunQueryDsl;
    use rust_decimal::Decimal;
    use std::collections::HashMap;
    use wealthfolio_core::portfolio::snapshot::SnapshotSource;

    /// Creates a test repository with an in-memory-like temp database
    /// Returns the repository, pool (for creating test accounts), and temp dir (to keep it alive)
    async fn create_test_repository() -> (
        SnapshotRepository,
        Arc<Pool<ConnectionManager<SqliteConnection>>>,
        TestDir,
    ) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");

        let temp_dir = TestDir::new();
        let db_path = temp_dir.path().join("test.db");
        let db_path_str = db_path.to_string_lossy().to_string();

        run_migrations(&db_path_str).expect("Failed to run migrations");

        // create_pool returns Arc<DbPool>
        let pool = create_pool(&db_path_str).expect("Failed to create pool");

        // spawn_writer expects DbPool (not Arc<DbPool>), so we need to clone the inner pool
        // Since pool is Arc<DbPool>, we dereference to get DbPool, then clone it
        let writer = spawn_writer((*pool).clone()).expect("Failed to spawn writer actor");

        let repo = SnapshotRepository::new(Arc::clone(&pool), writer);
        (repo, pool, temp_dir)
    }

    fn count_pending_outbox(pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>) -> i64 {
        let mut conn = get_connection(pool).expect("Failed to get connection");
        sync_outbox::table
            .select(count_star())
            .first::<i64>(&mut conn)
            .expect("Failed to count outbox rows")
    }

    /// Creates a test account in the database to satisfy foreign key constraints
    fn create_test_account(
        pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>,
        account_id: &str,
    ) {
        let mut conn = get_connection(pool).expect("Failed to get connection");
        diesel::sql_query(format!(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, created_at, updated_at) \
             VALUES ('{}', 'Test Account', 'REGULAR', 'USD', false, true, datetime('now'), datetime('now'))",
            account_id
        ))
        .execute(&mut conn)
        .expect("Failed to create test account");
    }

    fn create_test_asset(pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>, asset_id: &str) {
        let mut conn = get_connection(pool).expect("Failed to get connection");
        diesel::sql_query(format!(
            "INSERT INTO assets (id, kind, name, display_code, notes, metadata, is_active, quote_mode, quote_ccy, instrument_type, instrument_symbol, instrument_exchange_mic, provider_config, created_at, updated_at) \
             VALUES ('{}', 'INVESTMENT', 'Test Asset', 'TEST', NULL, NULL, 1, 'MANUAL', 'USD', NULL, NULL, NULL, NULL, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)",
            asset_id
        ))
        .execute(&mut conn)
        .expect("Failed to create test asset");
    }

    fn create_test_position(account_id: &str, asset_id: &str) -> Position {
        let now = chrono::Utc::now();
        Position {
            id: format!("POS-{}-{}", account_id, asset_id),
            account_id: account_id.to_string(),
            asset_id: asset_id.to_string(),
            quantity: Decimal::from(10),
            average_cost: Decimal::from(25),
            total_cost_basis: Decimal::from(250),
            currency: "USD".to_string(),
            inception_date: now,
            lots: Default::default(),
            created_at: now,
            last_updated: now,
            is_alternative: false,
            contract_multiplier: Decimal::ONE,
            cost_basis_account: None,
            cost_basis_base: None,
        }
    }

    fn count_snapshot_positions(
        pool: &Arc<Pool<ConnectionManager<SqliteConnection>>>,
        snapshot_id_value: &str,
    ) -> i64 {
        use crate::schema::snapshot_positions::dsl as sp;

        let mut conn = get_connection(pool).expect("Failed to get connection");
        sp::snapshot_positions
            .filter(sp::snapshot_id.eq(snapshot_id_value))
            .select(count_star())
            .first::<i64>(&mut conn)
            .expect("Failed to count snapshot positions")
    }

    /// Helper to create a test snapshot with specific source
    fn create_test_snapshot(
        account_id: &str,
        date: NaiveDate,
        source: SnapshotSource,
    ) -> AccountStateSnapshot {
        AccountStateSnapshot {
            id: AccountStateSnapshot::stable_id(account_id, date),
            account_id: account_id.to_string(),
            snapshot_date: date,
            currency: "USD".to_string(),
            positions: HashMap::new(),
            cash_balances: HashMap::new(),
            cost_basis: Decimal::ZERO,
            net_contribution: Decimal::ZERO,
            net_contribution_base: Decimal::ZERO,
            cash_total_account_currency: Decimal::ZERO,
            cash_total_base_currency: Decimal::ZERO,
            calculated_at: chrono::Utc::now().naive_utc(),
            base_currency: None,
            source,
        }
    }

    #[tokio::test]
    async fn latest_saved_and_calculated_snapshots_are_read_by_source() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account = "mode-switched";
        create_test_account(&pool, account);
        let day = |d| NaiveDate::from_ymd_opt(2025, 1, d).unwrap();
        repo.save_snapshots(&[
            create_test_snapshot(account, day(5), SnapshotSource::ManualEntry),
            create_test_snapshot(account, day(10), SnapshotSource::CsvImport),
            create_test_snapshot(account, day(20), SnapshotSource::Calculated),
        ])
        .await
        .unwrap();

        let saved = |date| {
            repo.get_latest_saved_snapshot_on_or_before(account, date)
                .unwrap()
                .map(|snapshot| snapshot.snapshot_date)
        };
        // A later calculated row does not hide the latest saved one.
        assert_eq!(saved(day(25)), Some(day(10)));
        assert_eq!(saved(day(9)), Some(day(5)));
        assert_eq!(saved(day(4)), None);
        assert_eq!(
            repo.get_latest_calculated_snapshot_on_or_before(account, day(25))
                .unwrap()
                .map(|snapshot| snapshot.snapshot_date),
            Some(day(20))
        );
    }

    #[tokio::test]
    async fn issue_2487_bulk_snapshot_readers_preserve_currency_provenance() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account = "bulk-provenance";
        create_test_account(&pool, account);
        let day = NaiveDate::from_ymd_opt(2025, 1, 15).unwrap();
        for base in [Some("CAD".to_string()), None] {
            let mut snapshot = create_test_snapshot(account, day, SnapshotSource::Calculated);
            snapshot.base_currency = base.clone();
            repo.save_snapshots(&[snapshot]).await.unwrap();
            let ids = [account.to_string()];
            assert_eq!(
                repo.get_latest_snapshots_before_date(&ids, day).unwrap()[account].base_currency,
                base
            );
            assert_eq!(
                repo.get_all_latest_snapshots(&ids).unwrap()[account].base_currency,
                base
            );
        }
    }

    #[tokio::test]
    async fn test_save_or_update_snapshot_clears_positions_when_empty() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-empty-update";
        let asset_id = "asset-empty-update";
        create_test_account(&pool, account_id);
        create_test_asset(&pool, asset_id);

        let mut snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 5, 1).unwrap(),
            SnapshotSource::ManualEntry,
        );
        snapshot.positions.insert(
            asset_id.to_string(),
            create_test_position(account_id, asset_id),
        );

        repo.save_or_update_snapshot(&snapshot)
            .await
            .expect("save snapshot with position");
        assert_eq!(count_snapshot_positions(&pool, &snapshot.id), 1);

        snapshot.positions.clear();
        repo.save_or_update_snapshot(&snapshot)
            .await
            .expect("save snapshot with no positions");

        assert_eq!(
            count_snapshot_positions(&pool, &snapshot.id),
            0,
            "empty snapshot updates must clear stale relational positions"
        );
    }

    #[tokio::test]
    async fn test_save_snapshots_clears_positions_when_empty() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-empty-batch";
        let asset_id = "asset-empty-batch";
        create_test_account(&pool, account_id);
        create_test_asset(&pool, asset_id);

        let mut snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 5, 2).unwrap(),
            SnapshotSource::Calculated,
        );
        snapshot.positions.insert(
            asset_id.to_string(),
            create_test_position(account_id, asset_id),
        );

        repo.save_snapshots(std::slice::from_ref(&snapshot))
            .await
            .expect("save batch snapshot with position");
        assert_eq!(count_snapshot_positions(&pool, &snapshot.id), 1);

        snapshot.positions.clear();
        repo.save_snapshots(std::slice::from_ref(&snapshot))
            .await
            .expect("save batch snapshot with no positions");

        assert_eq!(
            count_snapshot_positions(&pool, &snapshot.id),
            0,
            "empty batch snapshot writes must clear stale relational positions"
        );
    }

    #[tokio::test]
    async fn malformed_date_row_can_be_listed_and_deleted_by_id() {
        use crate::schema::holdings_snapshots::dsl as hs;

        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-malformed-date";
        create_test_account(&pool, account_id);
        let snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 5, 3).unwrap(),
            SnapshotSource::CsvImport,
        );
        repo.save_snapshots(std::slice::from_ref(&snapshot))
            .await
            .expect("save snapshot");

        let mut conn = get_connection(&pool).expect("get connection");
        diesel::update(hs::holdings_snapshots.filter(hs::id.eq(&snapshot.id)))
            .set(hs::snapshot_date.eq("not-a-date"))
            .execute(&mut conn)
            .expect("corrupt stored date for remediation test");

        assert!(repo
            .get_snapshots_by_account(account_id, None, None)
            .is_err());
        let metadata = repo
            .get_snapshot_metadata_by_account(account_id, None, None)
            .expect("raw metadata must remain readable");
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[0].id, snapshot.id);
        assert_eq!(metadata[0].snapshot_date, "not-a-date");

        repo.delete_snapshot_for_account_by_id(account_id, &snapshot.id)
            .await
            .expect("malformed row must be deletable by ID");
        assert!(repo
            .get_snapshot_metadata_by_account(account_id, None, None)
            .expect("list after delete")
            .is_empty());
    }

    #[tokio::test]
    async fn test_overwrite_all_deletes_existing_snapshots() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-1";
        create_test_account(&pool, account_id);

        // Create initial snapshots with different sources
        let calculated_snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            SnapshotSource::Calculated,
        );
        let manual_snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 2).unwrap(),
            SnapshotSource::ManualEntry,
        );
        let broker_snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 3).unwrap(),
            SnapshotSource::BrokerImported,
        );

        // Save all initial snapshots
        repo.save_snapshots(&[
            calculated_snapshot.clone(),
            manual_snapshot.clone(),
            broker_snapshot.clone(),
        ])
        .await
        .expect("Failed to save initial snapshots");

        // Verify all 3 are saved
        let all_snapshots = repo
            .get_snapshots_by_account(account_id, None, None)
            .expect("Failed to get snapshots");
        assert_eq!(all_snapshots.len(), 3, "Should have 3 initial snapshots");

        // Create new calculated snapshot
        let new_calculated_snapshot = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 4).unwrap(),
            SnapshotSource::Calculated,
        );

        repo.overwrite_all_snapshots_for_account(
            account_id,
            std::slice::from_ref(&new_calculated_snapshot),
        )
        .await
        .expect("Failed to overwrite snapshots");

        let final_snapshots = repo
            .get_snapshots_by_account(account_id, None, None)
            .expect("Failed to get final snapshots");
        assert_eq!(
            final_snapshots.len(),
            1,
            "Full overwrite should remove stale manual/broker snapshots"
        );

        assert_eq!(final_snapshots[0].source, SnapshotSource::Calculated);
        assert_eq!(
            final_snapshots[0].snapshot_date,
            new_calculated_snapshot.snapshot_date
        );
    }

    #[tokio::test]
    async fn test_delete_snapshots_by_account_ids_deletes_all_sources() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-delete-all";
        let other_account_id = "test-account-delete-other";
        create_test_account(&pool, account_id);
        create_test_account(&pool, other_account_id);

        let calculated = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            SnapshotSource::Calculated,
        );
        let broker = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 2).unwrap(),
            SnapshotSource::BrokerImported,
        );
        let csv = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 3).unwrap(),
            SnapshotSource::CsvImport,
        );
        let other = create_test_snapshot(
            other_account_id,
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            SnapshotSource::BrokerImported,
        );

        repo.save_snapshots(&[calculated, broker, csv, other])
            .await
            .expect("Failed to save snapshots");

        let deleted = repo
            .delete_snapshots_by_account_ids(&[account_id.to_string()])
            .await
            .expect("Failed to delete snapshots");
        assert_eq!(deleted, 3);

        let remaining_for_account = repo
            .get_snapshots_by_account(account_id, None, None)
            .expect("Failed to get deleted account snapshots");
        assert!(remaining_for_account.is_empty());

        let remaining_for_other = repo
            .get_snapshots_by_account(other_account_id, None, None)
            .expect("Failed to get other account snapshots");
        assert_eq!(remaining_for_other.len(), 1);
    }

    #[tokio::test]
    async fn test_full_rebuild_removes_broker_snapshots() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-4";
        create_test_account(&pool, account_id);

        // Simulate broker-imported holdings
        let broker1 = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
            SnapshotSource::BrokerImported,
        );
        let broker2 = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 2).unwrap(),
            SnapshotSource::BrokerImported,
        );
        // Old calculated that should be replaced
        let old_calculated = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 3).unwrap(),
            SnapshotSource::Calculated,
        );

        repo.save_snapshots(&[broker1.clone(), broker2.clone(), old_calculated])
            .await
            .expect("Failed to save initial");

        // Rebuild with new calculated snapshots
        let new_calculated = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 3).unwrap(),
            SnapshotSource::Calculated,
        );

        repo.overwrite_all_snapshots_for_account(account_id, std::slice::from_ref(&new_calculated))
            .await
            .expect("Failed to rebuild");

        let final_snapshots = repo
            .get_snapshots_by_account(account_id, None, None)
            .expect("Failed to get final");

        assert_eq!(final_snapshots.len(), 1);
        let broker_count = final_snapshots
            .iter()
            .filter(|s| s.source == SnapshotSource::BrokerImported)
            .count();
        assert_eq!(broker_count, 0, "Broker snapshots should be removed");
        assert_eq!(final_snapshots[0].source, SnapshotSource::Calculated);
    }

    #[tokio::test]
    async fn test_delete_calculated_snapshots_in_range() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-5";
        create_test_account(&pool, account_id);

        // Create mix of snapshots
        let calc1 = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 10).unwrap(),
            SnapshotSource::Calculated,
        );
        let manual = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 15).unwrap(),
            SnapshotSource::ManualEntry,
        );
        let calc2 = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 1, 20).unwrap(),
            SnapshotSource::Calculated,
        );

        repo.save_snapshots(&[calc1, manual.clone(), calc2])
            .await
            .expect("Failed to save");

        // Delete calculated in range
        let deleted = repo
            .delete_calculated_snapshots_for_account_in_range(
                account_id,
                NaiveDate::from_ymd_opt(2024, 1, 1).unwrap(),
                NaiveDate::from_ymd_opt(2024, 1, 31).unwrap(),
            )
            .await
            .expect("Failed to delete");

        assert_eq!(deleted, 2, "Should delete 2 calculated snapshots");

        // Verify only manual remains
        let remaining = repo
            .get_snapshots_by_account(account_id, None, None)
            .expect("Failed to get");

        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].source, SnapshotSource::ManualEntry);
    }

    #[tokio::test]
    async fn test_outbox_emits_only_for_user_managed_snapshot_sources() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        let account_id = "test-account-outbox-1";
        create_test_account(&pool, account_id);

        let manual = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 4, 1).unwrap(),
            SnapshotSource::ManualEntry,
        );
        let broker = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 4, 2).unwrap(),
            SnapshotSource::BrokerImported,
        );
        let csv = create_test_snapshot(
            account_id,
            NaiveDate::from_ymd_opt(2024, 4, 3).unwrap(),
            SnapshotSource::CsvImport,
        );
        repo.save_or_update_snapshot(&manual)
            .await
            .expect("save manual snapshot");
        repo.save_or_update_snapshot(&broker)
            .await
            .expect("save broker snapshot");
        repo.save_or_update_snapshot(&csv)
            .await
            .expect("save csv snapshot");
        assert_eq!(
            count_pending_outbox(&pool),
            2,
            "Only manual/csv snapshots should be enqueued"
        );
    }

    #[tokio::test]
    async fn latest_snapshot_seeks_handle_duplicates_missing_and_cutoffs() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        create_test_account(&pool, "acc-1");
        create_test_account(&pool, "acc-2");

        let d1 = NaiveDate::from_ymd_opt(2024, 1, 10).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2024, 2, 10).unwrap();
        let d3 = NaiveDate::from_ymd_opt(2024, 3, 10).unwrap();

        repo.save_snapshots(&[
            create_test_snapshot("acc-1", d1, SnapshotSource::Calculated),
            create_test_snapshot("acc-1", d3, SnapshotSource::Calculated),
            create_test_snapshot("acc-2", d2, SnapshotSource::Calculated),
        ])
        .await
        .expect("save snapshots");

        let requested = vec![
            "acc-1".to_string(),
            "acc-1".to_string(),
            "acc-2".to_string(),
            "missing".to_string(),
        ];
        let all_latest = repo
            .get_all_latest_snapshots(&requested)
            .expect("get all latest");
        assert_eq!(all_latest.len(), 2);
        assert_eq!(all_latest["acc-1"].snapshot_date, d3);
        assert_eq!(all_latest["acc-2"].snapshot_date, d2);

        let before_d2 = repo
            .get_latest_snapshots_before_date(&requested, d2)
            .expect("get latest before date");
        assert_eq!(before_d2.len(), 2);
        assert_eq!(before_d2["acc-1"].snapshot_date, d1);
        assert_eq!(before_d2["acc-2"].snapshot_date, d2);
    }

    #[tokio::test]
    async fn snapshot_metadata_counts_distinct_json_keys() {
        let (repo, pool, _temp_dir) = create_test_repository().await;
        create_test_account(&pool, "acc-dup");

        let d1 = NaiveDate::from_ymd_opt(2024, 5, 1).unwrap();
        let snap = create_test_snapshot("acc-dup", d1, SnapshotSource::Calculated);
        repo.save_snapshots(&[snap]).await.expect("save snapshot");

        let mut conn = pool.get().expect("db conn");
        diesel::sql_query(
            "UPDATE holdings_snapshots \
             SET positions = '{\"AAPL\":{},\"AAPL\":{},\"MSFT\":{}}', \
                 cash_balances = '{\"USD\":\"1\",\"USD\":\"2\"}' \
             WHERE account_id = 'acc-dup'",
        )
        .execute(&mut conn)
        .expect("update snapshot with duplicate keys");

        let metadata = repo
            .get_snapshot_metadata_by_account("acc-dup", None, None)
            .expect("get snapshot metadata");
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[0].position_count, 2);
        assert_eq!(metadata[0].cash_currency_count, 1);
    }
}
