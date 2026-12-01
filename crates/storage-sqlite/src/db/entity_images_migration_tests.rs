//! The `entity_images` migration, run on the real schema that precedes it.

use diesel::migration::MigrationSource;
use diesel::prelude::*;
use diesel::sqlite::Sqlite;
use diesel_migrations::MigrationHarness;

use super::*;

const VERSION: &str = "20261129000002";

/// A database migrated up to, but not including, the `entity_images` migration.
fn database_before_move(dir: &TestDir, name: &str) -> SqliteConnection {
    let path = dir.path().join(name);
    let mut conn = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    diesel::migration::MigrationConnection::setup(&mut conn).unwrap();
    let migrations =
        <EmbeddedMigrations as MigrationSource<Sqlite>>::migrations(&MIGRATIONS).unwrap();
    for migration in migrations
        .iter()
        .filter(|migration| migration.name().version().to_string().as_str() < VERSION)
    {
        conn.run_migration(migration.as_ref()).unwrap();
    }
    conn
}

fn run_move(conn: &mut SqliteConnection) {
    let migrations =
        <EmbeddedMigrations as MigrationSource<Sqlite>>::migrations(&MIGRATIONS).unwrap();
    let migration = migrations
        .iter()
        .find(|migration| migration.name().version().to_string() == VERSION)
        .expect("entity_images migration");
    conn.run_migration(migration.as_ref()).unwrap();
}

/// Assets with logos (one with a colon in its id), their sync clocks, a clock
/// for another entity, and the table-state row.
fn seed_asset_logos(conn: &mut SqliteConnection) {
    let large = "Q".repeat(204_800);
    conn.batch_execute(&format!(
        "INSERT INTO assets (id, kind, name, display_code, is_active, quote_mode, quote_ccy, instrument_symbol, created_at, updated_at) VALUES
            ('asset-a', 'INVESTMENT', 'A', 'AAA', 1, 'MANUAL', 'USD', 'AAA', 't', 't'),
            ('SEC:BBB:XNAS', 'INVESTMENT', 'B', 'BBB', 1, 'MANUAL', 'USD', 'BBB', 't', 't');
         INSERT INTO asset_logos (asset_id, mime_type, data, sha256, width, height, created_at, updated_at) VALUES
            ('asset-a', 'image/png', 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'sha-a', 1, 1, '2026-09-02T00:00:00+00:00', '2026-09-03T00:00:00+00:00'),
            ('SEC:BBB:XNAS', 'image/png', '{large}', 'sha-b', 256, 128, '2026-10-01T00:00:00+00:00', '2026-10-02T00:00:00+00:00');
         INSERT INTO sync_entity_metadata (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq) VALUES
            ('asset_logo', 'asset-a', 'evt-a', '2026-09-03T00:00:00Z', 'update', 4),
            ('asset_logo', 'deleted-asset', 'evt-d', '2026-09-04T00:00:00Z', 'delete', 5),
            ('asset', 'asset-a', 'evt-asset', '2026-09-01T00:00:00Z', 'create', 1);
         INSERT OR REPLACE INTO sync_table_state (table_name, enabled, last_incremental_apply_at)
            VALUES ('asset_logos', 1, '2026-09-03T00:00:00Z');"
    ))
    .unwrap();
}

#[derive(QueryableByName, Debug, PartialEq)]
struct ImageRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    entity_type: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    entity_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    role: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    mime_type: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    data: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    sha256: String,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    width: i32,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    height: i32,
    #[diesel(sql_type = diesel::sql_types::Text)]
    created_at: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    updated_at: String,
}

#[derive(QueryableByName, Debug, PartialEq)]
struct ClockRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    entity: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    entity_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    last_event_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    last_client_timestamp: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    last_op: String,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    last_seq: i64,
}

#[derive(QueryableByName)]
struct Name {
    #[diesel(sql_type = diesel::sql_types::Text)]
    name: String,
}

