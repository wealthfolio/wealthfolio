use super::*;
use diesel::RunQueryDsl;

// Leave the two fixture migrations pending, independently of later migrations.
fn older_database(encrypted: bool) -> (TestDir, DbAccess, DatabaseOwner) {
    let root = TestDir::new();
    let path = root.path().join("app.db");
    let access = DbAccess::new(
        path.to_str().unwrap(),
        encrypted.then(|| Arc::new(DbEncryptionKey::generate())),
    );
    let owner = DatabaseOwner::acquire(access.path()).unwrap();
    access.prepare().unwrap();
    access.run_migrations().unwrap();
    // Back to the schema before the asset logo move, with the move and one
    // earlier migration pending.
    access.connect_rusqlite().unwrap().execute_batch(&format!(
        "{}
         DELETE FROM __diesel_schema_migrations
         WHERE version IN ('20260814000001', '20261129000002');
         INSERT INTO app_settings(setting_key, setting_value) VALUES ('migration_test', 'original');",
        include_str!("../../migrations/2026-11-29-000002_entity_images/down.sql")
    ))
    .unwrap();
    assert_eq!(pending(&access), 2);
    (root, access, owner)
}

fn pending(access: &DbAccess) -> usize {
    access
        .connect()
        .unwrap()
        .pending_migrations(MIGRATIONS)
        .unwrap()
        .len()
}

fn listed(root: &TestDir, access: &DbAccess) -> Vec<snapshots::Snapshot> {
    snapshots::list(root.path().to_str().unwrap(), access.key().cloned()).unwrap()
}

fn snapshot_access(root: &TestDir, access: &DbAccess, name: &str) -> DbAccess {
    DbAccess::new(
        root.path().join("backups").join(name).to_str().unwrap(),
        access.key().cloned(),
    )
}

fn upgrade(root: &TestDir, access: &DbAccess, owner: &DatabaseOwner) -> Result<()> {
    access.run_migrations_with_backup(root.path().to_str().unwrap(), owner)
}

#[test]
fn fresh_current_and_scratch_databases_do_not_create_backups() {
    for encrypted in [false, true] {
        let root = TestDir::new();
        let access = DbAccess::new(
            root.path().join("app.db").to_str().unwrap(),
            encrypted.then(|| Arc::new(DbEncryptionKey::generate())),
        );
        let owner = DatabaseOwner::acquire(access.path()).unwrap();
        access.prepare().unwrap();
        upgrade(&root, &access, &owner).unwrap();
        assert_eq!(pending(&access), 0);
        // Even zero free space must not block a current database.
        space::with_available(0, || upgrade(&root, &access, &owner)).unwrap();
        let scratch = DbAccess::plaintext(root.path().join("reference.db").to_str().unwrap());
        scratch.run_migrations().unwrap();
        assert!(!root.path().join("backups").exists());
    }
}

#[test]
fn one_verified_snapshot_preserves_original_schema_and_committed_wal_data() {
    for encrypted in [false, true] {
        let (root, access, owner) = older_database(encrypted);
        let writer = access.connect_rusqlite().unwrap();
        writer.execute_batch("PRAGMA wal_autocheckpoint=0;
            UPDATE app_settings SET setting_value='committed in WAL' WHERE setting_key='migration_test';").unwrap();
        assert!(
            fs::metadata(format!("{}-wal", access.path()))
                .unwrap()
                .len()
                > 32
        );
        let start = std::time::Instant::now();
        upgrade(&root, &access, &owner).unwrap();
        eprintln!(
            "two-migration upgrade + snapshot (encrypted={encrypted}): {:?}",
            start.elapsed()
        );
        assert_eq!(pending(&access), 0);
        let snapshots = listed(&root, &access);
        assert_eq!(snapshots.len(), 1);
        assert_eq!(
            snapshots[0].protection,
            if encrypted {
                "encrypted"
            } else {
                "unencrypted"
            }
        );
        assert!(matches!(
            snapshots[0].reason,
            snapshots::SnapshotReason::BeforeMigration
        ));
        assert!(is_valid_backup_filename(&snapshots[0].filename));
        let backup = snapshot_access(&root, &access, &snapshots[0].filename);
        assert_eq!(pending(&backup), 2);
        let conn = backup.connect_rusqlite().unwrap();
        maintenance::integrity_check(&conn).unwrap();
        if encrypted {
            maintenance::cipher_integrity_check(&conn).unwrap();
        }
        let value: String = conn
            .query_row(
                "SELECT setting_value FROM app_settings WHERE setting_key='migration_test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "committed in WAL");
        let images: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='entity_images')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!images);
        drop(conn);
        drop(writer);
        upgrade(&root, &access, &owner).unwrap();
        assert_eq!(listed(&root, &access).len(), 1);
    }
}

