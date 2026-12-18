//! Kernel projection persistence: the markers triggers record (see the
//! `projection_state` migration), windowed row writes, and the end-of-run
//! commit of lot books, activity issues and consumed markers.

mod holdings;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::NaiveDate;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Nullable, Text};
use diesel::sqlite::SqliteConnection;
use wealthfolio_core::errors::Result;
use wealthfolio_core::portfolio::projection::{
    ActivityIssue, MarkerScope, ProjectionMarker, ProjectionStoreTrait, RunCompletion, WindowRows,
    GENESIS,
};
use wealthfolio_core::portfolio::snapshot::Position;

use crate::db::{get_connection, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::lots::{existing_activity_ids, filter_and_normalize_lots, LotDisposalDB, LotRecordDB};
use crate::portfolio::snapshot::{AccountStateSnapshotDB, SnapshotRepository};
use crate::portfolio::valuation::DailyAccountValuationDB;
use crate::utils::chunk_for_sqlite;

pub struct ProjectionStore {
    pool: Arc<DbPool>,
    writer: WriteHandle,
}

impl ProjectionStore {
    pub fn new(pool: Arc<DbPool>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }
}

const SOURCE_CALCULATED: &str = "CALCULATED";

/// Lowers a marker's dirty day and bumps its version, as the triggers do.
const INVALIDATE: &str = "INSERT INTO projection_state (scope, dirty_from, version) VALUES (?, ?, 1) \
     ON CONFLICT (scope) DO UPDATE SET \
     dirty_from = min(coalesce(projection_state.dirty_from, excluded.dirty_from), excluded.dirty_from), \
     version = projection_state.version + 1";

#[derive(QueryableByName)]
struct MarkerRow {
    #[diesel(sql_type = Text)]
    scope: String,
    #[diesel(sql_type = Nullable<Text>)]
    dirty_from: Option<String>,
    #[diesel(sql_type = BigInt)]
    version: i64,
}

#[derive(QueryableByName)]
struct LastValuedRow {
    #[diesel(sql_type = Text)]
    account_id: String,
    #[diesel(sql_type = Text)]
    day: String,
}

fn parse_day(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok()
}

/// Disposal rows must reference a stored lot and a stored activity
/// (`lot_disposals` foreign keys). A row that cannot is dropped with a
/// warning rather than rolling back the whole account.
fn referentially_valid_disposals(
    conn: &mut SqliteConnection,
    disposals: Vec<LotDisposalDB>,
    account: &str,
) -> Result<Vec<LotDisposalDB>> {
    use crate::schema::lots::dsl as l;
    let lot_ids: HashSet<String> = l::lots
        .filter(l::account_id.eq(account))
        .select(l::id)
        .load::<String>(conn)
        .map_err(StorageError::from)?
        .into_iter()
        .collect();
    let activity_ids = existing_activity_ids(
        conn,
        disposals.iter().map(|d| d.disposal_activity_id.as_str()),
    )?;
    Ok(disposals
        .into_iter()
        .filter(|d| {
            let valid =
                lot_ids.contains(&d.lot_id) && activity_ids.contains(&d.disposal_activity_id);
            if !valid {
                log::warn!(
                    "Dropping lot disposal {} for account {}: lot {} or activity {} is not stored",
                    d.id,
                    account,
                    d.lot_id,
                    d.disposal_activity_id
                );
            }
            valid
        })
        .collect())
}

struct PreparedWindow {
    account: String,
    start: String,
    end: Option<String>,
    snapshots: Option<Vec<AccountStateSnapshotDB>>,
    positions: Vec<(String, HashMap<String, Position>)>,
    valuations: Vec<DailyAccountValuationDB>,
}

fn write_window_rows(conn: &mut SqliteConnection, window: PreparedWindow) -> Result<()> {
    let PreparedWindow {
        account,
        start,
        end,
        snapshots,
        positions,
        valuations,
    } = window;
    if let Some(snapshots) = snapshots {
        use crate::schema::holdings_snapshots::dsl as hs;
        // Only calculated rows are the projection's; manual and imported
        // snapshots are the user's (REG-0913).
        let target = hs::holdings_snapshots
            .filter(hs::account_id.eq(&account))
            .filter(hs::source.eq(SOURCE_CALCULATED))
            .filter(hs::snapshot_date.ge(&start));
        match &end {
            Some(end) => diesel::delete(target.filter(hs::snapshot_date.le(end)))
                .execute(conn)
                .map_err(StorageError::from)?,
            None => diesel::delete(target)
                .execute(conn)
                .map_err(StorageError::from)?,
        };
        for chunk in snapshots.chunks(1000) {
            diesel::replace_into(hs::holdings_snapshots)
                .values(chunk)
                .execute(conn)
                .map_err(StorageError::from)?;
        }
        let positions: Vec<(&str, &HashMap<String, Position>)> = positions
            .iter()
            .map(|(snapshot_id, positions)| (snapshot_id.as_str(), positions))
            .collect();
        SnapshotRepository::write_snapshots_positions(conn, &positions)?;
    }
    use crate::schema::daily_account_valuation::dsl as v;
    let target = v::daily_account_valuation
        .filter(v::account_id.eq(&account))
        .filter(v::valuation_date.ge(&start));
    match &end {
        Some(end) => diesel::delete(target.filter(v::valuation_date.le(end)))
            .execute(conn)
            .map_err(StorageError::from)?,
        None => diesel::delete(target)
            .execute(conn)
            .map_err(StorageError::from)?,
    };
    for chunk in valuations.chunks(1000) {
        diesel::replace_into(v::daily_account_valuation)
            .values(chunk)
            .execute(conn)
            .map_err(StorageError::from)?;
    }
    Ok(())
}

fn load_markers(conn: &mut SqliteConnection) -> Result<Vec<ProjectionMarker>> {
    let rows: Vec<MarkerRow> = diesel::sql_query(
        "SELECT scope, dirty_from, version FROM projection_state WHERE dirty_from IS NOT NULL",
    )
    .load(conn)
    .map_err(StorageError::from)?;
    Ok(rows
        .into_iter()
        .map(|row| ProjectionMarker {
            scope: MarkerScope::parse(&row.scope),
            // A day the triggers could not date means "everything".
            dirty_from: row
                .dirty_from
                .as_deref()
                .and_then(parse_day)
                .unwrap_or(GENESIS),
            version: row.version,
        })
        .collect())
}

fn load_last_valued(conn: &mut SqliteConnection) -> Result<HashMap<String, NaiveDate>> {
    let rows: Vec<LastValuedRow> = diesel::sql_query(
        "SELECT account_id, MAX(valuation_date) AS day FROM daily_account_valuation \
             GROUP BY account_id",
    )
    .load(conn)
    .map_err(StorageError::from)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.account_id, parse_day(&row.day)?)))
        .collect())
}

#[async_trait]
impl ProjectionStoreTrait for ProjectionStore {
    fn holdings_read(
        &self,
        accounts: &[String],
        day: NaiveDate,
        detail_asset: Option<&str>,
    ) -> Result<wealthfolio_core::portfolio::holdings::HoldingsRead> {
        let mut conn = get_connection(&self.pool)?;
        holdings::read(&mut conn, accounts, day, detail_asset)
    }

    async fn ensure_calculation_markers(
        &self,
        accounts: &[(String, NaiveDate)],
    ) -> Result<Vec<ProjectionMarker>> {
        let accounts = accounts.to_vec();
        self.writer
            .exec(move |conn: &mut SqliteConnection| {
                let mut added = Vec::new();
                for (account, from) in accounts {
                    let existing: Option<MarkerRow> = diesel::sql_query(
                        "SELECT scope, dirty_from, version FROM projection_state WHERE scope = ?",
                    )
                    .bind::<Text, _>(&account)
                    .get_result(conn)
                    .optional()
                    .map_err(StorageError::from)?;
                    if existing
                        .as_ref()
                        .is_some_and(|row| row.dirty_from.is_some())
                    {
                        diesel::sql_query(
                            "UPDATE projection_state SET failed_version = NULL WHERE scope = ?",
                        )
                        .bind::<Text, _>(&account)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                        continue;
                    }
                    diesel::sql_query(INVALIDATE)
                        .bind::<Text, _>(&account)
                        .bind::<Text, _>(from.to_string())
                        .execute(conn)
                        .map_err(StorageError::from)?;
                    let row: MarkerRow = diesel::sql_query(
                        "SELECT scope, dirty_from, version FROM projection_state WHERE scope = ?",
                    )
                    .bind::<Text, _>(&account)
                    .get_result(conn)
                    .map_err(StorageError::from)?;
                    added.push(ProjectionMarker {
                        scope: MarkerScope::Account(account),
                        dirty_from: from,
                        version: row.version,
                    });
                }
                Ok(added)
            })
            .await
    }

    async fn record_failed_calculations(&self, attempted: &[ProjectionMarker]) -> Result<()> {
        let attempted = attempted.to_vec();
        self.writer.exec(move |conn: &mut SqliteConnection| {
            for marker in attempted {
                diesel::sql_query("UPDATE projection_state SET failed_version = version WHERE scope = ? AND version = ? AND dirty_from IS NOT NULL")
                    .bind::<Text, _>(marker.scope.key()).bind::<BigInt, _>(marker.version)
                    .execute(conn).map_err(StorageError::from)?;
            }
            Ok(())
        }).await
    }

    fn pending_markers(&self) -> Result<Vec<ProjectionMarker>> {
        let mut conn = get_connection(&self.pool)?;
        load_markers(&mut conn)
    }

    fn last_valued_days(&self) -> Result<HashMap<String, NaiveDate>> {
        let mut conn = get_connection(&self.pool)?;
        load_last_valued(&mut conn)
    }

    fn activity_issues(&self, account_ids: &[String]) -> Result<Vec<ActivityIssue>> {
        use crate::schema::projection_state::dsl as ps;
        if account_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut conn = get_connection(&self.pool)?;
        let rows: Vec<String> = ps::projection_state
            .filter(ps::scope.eq_any(account_ids))
            .select(ps::activity_issues)
            .load(&mut conn)
            .map_err(StorageError::from)?;
        Ok(rows
            .iter()
            .flat_map(|row| serde_json::from_str::<Vec<ActivityIssue>>(row).unwrap_or_default())
            .collect())
    }