#[derive(QueryableByName, Debug, PartialEq)]
struct AssetLogoRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    asset_id: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    mime_type: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    data: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    sha256: String,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    width: i32,
    #[diesel(sql_type = diesel::sql_types::Integer)]
    height: i32,
    #[diesel(sql_type = diesel::sql_types::Text)]
    created_at: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    updated_at: String,
}

fn asset_logos(conn: &mut SqliteConnection) -> Vec<AssetLogoRow> {
    diesel::sql_query("SELECT * FROM asset_logos ORDER BY asset_id")
        .load(conn)
        .unwrap()
}

fn images(conn: &mut SqliteConnection) -> Vec<ImageRow> {
    diesel::sql_query("SELECT * FROM entity_images ORDER BY id")
        .load(conn)
        .unwrap()
}

fn clocks(conn: &mut SqliteConnection) -> Vec<ClockRow> {
    diesel::sql_query(
        "SELECT entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq
         FROM sync_entity_metadata ORDER BY entity, entity_id",
    )
    .load(conn)
    .unwrap()
}

fn names(conn: &mut SqliteConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<Name>(conn)
        .unwrap()
        .into_iter()
        .map(|row| row.name)
        .collect()
}

#[test]
fn asset_logos_move_byte_for_byte_and_the_old_table_is_dropped() {
    let dir = TestDir::new();
    let mut conn = database_before_move(&dir, "app.db");
    seed_asset_logos(&mut conn);
    let before = asset_logos(&mut conn);
    assert_eq!(before.len(), 2);

    run_move(&mut conn);

    let moved = images(&mut conn);
    assert_eq!(moved.len(), before.len());
    for logo in before {
        let row = moved
            .iter()
            .find(|row| row.entity_id == logo.asset_id)
            .expect("moved row");
        assert_eq!(row.id, format!("asset:{}:logo", logo.asset_id));
        assert_eq!(
            (row.entity_type.as_str(), row.role.as_str()),
            ("asset", "logo")
        );
        assert_eq!(row.mime_type, logo.mime_type);
        assert_eq!(row.data, logo.data, "bytes unchanged for {}", logo.asset_id);
        assert_eq!(row.sha256, logo.sha256);
        assert_eq!((row.width, row.height), (logo.width, logo.height));
        assert_eq!(
            (&row.created_at, &row.updated_at),
            (&logo.created_at, &logo.updated_at)
        );
    }
    // An asset id with a colon moves like any other.
    assert!(moved.iter().any(|row| row.id == "asset:SEC:BBB:XNAS:logo"));

    assert!(names(
        &mut conn,
        "SELECT name FROM sqlite_schema WHERE name = 'asset_logos'"
    )
    .is_empty());
    assert_eq!(
        names(
            &mut conn,
            "SELECT table_name AS name FROM sync_table_state WHERE table_name IN ('asset_logos', 'entity_images')"
        ),
        ["entity_images"]
    );
}

#[test]
fn asset_logo_clocks_are_rekeyed_to_the_moved_rows() {
    let dir = TestDir::new();
    let mut conn = database_before_move(&dir, "app.db");
    seed_asset_logos(&mut conn);
    run_move(&mut conn);

    let rekeyed: Vec<_> = clocks(&mut conn)
        .into_iter()
        .map(|c| {
            (
                c.entity,
                c.entity_id,
                c.last_event_id,
                c.last_client_timestamp,
                c.last_op,
                c.last_seq,
            )
        })
        .collect();
    assert_eq!(
        rekeyed,
        [
            (
                "asset".into(),
                "asset-a".into(),
                "evt-asset".into(),
                "2026-09-01T00:00:00Z".into(),
                "create".into(),
                1
            ),
            (
                "entity_image".into(),
                "asset:asset-a:logo".into(),
                "evt-a".into(),
                "2026-09-03T00:00:00Z".into(),
                "update".into(),
                4
            ),
            // A delete clock is kept too, so a stale legacy create loses to it.
            (
                "entity_image".into(),
                "asset:deleted-asset:logo".into(),
                "evt-d".into(),
                "2026-09-04T00:00:00Z".into(),
                "delete".into(),
                5
            ),
        ]
    );
}