#[test]
fn failed_batch_retries_reuse_the_original_backup() {
    let (root, access, owner) = older_database(false);
    access
        .connect_rusqlite()
        .unwrap()
        .execute_batch("CREATE TABLE entity_images(conflict TEXT);")
        .unwrap();
    let error = upgrade(&root, &access, &owner).unwrap_err().to_string();
    assert_eq!(pending(&access), 1, "the first migration committed");
    let first = listed(&root, &access).remove(0);
    let original = snapshot_access(&root, &access, &first.filename);
    assert!(error.contains(original.path()), "{error}");
    let original_bytes = fs::read(original.path()).unwrap();
    assert_eq!(pending(&original), 2);
    for _ in 0..2 {
        let error = upgrade(&root, &access, &owner).unwrap_err().to_string();
        assert!(error.contains(original.path()), "{error}");
    }
    let all = listed(&root, &access);
    assert_eq!(all.len(), 1, "retries must not write another backup");
    assert_eq!(all[0].filename, first.filename);
    assert_eq!(fs::read(original.path()).unwrap(), original_bytes);
}

#[test]
fn a_later_batch_gets_its_own_backup() {
    let (root, access, owner) = older_database(false);
    // An earlier release knew only the first pending migration.
    access
        .connect_rusqlite()
        .unwrap()
        .execute_batch("INSERT INTO __diesel_schema_migrations(version) VALUES ('20261129000002');")
        .unwrap();
    upgrade(&root, &access, &owner).unwrap();
    let earlier = listed(&root, &access).remove(0).filename;
    access
        .connect_rusqlite()
        .unwrap()
        .execute_batch("DELETE FROM __diesel_schema_migrations WHERE version = '20261129000002';")
        .unwrap();
    upgrade(&root, &access, &owner).unwrap();
    assert_eq!(pending(&access), 0);
    let all = listed(&root, &access);
    assert_eq!(all.len(), 2);
    let later = all.iter().find(|entry| entry.filename != earlier).unwrap();
    assert!(matches!(
        later.reason,
        snapshots::SnapshotReason::BeforeMigration
    ));
    assert_eq!(
        pending(&snapshot_access(&root, &access, &later.filename)),
        1
    );
}

#[test]
fn another_database_sharing_the_backup_root_gets_its_own_backup() {
    // Desktop keeps backups in app data even when DATABASE_URL points elsewhere.
    let (root, first, first_owner) = older_database(false);
    let (_other_root, second, second_owner) = older_database(false);
    upgrade(&root, &first, &first_owner).unwrap();
    upgrade(&root, &second, &second_owner).unwrap();
    assert_eq!(listed(&root, &first).len(), 2);
}

// Zero the page type of one user table's root page. The schema and migration
// history still read; only an integrity check finds the damage.
fn damage_a_table_page(path: &Path) {
    let (root_page, page_size): (u32, u32) = rusqlite::Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT rootpage, (SELECT page_size FROM pragma_page_size())
             FROM sqlite_schema WHERE name = 'app_settings'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let mut bytes = fs::read(path).unwrap();
    bytes[(root_page as usize - 1) * page_size as usize] = 0;
    fs::write(path, bytes).unwrap();
}