    async fn write_window(&self, rows: Vec<WindowRows>) -> Result<()> {
        let prepared: Vec<PreparedWindow> = rows
            .into_iter()
            .map(|rows| PreparedWindow {
                account: rows.account_id,
                start: rows.start.to_string(),
                end: rows.end.map(|d| d.to_string()),
                positions: rows
                    .snapshots
                    .as_ref()
                    .map(|snapshots| {
                        snapshots
                            .iter()
                            .map(|s| (s.id.clone(), s.positions.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
                snapshots: rows.snapshots.map(|snapshots| {
                    snapshots
                        .into_iter()
                        .map(AccountStateSnapshotDB::from)
                        .collect()
                }),
                valuations: rows
                    .valuations
                    .into_iter()
                    .map(DailyAccountValuationDB::from)
                    .collect(),
            })
            .collect();
        self.writer
            .exec(move |conn: &mut SqliteConnection| {
                for window in prepared {
                    write_window_rows(conn, window)?;
                }
                Ok(())
            })
            .await
    }

    async fn complete_run(&self, completion: RunCompletion) -> Result<()> {
        let books: Vec<(String, String, Vec<LotRecordDB>, Vec<LotDisposalDB>)> = completion
            .lot_books
            .iter()
            .map(|book| {
                (
                    book.account_id.clone(),
                    book.since.to_string(),
                    book.lots.iter().map(LotRecordDB::from).collect(),
                    book.disposals.iter().map(LotDisposalDB::from).collect(),
                )
            })
            .collect();
        let activity_issues: Vec<(String, String)> = completion
            .activity_issues
            .iter()
            .map(|(account, issues)| {
                (
                    account.clone(),
                    serde_json::to_string(issues).unwrap_or_else(|_| "[]".to_string()),
                )
            })
            .collect();
        let consumed = completion.consumed;
        self.writer
            .exec(move |conn: &mut SqliteConnection| {
                use crate::schema::lot_disposals::dsl as d;
                // A sale moved to another account keeps its row's id: clear
                // every book's rows before any book writes its own.
                for (account, since, _, _) in &books {
                    diesel::delete(
                        d::lot_disposals
                            .filter(d::account_id.eq(account))
                            .filter(d::disposal_date.ge(since)),
                    )
                    .execute(conn)
                    .map_err(StorageError::from)?;
                }
                for (account, since, lots, disposals) in books {
                    {
                        use crate::schema::lots::dsl as l;
                        // Lots closed before `since` are history the run did
                        // not touch; open lots are re-emitted whole. The book's
                        // lots are updated in place: deleting one would
                        // cascade away its disposals, including the ones dated
                        // before `since` that the run does not re-emit.
                        let normalized = filter_and_normalize_lots(conn, lots, &account)?;
                        let kept: HashSet<&str> = normalized.iter().map(|lot| lot.id()).collect();
                        // Reuse the stored rows for both obsolete-ID selection and
                        // leaving unchanged lots as stored. Chunking NOT IN instead
                        // would delete lots retained by other chunks.
                        let stored: HashMap<String, LotRecordDB> = l::lots
                            .filter(l::account_id.eq(&account))
                            .filter(l::is_closed.eq(0).or(l::close_date.ge(since.clone())))
                            .select(LotRecordDB::as_select())
                            .load::<LotRecordDB>(conn)
                            .map_err(StorageError::from)?
                            .into_iter()
                            .map(|lot| (lot.id().to_string(), lot))
                            .collect();
                        let obsolete: Vec<&str> = stored
                            .keys()
                            .map(String::as_str)
                            .filter(|id| !kept.contains(id))
                            .collect();
                        for chunk in chunk_for_sqlite(&obsolete) {
                            diesel::delete(
                                l::lots
                                    .filter(l::account_id.eq(&account))
                                    .filter(l::id.eq_any(chunk)),
                            )
                            .execute(conn)
                            .map_err(StorageError::from)?;
                        }
                        for lot in &normalized {
                            if stored.get(lot.id()).is_some_and(|row| row.same_lot(lot)) {
                                continue;
                            }
                            diesel::insert_into(l::lots)
                                .values(lot)
                                .on_conflict(l::id)
                                .do_update()
                                .set(lot)
                                .execute(conn)
                                .map_err(StorageError::from)?;
                        }
                    }
                    let disposals = referentially_valid_disposals(conn, disposals, &account)?;
                    if !disposals.is_empty() {
                        diesel::insert_into(d::lot_disposals)
                            .values(&disposals)
                            .execute(conn)
                            .map_err(StorageError::from)?;
                    }
                }
                for (account, issues) in activity_issues {
                    diesel::sql_query(
                        "INSERT INTO projection_state (scope, dirty_from, version, activity_issues) \
                         VALUES (?, NULL, 0, ?) \
                         ON CONFLICT (scope) DO UPDATE SET activity_issues = excluded.activity_issues",
                    )
                    .bind::<Text, _>(&account)
                    .bind::<Text, _>(&issues)
                    .execute(conn)
                    .map_err(StorageError::from)?;
                }
                for marker in consumed {
                    // A write since the run read the marker bumped its version:
                    // that change is not in the run, so the marker stays.
                    let statement = match marker.scope {
                        MarkerScope::Account(_) => {
                            "UPDATE projection_state SET dirty_from = NULL, failed_version = NULL \
                             WHERE scope = ? AND version = ?"
                        }
                        _ => "DELETE FROM projection_state WHERE scope = ? AND version = ?",
                    };
                    diesel::sql_query(statement)
                        .bind::<Text, _>(marker.scope.key())
                        .bind::<BigInt, _>(marker.version)
                        .execute(conn)
                        .map_err(StorageError::from)?;
                }
                Ok(())
            })
            .await
    }

    async fn invalidate(&self, scope: MarkerScope, from: NaiveDate) -> Result<()> {
        let key = scope.key();
        let day = from.to_string();
        self.writer
            .exec(move |conn: &mut SqliteConnection| {
                diesel::sql_query(INVALIDATE)
                    .bind::<Text, _>(&key)
                    .bind::<Text, _>(&day)
                    .execute(conn)
                    .map_err(StorageError::from)?;
                Ok(())
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use chrono::{NaiveDate, Utc};
    use rust_decimal::Decimal;
    use wealthfolio_core::lots::{LotDisposal, LotRecord, LotRepositoryTrait};
    use wealthfolio_core::portfolio::economic_events::BasisStatus;
    use wealthfolio_core::portfolio::projection::{ActivityIssueKind, LotBook};
    use wealthfolio_core::portfolio::snapshot::{AccountStateSnapshot, Position, SnapshotSource};
    use wealthfolio_core::portfolio::valuation::{
        DailyAccountValuation, ExternalFlowSource, ValuationRepositoryTrait, ValuationStatus,
    };

    use super::*;
    use crate::db::{
        create_pool, get_connection, run_migrations, write_actor::spawn_writer, TestDir,
    };
    use crate::lots::LotsRepository;
    use crate::portfolio::valuation::ValuationRepository;
    struct Db {
        pool: Arc<DbPool>,
        writer: WriteHandle,
        _dir: TestDir,
    }

    fn setup() -> Db {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = dir.path().join("test.db").to_string_lossy().to_string();
        run_migrations(&db_path).unwrap();
        let pool = create_pool(&db_path).unwrap();
        let writer = spawn_writer((*pool).clone()).unwrap();
        let mut conn = get_connection(&pool).unwrap();
        diesel::sql_query(
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc1', 'Test', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0)",
        )
        .execute(&mut conn)
        .unwrap();
        diesel::sql_query(
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('AAPL', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .unwrap();
        // The fixture's account and asset predate the projection, as rows do
        // when the migration runs: only its first-run marker stands for them.
        diesel::sql_query("DELETE FROM projection_state WHERE scope <> '@all'")
            .execute(&mut conn)
            .unwrap();
        // Disposals reference the disposing activity row.
        diesel::sql_query(
            "INSERT INTO activities (id, account_id, activity_type, status, activity_date, currency, \
             is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('sell-1', 'acc1', 'SELL', 'POSTED', '2025-01-05T00:00:00Z', 'USD', 0, 0, \
             datetime('now'), datetime('now'))",
        )
        .execute(&mut conn)
        .unwrap();
        Db {
            pool,
            writer,
            _dir: dir,
        }
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2025, 1, day).unwrap()
    }

    fn snapshot(day: u32, quantity: &str) -> AccountStateSnapshot {
        let mut positions = HashMap::new();
        positions.insert(
            "AAPL".to_string(),
            Position {
                id: "acc1-AAPL".to_string(),
                account_id: "acc1".to_string(),
                asset_id: "AAPL".to_string(),
                quantity: quantity.parse().unwrap(),
                average_cost: Decimal::from(100),
                total_cost_basis: Decimal::from(100) * quantity.parse::<Decimal>().unwrap(),
                currency: "USD".to_string(),
                ..Position::default()
            },
        );
        AccountStateSnapshot {
            id: AccountStateSnapshot::calculated_id("acc1", date(day)),
            account_id: "acc1".to_string(),
            snapshot_date: date(day),
            currency: "USD".to_string(),
            positions,
            cash_balances: HashMap::from([("USD".to_string(), Decimal::from(500))]),
            cost_basis: Decimal::from(1000),
            net_contribution: Decimal::from(1500),
            net_contribution_base: Decimal::from(1500),
            cash_total_account_currency: Decimal::from(500),
            cash_total_base_currency: Decimal::from(500),
            base_currency: Some("USD".into()),
            calculated_at: Utc::now().naive_utc(),
            source: SnapshotSource::Calculated,
        }
    }

    fn lot(id: &str) -> LotRecord {
        LotRecord {
            id: id.to_string(),
            account_id: "acc1".to_string(),
            asset_id: "AAPL".to_string(),
            open_date: "2025-01-02".to_string(),
            open_activity_id: None,
            original_quantity: "10".to_string(),
            remaining_quantity: "10".to_string(),
            cost_per_unit: "100".to_string(),
            original_cost_basis: "1000".to_string(),
            remaining_cost_basis: "1000".to_string(),
            original_cost_basis_base: "1000".to_string(),
            remaining_cost_basis_base: "1000".to_string(),
            fee_allocated: "0".to_string(),
            fee_allocated_base: "0".to_string(),
            tax_allocated: "0".to_string(),
            tax_allocated_base: "0".to_string(),
            currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: "1".to_string(),
            fx_rate_to_account: None,
            account_currency: None,
            cost_basis_method: "FIFO".to_string(),
            split_ratio: "1".to_string(),
            is_closed: false,
            close_date: None,
            close_activity_id: None,
            created_at: "2025-01-02T00:00:00.000Z".to_string(),
            updated_at: "2025-01-02T00:00:00.000Z".to_string(),
        }
    }

    fn disposal(id: &str) -> LotDisposal {
        LotDisposal {
            id: id.to_string(),
            lot_id: "lot-1".to_string(),
            account_id: "acc1".to_string(),
            asset_id: "AAPL".to_string(),
            disposal_activity_id: "sell-1".to_string(),
            disposal_date: "2025-01-05".to_string(),
            quantity: "4".to_string(),
            proceeds: "480".to_string(),
            cost_basis: "400".to_string(),
            realized_pnl: "80".to_string(),
            proceeds_base: "480".to_string(),
            cost_basis_base: "400".to_string(),
            proceeds_base_known: Some(true),
            cost_basis_base_known: Some(true),
            realized_pnl_base: "80".to_string(),
            currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: "1".to_string(),
            cost_basis_method: "FIFO".to_string(),
            created_at: "2025-01-05T00:00:00.000Z".to_string(),
        }
    }

    fn valuation(day: u32, total: i64) -> DailyAccountValuation {
        DailyAccountValuation {
            account_performance: Some(
                wealthfolio_core::portfolio::valuation::AccountPerformanceDay {
                    inflow: Decimal::new(12345, 2),
                    outflow: Decimal::from(5),
                    source: ExternalFlowSource::CashAmount,
                    value_status: ValuationStatus::Unavailable,
                    basis_status: BasisStatus::Unknown,
                    net_contribution: Decimal::new(11845, 2),
                    cost_basis: Decimal::new(120, 0),
                },
            ),
            id: format!("acc1_{}", date(day)),
            account_id: "acc1".to_string(),
            valuation_date: date(day),
            account_currency: "USD".to_string(),
            base_currency: "USD".to_string(),
            fx_rate_to_base: Decimal::ONE,
            cash_balance: Decimal::from(500),
            investment_market_value: Decimal::from(total - 500),
            total_value: Decimal::from(total),
            cost_basis: Decimal::from(1000),
            book_basis: Decimal::from(1500),
            net_contribution: Decimal::from(1500),
            cash_balance_base: Decimal::from(500),
            investment_market_value_base: Decimal::from(total - 500),
            total_value_base: Decimal::from(total),
            cost_basis_base: Decimal::from(1000),
            book_basis_base: Decimal::from(1500),
            net_contribution_base: Decimal::from(1500),
            external_inflow_base: Decimal::ZERO,
            external_outflow_base: Decimal::ZERO,
            external_flow_source: ExternalFlowSource::NoFlow,
            performance_eligible_value_base: Decimal::from(total),
            value_status: ValuationStatus::Complete,
            basis_status: BasisStatus::Complete,
            calculated_at: Utc::now(),
        }
    }

    fn sql(db: &Db, statement: &str) {
        let mut conn = get_connection(&db.pool).unwrap();
        diesel::sql_query(statement)
            .execute(&mut conn)
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }

    /// (dirty day, version) of a scope, `None` when no row.
    fn marker(db: &Db, scope: &str) -> Option<(Option<String>, i64)> {
        let mut conn = get_connection(&db.pool).unwrap();
        let rows: Vec<MarkerRow> = diesel::sql_query(
            "SELECT scope, dirty_from, version FROM projection_state WHERE scope = ?",
        )
        .bind::<Text, _>(scope)
        .load(&mut conn)
        .unwrap();
        rows.into_iter()
            .next()
            .map(|row| (row.dirty_from, row.version))
    }

    fn dirty(db: &Db, scope: &str) -> Option<String> {
        marker(db, scope).and_then(|(day, _)| day)
    }

    fn window(start: u32, end: Option<u32>, days: &[u32]) -> WindowRows {
        WindowRows {
            account_id: "acc1".to_string(),
            start: date(start),
            end: end.map(date),
            snapshots: Some(days.iter().map(|d| snapshot(*d, "10")).collect()),
            valuations: days
                .iter()
                .map(|d| valuation(*d, 1500 + *d as i64))
                .collect(),
        }
    }

    #[tokio::test]
    async fn the_first_run_rebuilds_everything() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let markers = store.pending_markers().unwrap();
        assert!(markers
            .iter()
            .any(|m| m.scope == MarkerScope::All && m.dirty_from == GENESIS));
        // The fixture's sell-1 (2025-01-05) marked its account a day early.
        assert!(markers.iter().any(
            |m| m.scope == MarkerScope::Account("acc1".to_string()) && m.dirty_from == date(4)
        ));
    }

    #[tokio::test]
    async fn activity_writes_mark_their_account_and_transfer_partners() {
        let db = setup();
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc2', 'Other', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0)",
        );
        // A new account projects from the beginning; what follows is about
        // activities, so start it clean.
        assert_eq!(dirty(&db, "acc2").as_deref(), Some("0001-01-01"));
        sql(&db, "DELETE FROM projection_state WHERE scope = 'acc2'");
        let insert = |id: &str, account: &str, day: &str, group: &str| {
            format!(
                "INSERT INTO activities (id, account_id, activity_type, status, activity_date, currency, \
                 source_group_id, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('{id}', '{account}', 'TRANSFER_OUT', 'POSTED', '{day}', 'USD', '{group}', 0, 0, \
                 datetime('now'), datetime('now'))"
            )
        };
        sql(&db, &insert("out-1", "acc1", "2025-01-20T15:00:00Z", "g1"));
        assert_eq!(dirty(&db, "acc2"), None);
        // The partner leg marks both accounts, each from its own leg's day.
        sql(&db, &insert("in-1", "acc2", "2025-01-21T15:00:00Z", "g1"));
        assert_eq!(dirty(&db, "acc2").as_deref(), Some("2025-01-20"));
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-04"));

        let (_, before) = marker(&db, "acc1").unwrap();
        sql(&db, "UPDATE activities SET notes = 'x' WHERE id = 'in-1'");
        let (_, after) = marker(&db, "acc1").unwrap();
        assert!(after > before, "every write bumps the partner's version");

        // Backdating lowers the day; deleting marks the partner again.
        sql(
            &db,
            "UPDATE activities SET activity_date = '2024-12-01T10:00:00Z' WHERE id = 'in-1'",
        );
        assert_eq!(dirty(&db, "acc2").as_deref(), Some("2024-11-30"));
        sql(&db, "DELETE FROM activities WHERE id = 'out-1'");
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-04"));
    }

    #[tokio::test]
    async fn split_writes_mark_their_asset() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let clear = || async {
            store
                .complete_run(RunCompletion {
                    consumed: store.pending_markers().unwrap(),
                    ..RunCompletion::default()
                })
                .await
                .unwrap();
        };
        clear().await;
        sql(
            &db,
            "INSERT INTO activities (id, account_id, asset_id, activity_type, status, activity_date, \
             currency, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('buy-1', 'acc1', 'AAPL', 'BUY', 'POSTED', '2025-01-03T15:00:00Z', 'USD', 0, 0, \
             datetime('now'), datetime('now'))",
        );
        assert_eq!(dirty(&db, "a:AAPL"), None, "a trade marks only its account");

        sql(
            &db,
            "INSERT INTO activities (id, account_id, asset_id, activity_type, status, activity_date, \
             currency, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('split-1', 'acc1', 'AAPL', 'SPLIT', 'POSTED', '2025-01-20T15:00:00Z', 'USD', 0, 0, \
             datetime('now'), datetime('now'))",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-02"));

        clear().await;
        sql(
            &db,
            "UPDATE activities SET amount = '3' WHERE id = 'split-1'",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
        clear().await;
        sql(
            &db,
            "UPDATE activities SET activity_type_override = 'SPLIT' WHERE id = 'buy-1'",
        );
        assert_eq!(
            dirty(&db, "a:AAPL").as_deref(),
            Some("0001-01-01"),
            "an override to a split"
        );
        clear().await;
        sql(&db, "DELETE FROM activities WHERE id = 'split-1'");
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));

        // A blank override is none: the row is the split it stores (§5).
        clear().await;
        sql(
            &db,
            "INSERT INTO activities (id, account_id, asset_id, activity_type, activity_type_override, \
             status, activity_date, currency, is_user_modified, needs_review, created_at, updated_at) \
             VALUES ('split-2', 'acc1', 'AAPL', 'SPLIT', ' ', 'POSTED', '2025-01-20T15:00:00Z', 'USD', \
             0, 0, datetime('now'), datetime('now'))",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
        clear().await;
        sql(
            &db,
            "UPDATE activities SET amount = '3' WHERE id = 'split-2'",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
        clear().await;
        sql(&db, "DELETE FROM activities WHERE id = 'split-2'");
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
    }

    #[tokio::test]
    async fn prices_and_fx_rates_mark_their_asset() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .complete_run(RunCompletion {
                consumed: store.pending_markers().unwrap(),
                ..RunCompletion::default()
            })
            .await
            .unwrap();
        assert!(store.pending_markers().unwrap().is_empty());

        sql(
            &db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('q1', 'AAPL', '2025-01-03', 'YAHOO', '100', 'USD', datetime('now'), '2025-01-03T00:00:00Z')",
        );
        assert_eq!(dirty(&db, "q:AAPL").as_deref(), Some("2025-01-03"));
        assert_eq!(dirty(&db, "@all"), None);

        sql(
            &db,
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('FX:EURUSD', 'FX', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        );
        sql(
            &db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('q2', 'FX:EURUSD', '2025-01-02', 'YAHOO', '1.1', 'USD', datetime('now'), '2025-01-02T00:00:00Z')",
        );
        assert_eq!(dirty(&db, "fx:FX:EURUSD").as_deref(), Some("2025-01-02"));
        assert_eq!(dirty(&db, "q:FX:EURUSD"), None);
        assert_eq!(dirty(&db, "@all"), None);
        assert!(store
            .pending_markers()
            .unwrap()
            .iter()
            .any(|m| m.scope == MarkerScope::Fx("FX:EURUSD".to_string())));
    }

    #[tokio::test]
    async fn only_engine_facts_of_assets_accounts_and_settings_mark() {
        let db = setup();
        sql(&db, "UPDATE assets SET name = 'Apple' WHERE id = 'AAPL'");
        assert_eq!(
            marker(&db, "a:AAPL"),
            None,
            "a profile edit changes nothing"
        );
        sql(
            &db,
            "UPDATE assets SET metadata = '{\"contractMultiplier\": 10}' WHERE id = 'AAPL'",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));

        sql(
            &db,
            "UPDATE accounts SET name = 'Renamed' WHERE id = 'acc1'",
        );
        sql(
            &db,
            "UPDATE accounts SET meta = '{\"broker\": {\"lastSync\": \"x\"}}' WHERE id = 'acc1'",
        );
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-04"));
        sql(
            &db,
            "UPDATE accounts SET meta = '{\"accounting\": {\"costBasisMethod\": \"LIFO\"}}' \
             WHERE id = 'acc1'",
        );
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("0001-01-01"));
        sql(
            &db,
            "UPDATE projection_state SET dirty_from = '2025-01-04' WHERE scope = 'acc1'",
        );
        sql(
            &db,
            "UPDATE accounts SET currency = 'CAD' WHERE id = 'acc1'",
        );
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("0001-01-01"));

        let (_, before) = marker(&db, "@all").unwrap();
        sql(
            &db,
            "INSERT INTO app_settings (setting_key, setting_value) VALUES ('theme', 'dark')",
        );
        assert_eq!(marker(&db, "@all").unwrap().1, before);
        sql(
            &db,
            "INSERT INTO app_settings (setting_key, setting_value) VALUES ('base_currency', 'EUR') \
             ON CONFLICT (setting_key) DO UPDATE SET setting_value = excluded.setting_value",
        );
        assert!(marker(&db, "@all").unwrap().1 > before);
    }

    #[tokio::test]
    async fn projection_writes_do_not_mark_but_manual_snapshots_do() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let before = marker(&db, "acc1").unwrap();
        store
            .write_window(vec![window(2, None, &[2, 3])])
            .await
            .unwrap();
        assert_eq!(marker(&db, "acc1").unwrap(), before);

        let mut manual = snapshot(1, "5");
        manual.id = "acc1_manual".to_string();
        manual.source = SnapshotSource::ManualEntry;
        snapshots.save_snapshots(&[manual]).await.unwrap();
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-01"));
    }

    #[tokio::test]
    async fn a_window_replaces_only_its_own_rows() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let valuations = ValuationRepository::new(db.pool.clone(), db.writer.clone());
        let mut manual = snapshot(3, "10");
        manual.id = "acc1_manual".to_string();
        manual.source = SnapshotSource::ManualEntry;
        snapshots.save_snapshots(&[manual]).await.unwrap();

        store
            .write_window(vec![window(2, None, &[2, 3, 4, 5, 6])])
            .await
            .unwrap();
        // A later bounded window, then the open-ended tail from day 7.
        store
            .write_window(vec![window(4, Some(5), &[4])])
            .await
            .unwrap();
        store
            .write_window(vec![window(7, None, &[])])
            .await
            .unwrap();

        let calculated: Vec<NaiveDate> = snapshots
            .get_snapshots_by_account("acc1", None, None)
            .unwrap()
            .iter()
            .filter(|s| s.source == SnapshotSource::Calculated)
            .map(|s| s.snapshot_date)
            .collect();
        assert_eq!(calculated, vec![date(2), date(3), date(4), date(6)]);
        let manual_rows = snapshots
            .get_snapshots_by_account("acc1", None, None)
            .unwrap()
            .into_iter()
            .filter(|s| s.source == SnapshotSource::ManualEntry)
            .count();
        assert_eq!(manual_rows, 1, "manual snapshots survive every rewrite");
        let valued: Vec<NaiveDate> = valuations
            .get_historical_valuations("acc1", None, None)
            .unwrap()
            .iter()
            .map(|v| {
                assert_eq!(v.account_performance, valuation(1, 1).account_performance);
                assert_eq!(v.value_status, ValuationStatus::Complete);
                v.valuation_date
            })
            .collect();
        assert_eq!(valued, vec![date(2), date(3), date(4), date(6)]);
        let latest = valuations.get_latest_valuations(&["acc1".into()]).unwrap();
        assert_eq!(latest[0].valuation_date, date(6));
        assert_eq!(
            latest[0].account_performance,
            valuation(6, 1).account_performance
        );
        assert_eq!(
            store.last_valued_days().unwrap().get("acc1"),
            Some(&date(6))
        );
    }

    #[tokio::test]
    async fn holdings_read_captures_latest_valuation_dates_for_its_scope() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .write_window(vec![window(2, None, &[2, 4])])
            .await
            .unwrap();
        let mut other = window(3, None, &[3]);
        other.account_id = "other".into();
        other.snapshots = None;
        for row in &mut other.valuations {
            row.account_id = "other".into();
            row.id = "other-valuation".into();
        }
        store.write_window(vec![other]).await.unwrap();

        let read = store
            .holdings_read(&["acc1".into(), "empty".into()], date(3), None)
            .unwrap();
        assert_eq!(read.last_valued, HashMap::from([("acc1".into(), date(4))]));
        assert_eq!(
            store
                .holdings_read(&["other".into()], date(3), None)
                .unwrap()
                .last_valued,
            HashMap::from([("other".into(), date(3))])
        );
        assert!(store
            .holdings_read(&[], date(3), None)
            .unwrap()
            .last_valued
            .is_empty());
    }

    #[tokio::test]
    async fn a_window_writes_the_positions_of_every_snapshot_it_keeps() {
        #[derive(QueryableByName)]
        struct PositionRow {
            #[diesel(sql_type = diesel::sql_types::Text)]
            snapshot_id: String,
            #[diesel(sql_type = diesel::sql_types::Text)]
            quantity: String,
        }
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let positions = || -> Vec<(String, String)> {
            let mut conn = get_connection(&db.pool).unwrap();
            diesel::sql_query(
                "SELECT snapshot_id, quantity FROM snapshot_positions ORDER BY snapshot_id",
            )
            .load::<PositionRow>(&mut conn)
            .unwrap()
            .into_iter()
            .map(|row| (row.snapshot_id, row.quantity))
            .collect()
        };
        let id = |day: u32| AccountStateSnapshot::calculated_id("acc1", date(day));

        store
            .write_window(vec![window(2, None, &[2, 3, 4])])
            .await
            .unwrap();
        let mut expected = vec![
            (id(2), "10".to_string()),
            (id(3), "10".to_string()),
            (id(4), "10".to_string()),
        ];
        expected.sort();
        assert_eq!(positions(), expected);

        // Rewriting from day 3: day 3 gets new positions, day 4's go with it.
        let mut rewrite = window(3, None, &[]);
        rewrite.snapshots = Some(vec![snapshot(3, "7")]);
        store.write_window(vec![rewrite]).await.unwrap();
        let mut expected = vec![(id(2), "10".to_string()), (id(3), "7".to_string())];
        expected.sort();
        assert_eq!(positions(), expected);
    }

    #[tokio::test]
    async fn issue_2487_manual_save_does_not_compare_against_calculated_sibling() {
        use wealthfolio_core::portfolio::snapshot::{SnapshotService, SnapshotServiceTrait};
        let db = setup();
        sql(
            &db,
            "UPDATE accounts SET tracking_mode = 'HOLDINGS' WHERE id = 'acc1'",
        );
        let repository = Arc::new(SnapshotRepository::new(db.pool.clone(), db.writer.clone()));
        let mut observed = snapshot(2, "1");
        repository
            .save_snapshots(std::slice::from_ref(&observed))
            .await
            .unwrap();
        observed.source = SnapshotSource::ManualEntry;
        observed.base_currency = None;
        let service = SnapshotService::new(
            Arc::new(std::sync::RwLock::new("UTC".into())),
            Arc::new(crate::accounts::AccountRepository::new(
                db.pool.clone(),
                db.writer.clone(),
            )),
            repository.clone(),
            Arc::new(crate::activities::ActivityRepository::new(
                db.pool.clone(),
                db.writer.clone(),
            )),
        );
        service
            .save_manual_snapshot("acc1", observed)
            .await
            .unwrap();
        let rows = repository
            .get_snapshots_by_account("acc1", None, None)
            .unwrap();
        assert_eq!(
            rows.len(),
            2,
            "matching a calculation does not make a user observation redundant"
        );
        assert!(rows.iter().any(
            |row| row.id == AccountStateSnapshot::stable_id("acc1", date(2))
                && row.source == SnapshotSource::ManualEntry
        ));
    }

    #[tokio::test]
    async fn issue_2487_provenance_migration_preserves_observations_and_invalidates_calculations() {
        use diesel::connection::SimpleConnection;
        let db = setup();
        let repository = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut observed = snapshot(2, "1");
        observed.id = AccountStateSnapshot::stable_id("acc1", date(2));
        observed.source = SnapshotSource::ManualEntry;
        repository
            .save_snapshots(std::slice::from_ref(&observed))
            .await
            .unwrap();
        let mut conn = get_connection(&db.pool).unwrap();
        conn.batch_execute(include_str!(
            "../../../migrations/2026-11-06-000001_snapshot_basis_provenance/down.sql"
        ))
        .unwrap();
        diesel::sql_query("UPDATE projection_state SET dirty_from = NULL")
            .execute(&mut conn)
            .unwrap();
        conn.batch_execute(include_str!(
            "../../../migrations/2026-11-06-000001_snapshot_basis_provenance/up.sql"
        ))
        .unwrap();
        drop(conn);
        let rows = repository
            .get_snapshots_by_account("acc1", None, None)
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, observed.id);
        assert_eq!(rows[0].positions, observed.positions);
        assert_eq!(rows[0].base_currency, None);
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        assert!(store
            .pending_markers()
            .unwrap()
            .iter()
            .any(|marker| marker.scope == MarkerScope::All && marker.dirty_from == GENESIS));
    }