#[test]
fn two_devices_that_migrate_separately_end_with_the_same_rows_and_clocks() {
    let dir = TestDir::new();
    let mut first = database_before_move(&dir, "first.db");
    let mut second = database_before_move(&dir, "second.db");
    seed_asset_logos(&mut first);
    seed_asset_logos(&mut second);
    run_move(&mut first);
    run_move(&mut second);
    assert_eq!(images(&mut first), images(&mut second));
    assert_eq!(clocks(&mut first), clocks(&mut second));
}

#[test]
fn rollback_restores_asset_logos_and_their_clocks() {
    let dir = TestDir::new();
    let mut conn = database_before_move(&dir, "app.db");
    seed_asset_logos(&mut conn);
    let before = asset_logos(&mut conn);
    let clocks_before = clocks(&mut conn);
    run_move(&mut conn);

    conn.batch_execute(include_str!(
        "../../migrations/2026-11-29-000002_entity_images/down.sql"
    ))
    .unwrap();
    assert_eq!(asset_logos(&mut conn), before);
    assert_eq!(clocks(&mut conn), clocks_before);
    assert!(names(
        &mut conn,
        "SELECT name FROM sqlite_schema WHERE name LIKE 'entity_images%'"
    )
    .is_empty());
}

/// A table rebuild in a later migration drops that table's triggers silently;
/// this runs on the whole migration chain, so such a rebuild fails here.
#[test]
fn every_owner_table_has_its_image_delete_trigger_after_all_migrations() {
    std::env::set_var("CONNECT_API_URL", "http://test.local");
    let dir = TestDir::new();
    let db_path = dir.path().join("app.db").to_string_lossy().to_string();
    run_migrations(&db_path).unwrap();
    let mut conn = SqliteConnection::establish(&db_path).unwrap();
    let triggers = names(
        &mut conn,
        "SELECT name || ' ON ' || tbl_name AS name FROM sqlite_schema
         WHERE type = 'trigger' AND name LIKE 'entity_images_%' ORDER BY name",
    );
    assert_eq!(
        triggers,
        [
            "entity_images_account_delete ON accounts",
            "entity_images_asset_delete ON assets",
            "entity_images_goal_delete ON goals",
            "entity_images_payee_delete ON spending_payees",
            "entity_images_platform_delete ON platforms",
        ]
    );
}

/// Rolling back payee logos removes them, and only them: an app before them has
/// no owner for them, but would still export their bytes.
#[test]
fn rollback_of_payee_logos_removes_only_payee_images() {
    std::env::set_var("CONNECT_API_URL", "http://test.local");
    let dir = TestDir::new();
    let db_path = dir.path().join("app.db").to_string_lossy().to_string();
    run_migrations(&db_path).unwrap();
    let mut conn = SqliteConnection::establish(&db_path).unwrap();
    conn.batch_execute(
        "INSERT INTO entity_images VALUES
            ('payee:p-1:logo', 'payee', 'p-1', 'logo', 'image/png', 'P', 'sha', 1, 1, 't', 't'),
            ('account:a-1:logo', 'account', 'a-1', 'logo', 'image/png', 'A', 'sha', 1, 1, 't', 't');",
    )
    .unwrap();

    conn.batch_execute(include_str!(
        "../../migrations/2026-11-29-000004_payee_images/down.sql"
    ))
    .unwrap();
    assert_eq!(
        names(&mut conn, "SELECT id AS name FROM entity_images"),
        ["account:a-1:logo"]
    );
    assert!(names(
        &mut conn,
        "SELECT name FROM sqlite_schema WHERE name = 'entity_images_payee_delete'"
    )
    .is_empty());
}