#[test]
fn an_unreadable_batch_backup_is_replaced_before_retrying() {
    let damages: [fn(&Path); 3] = [
        |path| fs::write(path, b"damaged snapshot").unwrap(),
        // SQLite opens an empty file as an empty database.
        |path| fs::write(path, b"").unwrap(),
        damage_a_table_page,
    ];
    for damage in damages {
        let (root, access, owner) = older_database(false);
        access
            .connect_rusqlite()
            .unwrap()
            .execute_batch("CREATE TABLE entity_images(conflict TEXT);")
            .unwrap();
        assert!(upgrade(&root, &access, &owner).is_err());
        let damaged = listed(&root, &access).remove(0).filename;
        damage(&root.path().join("backups").join(&damaged));
        let error = upgrade(&root, &access, &owner).unwrap_err().to_string();
        assert!(!error.contains(&damaged), "{error}");
        let fresh = listed(&root, &access)
            .into_iter()
            .find(|entry| entry.filename != damaged)
            .unwrap();
        assert!(error.contains(&fresh.filename), "{error}");
        assert_eq!(
            pending(&snapshot_access(&root, &access, &fresh.filename)),
            1
        );
    }
}

#[test]
fn reuse_follows_the_resolved_database_and_its_key() {
    let (root, access, owner) = older_database(true);
    access
        .connect_rusqlite()
        .unwrap()
        .execute_batch("CREATE TABLE entity_images(conflict TEXT);")
        .unwrap();
    assert!(upgrade(&root, &access, &owner).is_err());
    let original = listed(&root, &access).remove(0).filename;
    // Another spelling of the same file reuses its backup.
    let alias = DbAccess::new(
        root.path().join(".").join("app.db").to_str().unwrap(),
        access.key().cloned(),
    );
    let error = upgrade(&root, &alias, &owner).unwrap_err().to_string();
    assert!(error.contains(&original), "{error}");
    assert_eq!(listed(&root, &access).len(), 1);
    // A plaintext file under the encrypted database's backup name is skipped.
    let (_plain_root, plain, _plain_owner) = older_database(false);
    plain
        .connect_rusqlite()
        .unwrap()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    fs::copy(plain.path(), root.path().join("backups").join(&original)).unwrap();
    let error = upgrade(&root, &access, &owner).unwrap_err().to_string();
    assert!(!error.contains(&original), "{error}");
    assert_eq!(
        fs::read_dir(root.path().join("backups")).unwrap().count(),
        2
    );
}

#[test]
fn backup_preflight_copy_and_verification_failures_prevent_migrations() {
    let (root, access, owner) = older_database(false);
    let error = space::with_available(0, || upgrade(&root, &access, &owner))
        .unwrap_err()
        .to_string();
    assert!(error.contains("Not enough free space"), "{error}");
    assert_eq!(pending(&access), 2);
    assert!(listed(&root, &access).is_empty());

    fs::remove_dir(root.path().join("backups")).unwrap();
    fs::write(root.path().join("backups"), b"cannot write a snapshot here").unwrap();
    assert!(upgrade(&root, &access, &owner).is_err());
    assert_eq!(pending(&access), 2);
    fs::remove_file(root.path().join("backups")).unwrap();

    snapshots::CORRUPT_CANDIDATE.with(|value| value.set(true));
    assert!(upgrade(&root, &access, &owner).is_err());
    assert_eq!(pending(&access), 2);
    assert!(listed(&root, &access).is_empty());
    assert_eq!(
        fs::read_dir(root.path().join("backups")).unwrap().count(),
        0
    );
}

#[test]
fn missing_or_unreadable_history_is_not_treated_as_a_fresh_database() {
    for history in [
        "",
        "CREATE TABLE __diesel_schema_migrations (invalid TEXT);",
    ] {
        let root = TestDir::new();
        let access = DbAccess::plaintext(root.path().join("app.db").to_str().unwrap());
        let owner = DatabaseOwner::acquire(access.path()).unwrap();
        let conn = access.connect_rusqlite().unwrap();
        conn.execute_batch("CREATE TABLE user_data (id INTEGER);")
            .unwrap();
        conn.execute_batch(history).unwrap();
        let before: i64 = conn
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        let error = upgrade(&root, &access, &owner).unwrap_err().to_string();
        assert!(error.contains("Cannot read migration history"), "{error}");
        let after: i64 = conn
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(before, after, "Diesel must not create missing history");
        assert!(!root.path().join("backups").exists());
    }
}