    #[tokio::test]
    async fn issue_2487_recalculation_preserves_observed_snapshot_on_the_same_day() {
        let db = setup();
        let repository = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let mut observed = snapshot(2, "1");
        observed.id = AccountStateSnapshot::stable_id("acc1", date(2));
        observed.source = SnapshotSource::ManualEntry;
        observed.base_currency = None;
        observed.positions.get_mut("AAPL").unwrap().total_cost_basis = Decimal::from(120);
        repository
            .save_snapshots(&[observed.clone()])
            .await
            .unwrap();
        for _ in 0..2 {
            store
                .write_window(vec![window(2, None, &[2])])
                .await
                .unwrap();
            let snapshots = repository
                .get_snapshots_by_account("acc1", None, None)
                .unwrap();
            assert_eq!(
                snapshots.len(),
                2,
                "a calculated row must not replace the user's observed row"
            );
            assert!(snapshots.iter().any(|s| s.id == observed.id
                && s.source == SnapshotSource::ManualEntry
                && s.positions["AAPL"].total_cost_basis == Decimal::from(120)));
        }
        for mode in ["HOLDINGS", "TRANSACTIONS", "HOLDINGS"] {
            sql(
                &db,
                &format!("UPDATE accounts SET tracking_mode = '{mode}' WHERE id = 'acc1'"),
            );
            let read = store
                .holdings_read(&["acc1".into()], date(2), None)
                .unwrap();
            let selected = &read.snapshots["acc1"];
            assert_eq!(
                selected.positions["AAPL"].total_cost_basis,
                Decimal::from(if mode == "HOLDINGS" { 120 } else { 1000 })
            );
            assert_eq!(
                selected.source == SnapshotSource::Calculated,
                mode == "TRANSACTIONS"
            );
        }
        repository
            .delete_snapshot_for_account_by_id("acc1", &observed.id)
            .await
            .unwrap();
        let remaining = repository
            .get_snapshots_by_account("acc1", None, None)
            .unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].source, SnapshotSource::Calculated);
        assert_eq!(
            remaining[0].id,
            AccountStateSnapshot::calculated_id("acc1", date(2))
        );
    }

    #[tokio::test]
    async fn issue_2487_refold_fence_preserves_edits_before_and_after_fact_capture() {
        for edit in ["none", "before", "after"] {
            let db = setup();
            let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
            store
                .complete_run(RunCompletion {
                    consumed: store.pending_markers().unwrap(),
                    ..Default::default()
                })
                .await
                .unwrap();
            let captured = store.pending_markers().unwrap();
            assert!(captured.is_empty());
            if edit == "before" {
                store
                    .invalidate(MarkerScope::Account("acc1".into()), date(2))
                    .await
                    .unwrap();
            }
            let fenced = store
                .ensure_calculation_markers(&[("acc1".into(), date(2))])
                .await
                .unwrap();
            assert_eq!(fenced.len(), usize::from(edit != "before"));
            if edit == "after" {
                store
                    .invalidate(MarkerScope::Account("acc1".into()), date(3))
                    .await
                    .unwrap();
            }
            store
                .complete_run(RunCompletion {
                    consumed: captured.into_iter().chain(fenced).collect(),
                    ..Default::default()
                })
                .await
                .unwrap();
            assert_eq!(
                store.pending_markers().unwrap().is_empty(),
                edit == "none",
                "{edit}"
            );
        }
    }

    #[tokio::test]
    async fn failed_calculation_status_is_versioned_and_cleared_on_retry() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let account = MarkerScope::Account("acc1".into());
        let captured = store
            .pending_markers()
            .unwrap()
            .into_iter()
            .find(|marker| marker.scope == account)
            .unwrap();
        store.invalidate(account.clone(), date(2)).await.unwrap();
        store.record_failed_calculations(&[captured]).await.unwrap();
        assert!(
            store
                .holdings_read(&["acc1".into()], date(2), None)
                .unwrap()
                .failed_accounts
                .is_empty(),
            "a newer edit must not inherit an obsolete failure"
        );
        let current = store
            .pending_markers()
            .unwrap()
            .into_iter()
            .find(|marker| marker.scope == account)
            .unwrap();
        store
            .record_failed_calculations(std::slice::from_ref(&current))
            .await
            .unwrap();
        assert!(store
            .holdings_read(&["acc1".into()], date(2), None)
            .unwrap()
            .failed_accounts
            .contains("acc1"));
        store
            .ensure_calculation_markers(&[("acc1".into(), date(2))])
            .await
            .unwrap();
        assert!(store
            .holdings_read(&["acc1".into()], date(2), None)
            .unwrap()
            .failed_accounts
            .is_empty());
        store.record_failed_calculations(&[current]).await.unwrap();
        sql(
            &db,
            "UPDATE activities SET notes = 'edited' WHERE account_id = 'acc1'",
        );
        assert!(
            store
                .holdings_read(&["acc1".into()], date(2), None)
                .unwrap()
                .failed_accounts
                .is_empty(),
            "existing triggers invalidate the failed version without a new trigger"
        );
    }

    #[tokio::test]
    async fn out_of_policy_snapshot_is_unavailable_even_with_pending_markers() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .write_window(vec![window(2, None, &[2])])
            .await
            .unwrap();
        sql(
            &db,
            "UPDATE holdings_snapshots SET snapshot_date = '0024-01-02' WHERE account_id = 'acc1'",
        );
        let read = store
            .holdings_read(&["acc1".into()], date(2), None)
            .unwrap();
        assert_eq!(
            read.unavailable_reason("acc1"),
            Some("ACCOUNTING_UNAVAILABLE")
        );
        assert!(!read.snapshots.contains_key("acc1"));
    }

    #[tokio::test]
    async fn issue_2487_existing_dirty_fence_does_not_change_captured_versions() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .invalidate(MarkerScope::Account("acc1".into()), date(2))
            .await
            .unwrap();
        let captured = store.pending_markers().unwrap();
        assert!(store
            .ensure_calculation_markers(&[("acc1".into(), date(2))])
            .await
            .unwrap()
            .is_empty());
        assert_eq!(store.pending_markers().unwrap(), captured);
        store
            .complete_run(RunCompletion {
                consumed: captured,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(store.pending_markers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn issue_2487_failed_final_transaction_keeps_snapshot_read_pending() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .complete_run(RunCompletion {
                consumed: store.pending_markers().unwrap(),
                ..Default::default()
            })
            .await
            .unwrap();
        let fenced = store
            .ensure_calculation_markers(&[("acc1".into(), date(2))])
            .await
            .unwrap();
        store
            .write_window(vec![window(2, None, &[2])])
            .await
            .unwrap();
        sql(&db, "CREATE TRIGGER fail_issue2487_completion BEFORE UPDATE OF dirty_from ON projection_state WHEN NEW.dirty_from IS NULL BEGIN SELECT RAISE(ABORT, 'injected completion failure'); END");
        assert!(store
            .complete_run(RunCompletion {
                consumed: fenced,
                ..Default::default()
            })
            .await
            .is_err());
        let read = store
            .holdings_read(&["acc1".into()], date(2), None)
            .unwrap();
        assert!(read.position_pending("acc1", date(2)));
        assert!(read.snapshots.contains_key("acc1"));
        assert!(read
            .markers
            .iter()
            .any(|m| m.scope == MarkerScope::Account("acc1".into())));
    }

    #[tokio::test]
    async fn issue_2487_corrupt_selected_snapshot_is_isolated_from_healthy_peer() {
        let db = setup();
        sql(&db, "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, created_at, updated_at, tracking_mode, is_archived) VALUES ('acc2', 'Peer', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0)");
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let first = snapshot(2, "1");
        let mut peer = first.clone();
        peer.id = AccountStateSnapshot::stable_id("acc2", date(2));
        peer.account_id = "acc2".into();
        let mut peer_window = window(2, None, &[2]);
        peer_window.account_id = "acc2".into();
        peer_window.snapshots = Some(vec![peer]);
        store
            .write_window(vec![window(2, None, &[2]), peer_window])
            .await
            .unwrap();
        sql(
            &db,
            "UPDATE holdings_snapshots SET positions = 'invalid-json' WHERE account_id = 'acc1'",
        );
        let read = store
            .holdings_read(&["acc1".into(), "acc2".into()], date(2), None)
            .unwrap();
        assert!(read.unavailable_accounts.contains("acc1"));
        assert!(!read.unavailable_accounts.contains("acc2"));
        assert!(read.snapshots.contains_key("acc2"));
        assert!(!read.snapshots.contains_key("acc1"));
    }

    #[tokio::test]
    async fn issue_2487_a_read_transaction_can_observe_unpublished_history_windows() {
        #[derive(QueryableByName)]
        struct Costs {
            #[diesel(sql_type = Text)]
            snapshot_cost: String,
            #[diesel(sql_type = Text)]
            lot_cost: String,
        }

        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let mut original = lot("lot-1");
        original.original_quantity = "1".into();
        original.remaining_quantity = "1".into();
        original.original_cost_basis = "100".into();
        original.remaining_cost_basis = "100".into();
        original.original_cost_basis_base = "100".into();
        original.remaining_cost_basis_base = "100".into();
        let commit = |lot: LotRecord| RunCompletion {
            lot_books: vec![LotBook {
                account_id: "acc1".into(),
                since: GENESIS,
                lots: vec![lot],
                disposals: Vec::new(),
            }],
            ..RunCompletion::default()
        };
        store.complete_run(commit(original.clone())).await.unwrap();

        let mut updated = snapshot(2, "2");
        let position = updated.positions.get_mut("AAPL").unwrap();
        position.average_cost = Decimal::from(120);
        position.total_cost_basis = Decimal::from(240);
        let mut rows = window(2, None, &[]);
        rows.snapshots = Some(vec![updated]);
        store.write_window(vec![rows]).await.unwrap();

        let read = || {
            let mut conn = get_connection(&db.pool).unwrap();
            conn.transaction::<Costs, diesel::result::Error, _>(|conn| {
                diesel::sql_query(
                    "SELECT sp.total_cost_basis AS snapshot_cost, l.remaining_cost_basis_base AS lot_cost \
                     FROM snapshot_positions sp JOIN lots l ON l.asset_id = sp.asset_id \
                     WHERE l.id = 'lot-1'",
                ).get_result(conn)
            }).unwrap()
        };
        // Both writes are real SQLite transactions. A consistent reader still
        // sees different calculation editions between the two publication jobs.
        let between = read();
        assert_eq!(
            (between.snapshot_cost.as_str(), between.lot_cost.as_str()),
            ("240", "100")
        );

        let mut completed = original;
        completed.original_quantity = "2".into();
        completed.cost_per_unit = "120".into();
        completed.original_cost_basis = "240".into();
        completed.original_cost_basis_base = "240".into();
        completed.remaining_quantity = "2".into();
        completed.remaining_cost_basis = "240".into();
        completed.remaining_cost_basis_base = "240".into();
        store.complete_run(commit(completed)).await.unwrap();
        let after = read();
        assert_eq!(
            (after.snapshot_cost.as_str(), after.lot_cost.as_str()),
            ("240", "240")
        );
    }

    #[tokio::test]
    async fn issue_2487_fact_deletion_changes_lot_books_before_recalculation() {
        #[derive(QueryableByName)]
        struct Counts {
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            lots: i64,
            #[diesel(sql_type = diesel::sql_types::BigInt)]
            disposals: i64,
        }

        for deleted in ["buy-1", "sell-1"] {
            let db = setup();
            sql(&db, "INSERT INTO activities (id, account_id, activity_type, status, activity_date, currency, is_user_modified, needs_review, created_at, updated_at) VALUES ('buy-1', 'acc1', 'BUY', 'POSTED', '2025-01-02T00:00:00Z', 'USD', 0, 0, datetime('now'), datetime('now'))");
            let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
            let mut open = lot("lot-1");
            open.open_activity_id = Some("buy-1".into());
            open.remaining_quantity = "6".into();
            open.remaining_cost_basis = "600".into();
            open.remaining_cost_basis_base = "600".into();
            store
                .write_window(vec![window(2, None, &[2])])
                .await
                .unwrap();
            store
                .complete_run(RunCompletion {
                    lot_books: vec![LotBook {
                        account_id: "acc1".into(),
                        since: GENESIS,
                        lots: vec![open],
                        disposals: vec![disposal("disposal-1")],
                    }],
                    ..RunCompletion::default()
                })
                .await
                .unwrap();
            let count = || {
                let mut conn = get_connection(&db.pool).unwrap();
                diesel::sql_query("SELECT (SELECT count(*) FROM lots) AS lots, (SELECT count(*) FROM lot_disposals) AS disposals")
                    .get_result::<Counts>(&mut conn).unwrap()
            };
            let before = count();
            assert_eq!((before.lots, before.disposals), (1, 1));

            // No coordinator job runs: foreign keys alone change these records.
            sql(
                &db,
                &format!("DELETE FROM activities WHERE id = '{deleted}'"),
            );
            let after = count();
            assert_eq!(
                (after.lots, after.disposals),
                if deleted == "buy-1" { (0, 0) } else { (1, 0) }
            );
        }
    }

    #[tokio::test]
    async fn a_lot_book_rewrites_only_the_lots_that_changed() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let lots = LotsRepository::new(db.pool.clone(), db.writer.clone());
        let commit = |book: Vec<LotRecord>| RunCompletion {
            lot_books: vec![LotBook {
                account_id: "acc1".to_string(),
                since: GENESIS,
                lots: book,
                disposals: Vec::new(),
            }],
            ..RunCompletion::default()
        };
        store
            .complete_run(commit(vec![lot("lot-a"), lot("lot-b")]))
            .await
            .unwrap();

        // The next run re-emits lot-a unchanged and lot-b partly sold, both
        // stamped with the run's time.
        let later = "2026-01-01T00:00:00.000Z".to_string();
        let mut same = lot("lot-a");
        same.updated_at.clone_from(&later);
        let mut sold = lot("lot-b");
        sold.remaining_quantity = "4".to_string();
        sold.updated_at.clone_from(&later);
        store.complete_run(commit(vec![same, sold])).await.unwrap();

        let stored = lots.get_all_lots_for_account("acc1").await.unwrap();
        let find = |id: &str| stored.iter().find(|l| l.id == id).expect("lot").clone();
        assert_eq!(find("lot-a").updated_at, "2025-01-02T00:00:00.000Z");
        assert_eq!(find("lot-b").remaining_quantity, "4");
        assert_eq!(find("lot-b").updated_at, later);
    }

    #[tokio::test]
    async fn completing_a_run_commits_the_lot_book_and_clears_what_it_saw() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let lots = LotsRepository::new(db.pool.clone(), db.writer.clone());

        let mut closed = lot("lot-closed");
        closed.is_closed = true;
        closed.close_date = Some("2025-01-03".to_string());
        closed.remaining_quantity = "0".to_string();
        let mut early = disposal("d-early");
        early.lot_id = "lot-closed".to_string();
        early.disposal_date = "2025-01-03".to_string();
        let seen = store.pending_markers().unwrap();
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: GENESIS,
                    lots: vec![closed, lot("lot-open")],
                    disposals: vec![early],
                }],
                activity_issues: vec![(
                    "acc1".to_string(),
                    vec![ActivityIssue {
                        activity_id: "sell-1".to_string(),
                        kind: ActivityIssueKind::Oversold,
                        message: "oversold".to_string(),
                        reason: Some(
                            serde_json::from_value(serde_json::json!({
                            "code": "INSUFFICIENT_QUANTITY",
                            "params": { "action": "SELL", "asset": "aapl", "requested": "15", "held": "10", "excess": "5" }
                        })).expect("activity reason fixture"),
                        ),
                    }],
                )],
                consumed: seen.clone(),
            })
            .await
            .unwrap();
        assert!(store.pending_markers().unwrap().is_empty());
        assert_eq!(
            store.activity_issues(&["acc1".to_string()]).unwrap(),
            vec![ActivityIssue {
                activity_id: "sell-1".to_string(),
                kind: ActivityIssueKind::Oversold,
                message: "oversold".to_string(),
                reason: Some(
                    serde_json::from_value(serde_json::json!({
                            "code": "INSUFFICIENT_QUANTITY",
                            "params": { "action": "SELL", "asset": "aapl", "requested": "15", "held": "10", "excess": "5" }
                        })).expect("activity reason fixture")
                ),
            }]
        );

        // From day 4: the lot closed before stays, open lots and later
        // disposals are replaced, an orphan disposal is dropped.
        let mut late = disposal("d-late");
        late.lot_id = "lot-open".to_string();
        late.disposal_date = "2025-01-05".to_string();
        let mut orphan = disposal("d-orphan");
        orphan.disposal_activity_id = "drip-1:buy".to_string();
        sql(&db, "UPDATE activities SET notes = 'x' WHERE id = 'sell-1'");
        let stale = store.pending_markers().unwrap();
        sql(&db, "UPDATE activities SET notes = 'y' WHERE id = 'sell-1'");
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: date(4),
                    lots: vec![lot("lot-open")],
                    disposals: vec![late, orphan],
                }],
                activity_issues: vec![("acc1".to_string(), Vec::new())],
                consumed: stale,
            })
            .await
            .unwrap();
        let mut lot_ids: Vec<String> = lots
            .get_all_lots_for_account("acc1")
            .await
            .unwrap()
            .into_iter()
            .map(|l| l.id)
            .collect();
        lot_ids.sort();
        assert_eq!(lot_ids, vec!["lot-closed", "lot-open"]);
        let mut disposal_ids: Vec<String> = lots
            .get_lot_disposals_for_account("acc1")
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.id)
            .collect();
        disposal_ids.sort();
        assert_eq!(disposal_ids, vec!["d-early", "d-late"]);
        assert!(store
            .activity_issues(&["acc1".to_string()])
            .unwrap()
            .is_empty());
        assert_eq!(
            dirty(&db, "acc1").as_deref(),
            Some("2025-01-04"),
            "a write after the run read the marker keeps it"
        );
    }

    /// #2764: moving a buy and its sale to another account keeps their ids, so
    /// the receiving account's sale row must not meet the sending account's
    /// old one, whichever of the two books is written first.
    #[tokio::test]
    async fn a_sale_moved_to_another_account_leaves_no_row_behind() {
        for receiver_first in [true, false] {
            let db = setup();
            sql(
                &db,
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active) \
                 VALUES ('acc2', 'Second', 'SECURITIES', 'USD', 0, 1)",
            );
            let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
            let lots = LotsRepository::new(db.pool.clone(), db.writer.clone());
            let book = |account: &str, holds: bool| LotBook {
                account_id: account.to_string(),
                since: GENESIS,
                lots: holds
                    .then(|| LotRecord {
                        account_id: account.to_string(),
                        ..lot("lot-1")
                    })
                    .into_iter()
                    .collect(),
                disposals: holds
                    .then(|| LotDisposal {
                        account_id: account.to_string(),
                        ..disposal("d-1")
                    })
                    .into_iter()
                    .collect(),
            };
            store
                .complete_run(RunCompletion {
                    lot_books: vec![book("acc1", true)],
                    ..RunCompletion::default()
                })
                .await
                .unwrap();

            let mut moved = vec![book("acc1", false), book("acc2", true)];
            if receiver_first {
                moved.reverse();
            }
            store
                .complete_run(RunCompletion {
                    lot_books: moved,
                    ..RunCompletion::default()
                })
                .await
                .unwrap();

            for (account, expected) in [("acc1", 0), ("acc2", 1)] {
                let stored = lots.get_lot_disposals_for_account(account).await.unwrap();
                assert_eq!(stored.len(), expected, "{account}");
                let held = lots.get_all_lots_for_account(account).await.unwrap();
                assert_eq!(held.len(), expected, "{account}");
            }
        }
    }

    #[tokio::test]
    async fn a_later_lot_book_keeps_earlier_disposals_of_open_lots() {
        // lot-open was partly sold on day 3; a run from day 4 re-emits the lot
        // and must not take the day-3 disposal with it (lot_disposals cascade
        // on lot deletion).
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let lots = LotsRepository::new(db.pool.clone(), db.writer.clone());
        let mut partly_sold = disposal("d-partial");
        partly_sold.lot_id = "lot-open".to_string();
        partly_sold.disposal_date = "2025-01-03".to_string();
        let book = |since, disposals| RunCompletion {
            lot_books: vec![LotBook {
                account_id: "acc1".to_string(),
                since,
                lots: vec![lot("lot-open")],
                disposals,
            }],
            ..RunCompletion::default()
        };
        store
            .complete_run(book(GENESIS, vec![partly_sold]))
            .await
            .unwrap();
        store.complete_run(book(date(4), Vec::new())).await.unwrap();
        let kept: Vec<String> = lots
            .get_lot_disposals_for_account("acc1")
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(kept, vec!["d-partial"]);

        // A lot the new book no longer has goes, with its disposals.
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: date(2),
                    lots: Vec::new(),
                    disposals: Vec::new(),
                }],
                ..RunCompletion::default()
            })
            .await
            .unwrap();
        assert!(lots
            .get_all_lots_for_account("acc1")
            .await
            .unwrap()
            .is_empty());
        assert!(lots
            .get_lot_disposals_for_account("acc1")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn large_lot_books_validate_repeated_disposal_activities() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let repo = LotsRepository::new(db.pool.clone(), db.writer.clone());
        let activity_ids: Vec<String> = (0..900).map(|i| format!("sell-{i:04}")).collect();
        {
            let mut conn = get_connection(&db.pool).unwrap();
            for id in &activity_ids {
                diesel::sql_query(
                    "INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
                     currency, is_user_modified, needs_review, created_at, updated_at) \
                     VALUES (?, 'acc1', 'SELL', 'POSTED', '2025-01-05T00:00:00Z', 'USD', \
                     0, 0, datetime('now'), datetime('now'))",
                )
                .bind::<Text, _>(id)
                .execute(&mut conn)
                .unwrap();
            }
        }
        let mut lots = Vec::new();
        let mut disposals = Vec::new();
        // WAC may retain transferred lots separately and relieve each for every sale.
        // 37 lots x 900 sales exceeds SQLite's default 32,766-variable limit.
        for i in 0..37 {
            let mut retained = lot(&format!("lot-{i}"));
            retained.cost_basis_method = "WAC".to_string();
            retained.remaining_quantity = "9.1".to_string();
            retained.remaining_cost_basis = "910".to_string();
            retained.remaining_cost_basis_base = "910".to_string();
            for activity in &activity_ids {
                let mut row = disposal(&format!("{activity}:{}", retained.id));
                row.lot_id.clone_from(&retained.id);
                row.disposal_activity_id.clone_from(activity);
                row.cost_basis_method = "WAC".to_string();
                row.quantity = "0.001".to_string();
                row.cost_basis = "0.1".to_string();
                row.cost_basis_base = "0.1".to_string();
                row.proceeds = "0.12".to_string();
                row.proceeds_base = "0.12".to_string();
                row.realized_pnl = "0.02".to_string();
                row.realized_pnl_base = "0.02".to_string();
                disposals.push(row);
            }
            lots.push(retained);
        }
        let expected = disposals.len();
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: GENESIS,
                    lots,
                    disposals,
                }],
                consumed: store.pending_markers().unwrap(),
                ..RunCompletion::default()
            })
            .await
            .unwrap();

        let stored = repo.get_lot_disposals_for_account("acc1").await.unwrap();
        assert_eq!(stored.len(), expected);
        assert_eq!(
            repo.get_all_lots_for_account("acc1").await.unwrap().len(),
            37
        );
        assert_eq!(
            stored
                .iter()
                .map(|row| row.disposal_activity_id.as_str())
                .collect::<HashSet<_>>()
                .len(),
            activity_ids.len()
        );
        assert!(store.pending_markers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn large_retained_lot_sets_preserve_history_and_delete_only_obsolete_lots() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let repo = LotsRepository::new(db.pool.clone(), db.writer.clone());
        let mut historical = lot("historical");
        historical.is_closed = true;
        historical.close_date = Some("2025-01-03".to_string());
        historical.remaining_quantity = "0".to_string();
        let mut earlier = disposal("earlier");
        earlier.lot_id = "keep-0".to_string();
        earlier.disposal_date = "2025-01-03".to_string();
        let mut initial = vec![lot("keep-0"), historical];
        initial.extend((0..600).map(|i| lot(&format!("obsolete-{i}"))));
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: GENESIS,
                    lots: initial,
                    disposals: vec![earlier],
                }],
                ..RunCompletion::default()
            })
            .await
            .unwrap();

        // The retained IDs plus the account/date filters exceeded SQLite's limit.
        let retained_count = 32_764;
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: date(4),
                    lots: (0..retained_count)
                        .map(|i| lot(&format!("keep-{i}")))
                        .collect(),
                    disposals: Vec::new(),
                }],
                ..RunCompletion::default()
            })
            .await
            .unwrap();

        let stored = repo.get_all_lots_for_account("acc1").await.unwrap();
        assert_eq!(stored.len(), retained_count + 1);
        assert!(stored.iter().any(|row| row.id == "historical"));
        assert!(stored.iter().all(|row| !row.id.starts_with("obsolete-")));
        let disposals = repo.get_lot_disposals_for_account("acc1").await.unwrap();
        assert_eq!(disposals.len(), 1);
        assert_eq!(disposals[0].id, "earlier");
    }

    #[tokio::test]
    async fn lot_book_failure_rolls_back_replacement_and_keeps_dirty_markers() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        let repo = LotsRepository::new(db.pool.clone(), db.writer.clone());
        store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: GENESIS,
                    lots: vec![lot("lot-1")],
                    disposals: vec![disposal("original")],
                }],
                consumed: store.pending_markers().unwrap(),
                ..RunCompletion::default()
            })
            .await
            .unwrap();
        store
            .invalidate(MarkerScope::Account("acc1".to_string()), GENESIS)
            .await
            .unwrap();
        let mut changed = lot("lot-1");
        changed.remaining_quantity = "7".to_string();
        let mut disposals: Vec<_> = (0..1000)
            .map(|i| disposal(&format!("replacement-{i}")))
            .collect();
        disposals.push(disposal("replacement-0"));
        let result = store
            .complete_run(RunCompletion {
                lot_books: vec![LotBook {
                    account_id: "acc1".to_string(),
                    since: GENESIS,
                    lots: vec![changed],
                    disposals,
                }],
                consumed: store.pending_markers().unwrap(),
                ..RunCompletion::default()
            })
            .await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("UNIQUE constraint failed"));
        assert_eq!(
            repo.get_all_lots_for_account("acc1").await.unwrap()[0].remaining_quantity,
            "10"
        );
        let stored = repo.get_lot_disposals_for_account("acc1").await.unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, "original");
        assert!(!store.pending_markers().unwrap().is_empty());
    }

    #[tokio::test]
    async fn invalidate_lowers_and_bumps() {
        let db = setup();
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .invalidate(MarkerScope::Account("acc1".to_string()), date(2))
            .await
            .unwrap();
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-02"));
        let (_, version) = marker(&db, "acc1").unwrap();
        store
            .invalidate(MarkerScope::Account("acc1".to_string()), date(9))
            .await
            .unwrap();
        assert_eq!(
            marker(&db, "acc1").unwrap(),
            (Some("2025-01-02".to_string()), version + 1)
        );
    }

    /// A job's completion: every pending marker consumed.
    async fn consume_all(db: &Db) {
        let store = ProjectionStore::new(db.pool.clone(), db.writer.clone());
        store
            .complete_run(RunCompletion {
                consumed: store.pending_markers().unwrap(),
                ..RunCompletion::default()
            })
            .await
            .unwrap();
    }

    /// An FX asset (EUR to USD) with one rate, on 2025-01-03.
    fn fx_pair(db: &Db) {
        sql(
            db,
            "INSERT INTO assets (id, kind, instrument_type, instrument_symbol, is_active, quote_mode, \
             quote_ccy, created_at, updated_at) \
             VALUES ('fx-eur', 'FX', 'FX', 'EUR', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        );
        sql(
            db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('fx-q', 'fx-eur', '2025-01-03', 'MANUAL', '1.1', 'USD', datetime('now'), \
             '2025-01-03T00:00:00Z')",
        );
    }

    fn conversions_marked(db: &Db) -> bool {
        dirty(db, "@all").is_some() || dirty(db, "fx:fx-eur").is_some()
    }

    #[tokio::test]
    async fn an_fx_pair_edit_marks_every_conversion() {
        let db = setup();
        fx_pair(&db);
        let fx = crate::fx::FxRepository::new(db.pool.clone(), db.writer.clone());
        for (edit, rate) in [
            ("instrument_symbol = 'GBP'", ("GBP", "USD")),
            ("quote_ccy = 'CAD'", ("GBP", "CAD")),
        ] {
            consume_all(&db).await;
            // Sync's generic asset upsert can rewrite either side of the pair.
            sql(
                &db,
                &format!("UPDATE assets SET {edit} WHERE id = 'fx-eur'"),
            );
            let read = &fx.get_all_historical_exchange_rates().unwrap()[0];
            assert_eq!(
                (read.from_currency.as_str(), read.to_currency.as_str()),
                rate
            );
            assert!(
                conversions_marked(&db),
                "{edit} left the old pair's conversions"
            );
        }
    }

    #[tokio::test]
    async fn a_synced_fx_asset_delete_marks_every_conversion() {
        let db = setup();
        fx_pair(&db);
        consume_all(&db).await;
        let fx = crate::fx::FxRepository::new(db.pool.clone(), db.writer.clone());
        // Sync deletes the asset directly; its quotes cascade, after the asset
        // that told them apart from prices is gone.
        sql(&db, "DELETE FROM assets WHERE id = 'fx-eur'");
        assert!(fx.get_all_historical_exchange_rates().unwrap().is_empty());
        assert!(
            conversions_marked(&db),
            "the deleted rates were read as prices"
        );
    }

    #[tokio::test]
    async fn a_quote_moved_to_another_asset_marks_both() {
        let db = setup();
        sql(
            &db,
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('OTHER', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        );
        sql(
            &db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('q-move', 'AAPL', '2025-01-03', 'MANUAL', '100', 'USD', datetime('now'), \
             '2025-01-03T00:00:00Z')",
        );
        consume_all(&db).await;
        sql(
            &db,
            "UPDATE quotes SET asset_id = 'OTHER' WHERE id = 'q-move'",
        );
        assert_eq!(dirty(&db, "q:AAPL").as_deref(), Some("2025-01-03"));
        assert_eq!(dirty(&db, "q:OTHER").as_deref(), Some("2025-01-03"));
    }

    #[tokio::test]
    async fn a_quote_marks_from_its_timestamp_date_as_well_as_its_day() {
        let db = setup();
        fx_pair(&db);
        sql(
            &db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('fx-prior', 'fx-eur', '2024-12-15', 'MANUAL', '2', 'USD', datetime('now'), \
             '2024-12-15T00:00:00Z')",
        );
        consume_all(&db).await;
        // Sync's generic quote upsert accepts each field on its own; the
        // engine reads the timestamp's date.
        sql(
            &db,
            "UPDATE quotes SET timestamp = '2024-12-01T00:00:00Z' WHERE id = 'fx-q'",
        );
        assert_eq!(dirty(&db, "fx:fx-eur").as_deref(), Some("2024-12-01"));
    }

    #[tokio::test]
    async fn a_snapshot_moved_to_another_account_marks_both() {
        let db = setup();
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc2', 'Other', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), \
             'HOLDINGS', 0)",
        );
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut manual = snapshot(3, "10");
        manual.id = "move-snapshot".into();
        manual.source = SnapshotSource::ManualEntry;
        snapshots.save_snapshots(&[manual]).await.unwrap();
        consume_all(&db).await;
        sql(
            &db,
            "UPDATE holdings_snapshots SET account_id = 'acc2' WHERE id = 'move-snapshot'",
        );
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-03"));
        assert_eq!(dirty(&db, "acc2").as_deref(), Some("2025-01-03"));
    }

    #[tokio::test]
    async fn an_account_arriving_after_its_snapshot_projects() {
        let db = setup();
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut manual = snapshot(3, "10");
        manual.id = "late-account-snapshot".into();
        manual.account_id = "late-account".into();
        manual.positions.clear();
        manual.source = SnapshotSource::ManualEntry;
        snapshots.save_snapshots(&[manual]).await.unwrap();
        // A job cannot project an account that does not exist yet, and
        // consumes the snapshot's marker.
        consume_all(&db).await;
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('late-account', 'Late', 'SECURITIES', 'USD', 0, 1, datetime('now'), \
             datetime('now'), 'HOLDINGS', 0)",
        );
        assert_eq!(dirty(&db, "late-account").as_deref(), Some("0001-01-01"));
    }

    #[tokio::test]
    async fn an_asset_arriving_after_its_snapshot_refolds_its_holders() {
        let db = setup();
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut manual = snapshot(3, "10");
        manual.source = SnapshotSource::ManualEntry;
        snapshots.save_snapshots(&[manual]).await.unwrap();
        // Observed positions can name an asset sync has not delivered yet.
        sql(&db, "DELETE FROM assets WHERE id = 'AAPL'");
        consume_all(&db).await;
        sql(
            &db,
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('AAPL', 'PROPERTY', 1, 'MANUAL', 'USD', datetime('now'), datetime('now'))",
        );
        assert_eq!(dirty(&db, "a:AAPL").as_deref(), Some("0001-01-01"));
    }

    #[tokio::test]
    async fn a_lot_selection_change_marks_its_account() {
        let db = setup();
        consume_all(&db).await;
        sql(
            &db,
            "UPDATE accounts SET meta = '{\"accounting\":{\"lotSelectionStrategy\":\"HIGHEST_COST\"}}' \
             WHERE id = 'acc1'",
        );
        let mut conn = get_connection(&db.pool).unwrap();
        let account = crate::schema::accounts::table
            .find("acc1")
            .select(crate::accounts::AccountDB::as_select())
            .first::<crate::accounts::AccountDB>(&mut conn)
            .unwrap();
        // The job validates this setting, so a change must reach it.
        assert!(wealthfolio_core::accounts::Account::from(account)
            .accounting_settings()
            .unwrap()
            .ensure_supported_for_calculation()
            .is_err());
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("0001-01-01"));
    }

    /// Rules §5 and R7.2: the job reads an account's accounting settings
    /// strictly, so a change to how they read marks the account, whatever
    /// shape it takes; a change to another meta key does not.
    #[tokio::test]
    async fn an_accounting_settings_change_marks_however_it_reads() {
        let db = setup();
        let fifo = r#"{"accounting":{"costBasisMethod":"FIFO"}}"#;
        // (meta before, meta after, whether the account is marked)
        let changes = [
            (
                fifo,
                r#"{"accounting":{"costBasisMethod":"FIFO"},"allocation":{"cashCategoryId":"EQUITY"}}"#,
                false,
            ),
            ("{}", r#"{"broker":{"lastSync":"x"}}"#, false),
            ("{}", "{not json", true),
            (fifo, "{not json", true),
            ("{not json", "{still not json", true),
            ("{}", r#"{"accounting":null}"#, true),
            (r#"{"accounting":{}}"#, r#"{"accounting":[]}"#, true),
            (
                r#"{"accounting":{"createdAt":"x"}}"#,
                r#"{"accounting":{"createdAt":1}}"#,
                true,
            ),
            (
                fifo,
                r#"{"accounting":{"costBasisMethod":"FIFO","cost_basis_method":"FIFO"}}"#,
                true,
            ),
            (
                fifo,
                r#"{"accounting":{"costBasisMethod":"FIFO","costBasisMethod":"LIFO"}}"#,
                true,
            ),
            (
                fifo,
                r#"{"accounting":{"costBasisMethod":"FIFO"},"accounting":{"costBasisMethod":"LIFO"}}"#,
                true,
            ),
        ];
        for (before, after, marks) in changes {
            sql(
                &db,
                &format!("UPDATE accounts SET meta = '{before}' WHERE id = 'acc1'"),
            );
            consume_all(&db).await;
            sql(
                &db,
                &format!("UPDATE accounts SET meta = '{after}' WHERE id = 'acc1'"),
            );
            assert_eq!(
                dirty(&db, "acc1").as_deref(),
                marks.then_some("0001-01-01"),
                "{before} -> {after}"
            );
        }
    }

    #[tokio::test]
    async fn the_migration_round_trip_keeps_the_facts() {
        use diesel::connection::SimpleConnection;
        let db = setup();
        let mut conn = get_connection(&db.pool).unwrap();
        conn.batch_execute(include_str!(
            "../../../migrations/2026-09-28-000001_projection_state/down.sql"
        ))
        .unwrap();
        sql(
            &db,
            "UPDATE activities SET amount = '25' WHERE id = 'sell-1'",
        );
        conn.batch_execute(include_str!(
            "../../../migrations/2026-09-28-000001_projection_state/up.sql"
        ))
        .unwrap();
        assert_eq!(dirty(&db, "@all").as_deref(), Some("0001-01-01"));
        let rows: Vec<String> = crate::schema::activities::table
            .select(crate::schema::activities::id)
            .load(&mut conn)
            .unwrap();
        assert_eq!(rows, vec!["sell-1"]);
        assert!(!wealthfolio_core::sync::APP_SYNC_TABLES.contains(&"projection_state"));
    }

    #[tokio::test]
    async fn the_cost_rule_migration_marks_accounts_from_their_first_degraded_day() {
        use diesel::connection::SimpleConnection;
        let db = setup();
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc2', 'Complete', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc3', 'Already dirty', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc4', 'Archived', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'HOLDINGS', 1)",
        );
        consume_all(&db).await;
        // acc3 is already waiting from an earlier day than its degraded one.
        sql(
            &db,
            "UPDATE activities SET account_id = 'acc3', activity_date = '2025-01-03T00:00:00Z' WHERE id = 'sell-1'",
        );
        let waiting = dirty(&db, "acc3").unwrap();
        for (account, day, status) in [
            ("acc1", 2, "COMPLETE"),
            ("acc1", 4, "UNAVAILABLE"),
            ("acc1", 3, "PARTIAL_UNPRICED"),
            ("acc2", 2, "COMPLETE"),
            ("acc3", 6, "PARTIAL_UNPRICED"),
            // An archived account is not valued, and a row whose account is
            // gone names nothing to value.
            ("acc4", 2, "PARTIAL_UNPRICED"),
            ("gone", 2, "PARTIAL_UNPRICED"),
        ] {
            sql(
                &db,
                &format!(
                    "INSERT INTO daily_account_valuation (id, account_id, valuation_date, \
                     account_currency, base_currency, fx_rate_to_base, cash_balance, \
                     investment_market_value, total_value, cost_basis, net_contribution, \
                     external_flow_source_base, value_status_base, basis_status_base) \
                     VALUES ('{account}-{day}', '{account}', '2025-01-0{day}', 'USD', 'USD', '1', \
                     '0', '0', '0', '0', '0', 'NO_FLOW', '{status}', 'COMPLETE')"
                ),
            );
        }

        let mut conn = get_connection(&db.pool).unwrap();
        // This historical migration reads the portfolio status under its original name.
        conn.batch_execute(include_str!(
            "../../../migrations/2026-12-15-000001_account_performance/down.sql"
        ))
        .unwrap();
        conn.batch_execute(include_str!(
            "../../../migrations/2026-11-23-000001_revalue_unquoted_positions/up.sql"
        ))
        .unwrap();

        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-03"));
        assert_eq!(dirty(&db, "acc2"), None);
        assert_eq!(dirty(&db, "acc3"), Some(waiting));
        assert_eq!(dirty(&db, "acc4"), None);
        assert_eq!(marker(&db, "gone"), None);
        assert_eq!(dirty(&db, "@all"), None);
    }

    #[tokio::test]
    async fn the_same_instant_ordering_migration_marks_accounts_with_shared_timestamps() {
        use diesel::connection::SimpleConnection;
        let db = setup();
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc-shared', 'Shared', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc-distinct', 'Distinct', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc-draft', 'Draft', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc-earlier', 'Earlier dirty', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc-archived', 'Archived', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 1)",
        );
        for (id, account, date, status) in [
            ("s1", "acc-shared", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("s2", "acc-shared", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("s3", "acc-shared", "2026-11-28T00:00:00+00:00", "POSTED"),
            ("s4", "acc-shared", "2026-11-28T00:00:00+00:00", "POSTED"),
            ("d1", "acc-distinct", "2026-11-25T14:00:00+00:00", "POSTED"),
            ("d2", "acc-distinct", "2026-11-25T15:00:00+00:00", "POSTED"),
            ("dr1", "acc-draft", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("dr2", "acc-draft", "2026-11-25T00:00:00+00:00", "DRAFT"),
            ("e1", "acc-earlier", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("e2", "acc-earlier", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("a1", "acc-archived", "2026-11-25T00:00:00+00:00", "POSTED"),
            ("a2", "acc-archived", "2026-11-25T00:00:00+00:00", "POSTED"),
        ] {
            sql(
                &db,
                &format!(
                    "INSERT INTO activities (id, account_id, asset_id, activity_type, activity_date, \
                     quantity, unit_price, currency, fee, amount, status, created_at, updated_at) \
                     VALUES ('{id}', '{account}', NULL, 'DEPOSIT', '{date}', 0, 0, 'USD', 0, 100, '{status}', \
                     datetime('now'), datetime('now'))"
                ),
            );
        }
        consume_all(&db).await;
        // acc-earlier is already waiting from an earlier date than its shared timestamp.
        sql(
            &db,
            "INSERT INTO projection_state (scope, dirty_from, version) VALUES ('acc-earlier', '2026-01-01', 1) \
             ON CONFLICT (scope) DO UPDATE SET dirty_from = '2026-01-01', version = version + 1",
        );

        let mut conn = get_connection(&db.pool).unwrap();
        conn.batch_execute(include_str!(
            "../../../migrations/2026-12-02-000001_reproject_same_instant_activities/up.sql"
        ))
        .unwrap();

        assert_eq!(dirty(&db, "acc-shared").as_deref(), Some("2026-11-24"));
        assert_eq!(dirty(&db, "acc-distinct"), None);
        assert_eq!(dirty(&db, "acc-draft"), None);
        assert_eq!(dirty(&db, "acc-earlier").as_deref(), Some("2026-01-01"));
        assert_eq!(dirty(&db, "acc-archived"), None);
    }

    #[tokio::test]
    async fn the_historical_broker_date_backfill_normalizes_unmodified_non_crypto_rows_only() {
        use diesel::sql_types::Text;
        use diesel::{QueryableByName, RunQueryDsl};

        #[derive(QueryableByName)]
        struct ActivityDateRow {
            #[diesel(sql_type = Text)]
            id: String,
            #[diesel(sql_type = Text)]
            activity_date: String,
        }

        let db = setup();
        // Reset the one-time completion marker set during `setup()` so this
        // test simulates upgrading an existing pre-backfill database.
        sql(
            &db,
            "DELETE FROM app_settings WHERE setting_key = 'migration.synced_utc_midnight_backfill_v1'",
        );
        sql(
            &db,
            "INSERT INTO app_settings (setting_key, setting_value) VALUES ('timezone', 'America/New_York') \
             ON CONFLICT (setting_key) DO UPDATE SET setting_value = excluded.setting_value",
        );
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc-schwab', 'Schwab', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0), \
                    ('acc-crypto', 'Coinbase', 'CRYPTOCURRENCY', 'USD', 0, 1, datetime('now'), datetime('now'), 'TRANSACTIONS', 0)",
        );
        sql(
            &db,
            "INSERT INTO assets (id, kind, instrument_type, instrument_symbol, quote_ccy, quote_mode, is_active, created_at, updated_at) \
             VALUES ('asset-btc', 'INVESTMENT', 'CRYPTO', 'BTC', 'USD', 'MARKET', 1, datetime('now'), datetime('now'))",
        );
        for (id, account, asset, date, source_system, user_modified) in [
            (
                "schwab-est",
                "acc-schwab",
                "NULL",
                "2026-11-25T00:00:00+00:00",
                "'SNAPTRADE'",
                0,
            ),
            (
                "schwab-edt",
                "acc-schwab",
                "NULL",
                "2026-07-15T00:00:00+00:00",
                "'SNAPTRADE'",
                0,
            ),
            (
                "schwab-intraday",
                "acc-schwab",
                "NULL",
                "2026-11-25T14:32:10+00:00",
                "'SNAPTRADE'",
                0,
            ),
            (
                "schwab-edited",
                "acc-schwab",
                "NULL",
                "2026-11-25T00:00:00+00:00",
                "'SNAPTRADE'",
                1,
            ),
            (
                "schwab-btc",
                "acc-schwab",
                "'asset-btc'",
                "2026-11-25T00:00:00+00:00",
                "'SNAPTRADE'",
                0,
            ),
            (
                "manual-row",
                "acc-schwab",
                "NULL",
                "2026-11-25T00:00:00+00:00",
                "'MANUAL'",
                0,
            ),
            (
                "csv-row",
                "acc-schwab",
                "NULL",
                "2026-11-25T00:00:00+00:00",
                "'CSV'",
                0,
            ),
            (
                "crypto-acc-row",
                "acc-crypto",
                "NULL",
                "2026-11-25T00:00:00+00:00",
                "'SNAPTRADE'",
                0,
            ),
        ] {
            sql(
                &db,
                &format!(
                    "INSERT INTO activities (id, account_id, asset_id, activity_type, activity_date, \
                     quantity, unit_price, currency, fee, amount, status, source_system, is_user_modified, \
                     created_at, updated_at) \
                     VALUES ('{id}', '{account}', {asset}, 'DEPOSIT', '{date}', 0, 0, 'USD', 0, 100, \
                     'POSTED', {source_system}, {user_modified}, datetime('now'), datetime('now'))"
                ),
            );
        }
        consume_all(&db).await;

        let mut conn = get_connection(&db.pool).unwrap();
        let updated = crate::db::backfill_synced_utc_midnight_dates(&mut conn).unwrap();
        assert_eq!(updated, 2);

        let rows: std::collections::HashMap<String, String> = diesel::sql_query(
            "SELECT id, activity_date FROM activities WHERE account_id IN ('acc-schwab', 'acc-crypto')",
        )
        .load::<ActivityDateRow>(&mut conn)
        .unwrap()
        .into_iter()
        .map(|row| (row.id, row.activity_date))
        .collect();

        assert_eq!(rows["schwab-est"], "2026-11-25T05:00:00+00:00");
        assert_eq!(rows["schwab-edt"], "2026-07-15T04:00:00+00:00");
        assert_eq!(rows["schwab-intraday"], "2026-11-25T14:32:10+00:00");
        assert_eq!(rows["schwab-edited"], "2026-11-25T00:00:00+00:00");
        assert_eq!(rows["schwab-btc"], "2026-11-25T00:00:00+00:00");
        assert_eq!(rows["manual-row"], "2026-11-25T00:00:00+00:00");
        assert_eq!(rows["csv-row"], "2026-11-25T00:00:00+00:00");
        assert_eq!(rows["crypto-acc-row"], "2026-11-25T00:00:00+00:00");
        // Updating activity_date fires `projection_activity_update` for the affected account.
        assert_eq!(dirty(&db, "acc-schwab").as_deref(), Some("2026-07-14"));
        assert_eq!(dirty(&db, "acc-crypto"), None);

        // Second run is a no-op (idempotent).
        let second = crate::db::backfill_synced_utc_midnight_dates(&mut conn).unwrap();
        assert_eq!(second, 0);
    }

    #[tokio::test]
    async fn an_fx_asset_arriving_after_its_rates_in_a_sync_batch_marks_its_conversions() {
        use wealthfolio_core::sync::{SyncEntity, SyncOperation};
        let db = setup();
        consume_all(&db).await;
        let sync =
            crate::sync::app_sync::AppSyncRepository::new(db.pool.clone(), db.writer.clone());
        // A batch defers foreign keys, so the rate can come before its asset;
        // its own trigger then takes it for a price.
        let applied = sync
            .apply_remote_events_lww_batch(vec![
                (
                    SyncEntity::Quote,
                    "batch-fx-q".into(),
                    SyncOperation::Create,
                    "batch-fx-q-event".into(),
                    "2026-02-12T00:00:00Z".into(),
                    1,
                    serde_json::json!({"id": "batch-fx-q", "asset_id": "batch-fx", "day": "2025-01-03",
                        "timestamp": "2025-01-03T12:00:00Z", "source": "MANUAL", "close": "1.5",
                        "currency": "USD", "created_at": "2025-01-03T12:00:00Z"}),
                ),
                (
                    SyncEntity::Asset,
                    "batch-fx".into(),
                    SyncOperation::Create,
                    "batch-fx-asset-event".into(),
                    "2026-02-12T00:00:00Z".into(),
                    2,
                    serde_json::json!({"id": "batch-fx", "kind": "FX", "instrument_type": "FX",
                        "instrument_symbol": "EUR", "is_active": 1, "quote_mode": "MARKET",
                        "quote_ccy": "USD", "created_at": "2025-01-03T12:00:00Z",
                        "updated_at": "2025-01-03T12:00:00Z"}),
                ),
            ])
            .await
            .unwrap();
        assert_eq!(applied, 2);
        assert_eq!(dirty(&db, "fx:batch-fx").as_deref(), Some("2025-01-03"));
    }

    #[tokio::test]
    async fn an_fx_asset_multiplier_edit_marks_its_holders_only() {
        let db = setup();
        fx_pair(&db);
        consume_all(&db).await;
        // Rates do not read the multiplier: only a pair or kind change marks
        // every conversion.
        sql(
            &db,
            "UPDATE assets SET metadata = '{\"contractMultiplier\": 10}' WHERE id = 'fx-eur'",
        );
        assert_eq!(dirty(&db, "a:fx-eur").as_deref(), Some("0001-01-01"));
        assert_eq!(dirty(&db, "@all"), None);
    }

    #[tokio::test]
    async fn a_policy_setting_deleted_or_renamed_marks_everything() {
        let db = setup();
        sql(
            &db,
            "INSERT INTO app_settings (setting_key, setting_value) \
             VALUES ('base_currency', 'EUR'), ('timezone', 'America/Toronto'), ('unused', 'UTC')",
        );
        for change in [
            "DELETE FROM app_settings WHERE setting_key = 'base_currency'",
            "DELETE FROM app_settings WHERE setting_key = 'timezone'",
            // The value stays; which key holds it changes.
            "UPDATE app_settings SET setting_key = 'timezone' WHERE setting_key = 'unused'",
            "UPDATE app_settings SET setting_key = 'unused' WHERE setting_key = 'timezone'",
        ] {
            consume_all(&db).await;
            sql(&db, change);
            assert_eq!(
                dirty(&db, "@all").as_deref(),
                Some("0001-01-01"),
                "{change}"
            );
        }
    }

    #[tokio::test]
    async fn a_snapshot_position_moved_to_another_snapshot_marks_both() {
        let db = setup();
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut old = snapshot(2, "10");
        old.source = SnapshotSource::ManualEntry;
        let old_id = old.id.clone();
        let mut new = snapshot(5, "0");
        new.positions.clear();
        new.source = SnapshotSource::ManualEntry;
        let new_id = new.id.clone();
        snapshots.save_snapshots(&[old, new]).await.unwrap();
        consume_all(&db).await;
        sql(
            &db,
            &format!(
                "UPDATE snapshot_positions SET snapshot_id = '{new_id}' WHERE snapshot_id = '{old_id}'"
            ),
        );
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-02"));
    }

    /// Rules §5, mechanically: every column the engine reads (the
    /// coordinator's `facts::raw_*` converters, the FX repository's pair, the
    /// policy settings) and every insert and delete of a fact leaves the
    /// marker the table states, with its earliest day. A column the engine
    /// starts reading belongs on this list.
    #[tokio::test]
    async fn every_fact_the_engine_reads_marks_when_it_changes() {
        const G: &str = "0001-01-01";
        let db = setup();
        sql(
            &db,
            "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
             created_at, updated_at, tracking_mode, is_archived) \
             VALUES ('acc2', 'Other', 'SECURITIES', 'USD', 0, 1, datetime('now'), datetime('now'), \
             'HOLDINGS', 0)",
        );
        sql(
            &db,
            "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, updated_at) \
             VALUES ('OTHER', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), datetime('now'))",
        );
        fx_pair(&db);
        sql(
            &db,
            "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, timestamp) \
             VALUES ('q-aapl', 'AAPL', '2025-01-03', 'MANUAL', '100', 'USD', datetime('now'), \
             '2025-01-03T00:00:00Z')",
        );
        let snapshots = SnapshotRepository::new(db.pool.clone(), db.writer.clone());
        let mut manual = snapshot(3, "10");
        manual.source = SnapshotSource::ManualEntry;
        let snapshot_id = manual.id.clone();
        snapshots.save_snapshots(&[manual]).await.unwrap();
        sql(
            &db,
            "INSERT INTO app_settings (setting_key, setting_value) \
             VALUES ('base_currency', 'USD'), ('timezone', 'UTC')",
        );

        let account = |set: &str| format!("UPDATE accounts SET {set} WHERE id = 'acc1'");
        let accounting = |key: &str, value: &str| {
            account(&format!(
                "meta = '{{\"accounting\":{{\"{key}\":\"{value}\"}}}}'"
            ))
        };
        let asset = |set: &str| format!("UPDATE assets SET {set} WHERE id = 'AAPL'");
        let fx = |set: &str| format!("UPDATE assets SET {set} WHERE id = 'fx-eur'");
        let activity = |set: &str| format!("UPDATE activities SET {set} WHERE id = 'sell-1'");
        let quote = |set: &str| format!("UPDATE quotes SET {set} WHERE id = 'q-aapl'");
        let observed =
            |set: &str| format!("UPDATE holdings_snapshots SET {set} WHERE id = '{snapshot_id}'");
        let setting = |key: &str, value: &str| {
            format!("UPDATE app_settings SET setting_value = '{value}' WHERE setting_key = '{key}'")
        };
        // Each change, in order, and the markers it must leave.
        let acc1 = vec![("acc1", G)];
        let aapl = vec![("a:AAPL", G)];
        let all = vec![("@all", G)];
        let mut changes: Vec<(String, Vec<(&str, &str)>)> = vec![
            (account("currency = 'CAD'"), acc1.clone()),
            (account("account_type = 'CASH'"), acc1.clone()),
            (account("tracking_mode = 'HOLDINGS'"), acc1.clone()),
            (account("is_archived = 1"), acc1.clone()),
            (accounting("costBasisMethod", "AVERAGE_COST"), acc1.clone()),
            (accounting("costBasisProfile", "CANADA_ACB"), acc1.clone()),
            (accounting("poolingScope", "PER_ACCOUNT"), acc1.clone()),
            (
                accounting("lotSelectionStrategy", "LOWEST_COST"),
                acc1.clone(),
            ),
            (asset("kind = 'PROPERTY'"), aapl.clone()),
            (asset("quote_ccy = 'CAD'"), aapl.clone()),
            (asset("instrument_type = 'EQUITY'"), aapl.clone()),
            (
                asset("metadata = '{\"contractMultiplier\": 10}'"),
                aapl.clone(),
            ),
            (
                asset("metadata = '{\"contractMultiplier\": 10, \"option\": {}}'"),
                aapl.clone(),
            ),
            (fx("instrument_symbol = 'GBP'"), all.clone()),
            (fx("quote_ccy = 'CAD'"), all.clone()),
            (
                quote("asset_id = 'OTHER'"),
                vec![("q:AAPL", "2025-01-03"), ("q:OTHER", "2025-01-03")],
            ),
            (quote("day = '2025-01-02'"), vec![("q:OTHER", "2025-01-02")]),
            (
                quote("timestamp = '2025-01-01T00:00:00Z'"),
                vec![("q:OTHER", "2025-01-01")],
            ),
            (quote("close = '101'"), vec![("q:OTHER", "2025-01-01")]),
            (quote("currency = 'CAD'"), vec![("q:OTHER", "2025-01-01")]),
            (quote("source = 'YAHOO'"), vec![("q:OTHER", "2025-01-01")]),
            (
                observed("account_id = 'acc2'"),
                vec![("acc1", "2025-01-03"), ("acc2", "2025-01-03")],
            ),
            (
                observed("snapshot_date = '2025-01-02'"),
                vec![("acc2", "2025-01-02")],
            ),
            (observed("positions = '{}'"), vec![("acc2", "2025-01-02")]),
            (
                observed("cash_balances = '{\"USD\": \"1\"}'"),
                vec![("acc2", "2025-01-02")],
            ),
            (observed("cost_basis = '1'"), vec![("acc2", "2025-01-02")]),
            (
                observed("net_contribution = '1'"),
                vec![("acc2", "2025-01-02")],
            ),
            (
                observed("net_contribution_base = '1'"),
                vec![("acc2", "2025-01-02")],
            ),
            (
                observed("cash_total_account_currency = '1'"),
                vec![("acc2", "2025-01-02")],
            ),
            (
                observed("cash_total_base_currency = '1'"),
                vec![("acc2", "2025-01-02")],
            ),
            (
                observed("source = 'BROKER_IMPORTED'"),
                vec![("acc2", "2025-01-02")],
            ),
            (setting("base_currency", "EUR"), all.clone()),
            (setting("timezone", "Europe/Paris"), all.clone()),
            (fx("kind = 'INVESTMENT'"), all.clone()),
            // sell-1 is dated 2025-01-05: its account is dirty from the day
            // before, until its date moves.
            (
                activity("account_id = 'acc2'"),
                vec![("acc1", "2025-01-04"), ("acc2", "2025-01-04")],
            ),
        ];
        for set in [
            "asset_id = 'AAPL'",
            "activity_type = 'BUY'",
            "activity_type_override = 'SELL'",
            "subtype = 'DRIP'",
            "status = 'PENDING'",
            "activity_date = '2025-01-06T00:00:00Z'",
        ] {
            changes.push((activity(set), vec![("acc2", "2025-01-04")]));
        }
        for set in [
            "quantity = '2'",
            "unit_price = '3'",
            "amount = '6'",
            "fee = '1'",
            "tax = '1'",
            "currency = 'CAD'",
            "fx_rate = '1.3'",
            "source_group_id = 'g'",
            "metadata = '{\"flow\": {\"is_external\": true}}'",
            "source_system = 'BROKER'",
            "is_user_modified = 1",
            "created_at = '2025-01-01T00:00:00'",
            "updated_at = '2025-01-02T00:00:00'",
        ] {
            changes.push((activity(set), vec![("acc2", "2025-01-05")]));
        }
        changes.extend([
            (
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, \
                 created_at, updated_at, tracking_mode, is_archived) \
                 VALUES ('acc3', 'New', 'SECURITIES', 'USD', 0, 1, datetime('now'), \
                 datetime('now'), 'TRANSACTIONS', 0)"
                    .to_string(),
                vec![("acc3", G)],
            ),
            (
                "INSERT INTO assets (id, kind, is_active, quote_mode, quote_ccy, created_at, \
                 updated_at) VALUES ('NEW', 'INVESTMENT', 1, 'MARKET', 'USD', datetime('now'), \
                 datetime('now'))"
                    .to_string(),
                vec![("a:NEW", G)],
            ),
            (
                "INSERT INTO activities (id, account_id, activity_type, status, activity_date, \
                 currency, is_user_modified, needs_review, created_at, updated_at) \
                 VALUES ('dep-1', 'acc1', 'DEPOSIT', 'POSTED', '2025-01-07T00:00:00Z', 'USD', 0, 0, \
                 datetime('now'), datetime('now'))"
                    .to_string(),
                vec![("acc1", "2025-01-06")],
            ),
            (
                "INSERT INTO quotes (id, asset_id, day, source, close, currency, created_at, \
                 timestamp) VALUES ('q-new', 'NEW', '2025-01-04', 'MANUAL', '5', 'USD', \
                 datetime('now'), '2025-01-04T00:00:00Z')"
                    .to_string(),
                vec![("q:NEW", "2025-01-04")],
            ),
            (
                "DELETE FROM quotes WHERE id = 'q-new'".to_string(),
                vec![("q:NEW", "2025-01-04")],
            ),
            (
                "DELETE FROM activities WHERE id = 'dep-1'".to_string(),
                vec![("acc1", "2025-01-06")],
            ),
            (
                format!("DELETE FROM holdings_snapshots WHERE id = '{snapshot_id}'"),
                vec![("acc2", "2025-01-02")],
            ),
            (
                "DELETE FROM assets WHERE id = 'NEW'".to_string(),
                vec![("a:NEW", G)],
            ),
        ]);
        for (change, markers) in &changes {
            consume_all(&db).await;
            sql(&db, change);
            for (scope, day) in markers {
                assert_eq!(
                    dirty(&db, scope).as_deref(),
                    Some(*day),
                    "{scope} after: {change}"
                );
            }
        }
        let mut inserted = snapshot(4, "5");
        inserted.source = SnapshotSource::ManualEntry;
        consume_all(&db).await;
        snapshots.save_snapshots(&[inserted]).await.unwrap();
        assert_eq!(dirty(&db, "acc1").as_deref(), Some("2025-01-04"));
    }
}