#[test]
fn ownership_is_checked_before_opening_the_database() {
    let root = TestDir::new();
    let access = DbAccess::plaintext(root.path().join("app.db").to_str().unwrap());
    let owner = DatabaseOwner::acquire(root.path().join("other.db").to_str().unwrap()).unwrap();
    assert!(upgrade(&root, &access, &owner).is_err());
    assert!(!Path::new(access.path()).exists());
}

#[test]
fn migrations_use_full_and_pooled_connections_use_normal() {
    let (root, access, owner) = older_database(false);
    access
        .connect_rusqlite()
        .unwrap()
        .execute_batch(
            "CREATE TABLE observed_sync(value INTEGER);
         CREATE TRIGGER migration_sync AFTER INSERT ON __diesel_schema_migrations BEGIN
             INSERT INTO observed_sync SELECT synchronous FROM pragma_synchronous;
         END;",
        )
        .unwrap();
    upgrade(&root, &access, &owner).unwrap();
    let conn = access.connect_rusqlite().unwrap();
    let observed: Vec<i64> = conn
        .prepare("SELECT value FROM observed_sync")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(observed, [2, 2]);
    #[derive(diesel::QueryableByName)]
    struct Sync {
        #[diesel(sql_type = diesel::sql_types::Integer)]
        synchronous: i32,
    }
    let pool = access.create_pool_with_owner(Arc::new(owner)).unwrap();
    let value: Sync = diesel::sql_query("PRAGMA synchronous")
        .get_result(&mut pool.get().unwrap())
        .unwrap();
    assert_eq!(value.synchronous, 1);
}

#[test]
fn migration_temp_storage_preserves_encryption_and_mobile_policy() {
    for encrypted in [false, true] {
        let (root, access, owner) = older_database(encrypted);
        access
            .connect_rusqlite()
            .unwrap()
            .execute_batch(
                "CREATE TABLE observed_temp_store(value INTEGER);
                 CREATE TRIGGER migration_temp_store AFTER INSERT ON __diesel_schema_migrations BEGIN
                     INSERT INTO observed_temp_store SELECT temp_store FROM pragma_temp_store;
                 END;",
            )
            .unwrap();
        upgrade(&root, &access, &owner).unwrap();
        let conn = access.connect_rusqlite().unwrap();
        let observed: Vec<i64> = conn
            .prepare("SELECT value FROM observed_temp_store")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();

        // Observe the real Diesel migration connection, not a freshly opened
        // connection whose default PRAGMAs could hide a policy regression.
        if encrypted {
            assert_eq!(observed, [2, 2], "encrypted migrations must keep MEMORY");
        } else {
            #[cfg(any(target_os = "android", target_os = "ios"))]
            assert_eq!(observed, [2, 2], "mobile migrations must keep MEMORY");
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            assert_eq!(
                observed,
                [1, 1],
                "plaintext desktop/server migrations use FILE"
            );
        }
    }
}

#[test]
fn overridden_database_path_uses_and_cleans_the_explicit_backup_root() {
    let (database_root, access, owner) = older_database(false);
    let app_data = TestDir::new();
    let staging = app_data.path().join("backups/.snapshot-abandoned");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("candidate.db"), b"incomplete").unwrap();
    upgrade(&app_data, &access, &owner).unwrap();
    let before = listed(&app_data, &access).remove(0).filename;
    purge_scratch_dir(Path::new(access.path()), app_data.path());
    assert!(!staging.exists());
    assert_eq!(listed(&app_data, &access).remove(0).filename, before);
    assert!(!database_root.path().join("backups").exists());
}
