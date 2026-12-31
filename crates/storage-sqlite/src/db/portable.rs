//! Password-protected, portable database copies. The installation key never
//! leaves the source; SQLCipher performs password derivation and page encryption.

use anyhow::{ensure, Context};
use rusqlite::{params, Connection, OpenFlags};
use serde::Serialize;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

use super::{copy_database, DbAccess, DbEncryptionKey};
use crate::sync::app_sync::{
    DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY, DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY,
};

// V1 pins SQLCipher 4 defaults explicitly. Unknown profiles are never guessed.
const HEADER: &[u8; 16] = b"WFOLIOBACKUP\0\0\0\x01";
pub const MAX_BACKUP_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const METADATA: &str = "wealthfolio_portable_backup";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub created_at: Option<String>,
    pub app_version: Option<String>,
    pub account_count: i64,
    pub activity_count: i64,
}

/// Keep this owner alive until the destination has finished consuming its file.
pub struct PreparedBackup {
    pub access: DbAccess,
    pub summary: BackupSummary,
    _workspace: tempfile::TempDir,
}

pub struct PortableExport {
    pub path: PathBuf,
    pub filename: String,
    _workspace: tempfile::TempDir,
}

pub fn validate_password(password: &str) -> anyhow::Result<()> {
    ensure!(
        (12..=1024).contains(&password.chars().count()) && password.len() <= 4096,
        "Use a backup password between 12 and 1024 characters (at most 4096 UTF-8 bytes)"
    );
    Ok(())
}

// A fixed prefix ensures SQLCipher never interprets a user-entered x'...' value
// as a raw key, bypassing password derivation. Preserve the user's bytes exactly.
fn password_key(password: &str) -> Zeroizing<String> {
    Zeroizing::new(format!("wealthfolio-portable-v1:{password}"))
}

#[allow(unsafe_code, reason = "SQLCipher's sqlite3_key has no safe binding")]
fn password_connection(path: &Path, password: &str) -> anyhow::Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let key = password_key(password);
    // SAFETY: conn owns a live SQLite handle, and key remains valid for this
    // synchronous call. SQLCipher copies the explicitly sized key material.
    // Do not interpolate passwords into PRAGMA SQL (including error messages).
    let result = unsafe {
        libsqlite3_sys::sqlite3_key(conn.handle(), key.as_ptr().cast(), key.len().try_into()?)
    };
    ensure!(result == libsqlite3_sys::SQLITE_OK, "Cannot unlock backup");
    conn.execute_batch(
        "PRAGMA cipher_compatibility = 4;
         PRAGMA kdf_iter = 256000;
         PRAGMA trusted_schema = OFF;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok(conn)
}

fn copy_with_key(source: &Connection, destination: &Path, key: &str) -> anyhow::Result<()> {
    // A read/write source opened without CREATE also prevents ATTACH from
    // creating files. Reserve the unique output explicitly and never overwrite.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;
    source.execute(
        "ATTACH DATABASE ?1 AS portable KEY ?2",
        params![destination.to_str().context("Invalid backup path")?, key],
    )?;
    let copied = source.execute_batch(
        "PRAGMA portable.cipher_compatibility = 4;
         PRAGMA portable.kdf_iter = 256000;
         SELECT sqlcipher_export('portable');",
    );
    let detached = source.execute_batch("DETACH DATABASE portable;");
    copied?;
    detached?;
    Ok(())
}

fn workspace(root: &Path) -> anyhow::Result<tempfile::TempDir> {
    fs::create_dir_all(root)?;
    Ok(tempfile::Builder::new()
        .prefix("portable-")
        .tempdir_in(root)?)
}

fn encrypted_access(path: &Path) -> anyhow::Result<DbAccess> {
    Ok(DbAccess::encrypted(
        path.to_str().context("Invalid backup path")?,
        Arc::new(DbEncryptionKey::generate()),
    ))
}

fn validate_integrity(conn: &Connection, encrypted: bool, file_len: u64) -> anyhow::Result<()> {
    conn.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA temp_store = MEMORY;")?;
    super::maintenance::integrity_check(conn)
        .map_err(|_| anyhow::anyhow!("The backup is damaged or the password is incorrect"))?;
    if encrypted {
        super::maintenance::cipher_integrity_check(conn)
            .map_err(|_| anyhow::anyhow!("The backup is damaged or the password is incorrect"))?;
    }
    let pages: u32 = conn.pragma_query_value(None, "page_count", |row| row.get(0))?;
    let size = conn.pragma_query_value(None, "page_size", |row| {
        row.get::<_, rusqlite::types::Value>(0)
    })?;
    let size: u32 = match size {
        rusqlite::types::Value::Integer(value) => value.try_into()?,
        rusqlite::types::Value::Text(value) => value.parse()?,
        _ => anyhow::bail!("Invalid database page size"),
    };
    ensure!(
        u64::from(pages).checked_mul(u64::from(size)) == Some(file_len),
        "The backup has an invalid length"
    );
    Ok(())
}

fn validate_database(conn: &Connection, encrypted: bool, file_len: u64) -> anyhow::Result<()> {
    validate_integrity(conn, encrypted, file_len)?;
    for table in ["accounts", "activities", "__diesel_schema_migrations"] {
        let exists: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table],
            |r| r.get(0),
        )?;
        ensure!(exists, "This file is not a Wealthfolio database");
    }
    // Backups before the key/value settings migration must reach the staged
    // migrations. The complete current schema is verified afterward.
    let settings_exist: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name IN ('app_settings','settings'))",
        [],
        |r| r.get(0),
    )?;
    ensure!(settings_exist, "This file is not a Wealthfolio database");
    use diesel::migration::MigrationSource;
    let known = <diesel_migrations::EmbeddedMigrations as MigrationSource<
        diesel::sqlite::Sqlite,
    >>::migrations(&super::MIGRATIONS)
    .map_err(|_| anyhow::anyhow!("Cannot read supported database versions"))?
    .iter()
    .map(|m| m.name().version().to_string())
    .collect::<Vec<_>>();
    let mut stmt = conn.prepare("SELECT version FROM __diesel_schema_migrations")?;
    for version in stmt.query_map([], |row| row.get::<_, String>(0))? {
        ensure!(
            known.contains(&version?),
            "This backup needs a newer Wealthfolio version"
        );
    }
    Ok(())
}

/// Migrate only our private copy, then compare against the schema produced by
/// this build. Migration history alone is untrusted and can claim missing DDL
/// already ran. Reject differences before offering a destructive restore.
fn migrate_and_validate(access: &DbAccess, root: &Path) -> anyhow::Result<()> {
    access
        .run_migrations()
        .map_err(|_| anyhow::anyhow!("Unsupported backup schema"))?;
    let reference = encrypted_access(&root.join("reference.db"))?;
    reference.prepare()?;
    reference.run_migrations()?;
    fn schema(conn: &Connection) -> anyhow::Result<Vec<(String, String, String)>> {
        let mut stmt = conn.prepare(
            "SELECT type,name,sql FROM sqlite_master
             WHERE name NOT GLOB 'sqlite_*' AND name != 'wealthfolio_portable_backup'
             AND sql IS NOT NULL ORDER BY type,name",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let sql: String = r.get(2)?;
                Ok((r.get(0)?, r.get(1)?, sql.replace("\r\n", "\n")))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
    ensure!(
        schema(&access.connect_rusqlite()?)? == schema(&reference.connect_rusqlite()?)?,
        "The backup schema does not match a supported Wealthfolio database"
    );
    Ok(())
}

fn validate_foreign_keys(conn: &Connection) -> anyhow::Result<()> {
    ensure!(
        !conn.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "The backup contains invalid data relationships"
    );
    Ok(())
}

/// A restore starts a new device-sync baseline. User data, configuration, broker
/// associations and MCP grants belong to the backup and remain unchanged.
fn reset_restored_sync_state(conn: &Connection) -> anyhow::Result<()> {
    // Preserve evidence of prior local edits/deletions (e.g. deleted seeded
    // defaults on an otherwise empty profile) before clearing sync control
    // tables, so a subsequent Device Sync restore still asks for consent.
    let has_sync_edit_history: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sync_outbox
            WHERE (status = 'pending' AND sent = 0)
               OR (status = 'dead' AND (last_error_code IS NULL OR last_error_code != 'dismissed'))
            UNION ALL
            SELECT 1 FROM sync_entity_metadata
            UNION ALL
            SELECT 1 FROM sync_pending_broker_patches
        )",
        [],
        |r| r.get(0),
    )?;
    if has_sync_edit_history {
        conn.execute(
            "INSERT INTO app_settings(setting_key, setting_value) VALUES (?1, 'true')
             ON CONFLICT(setting_key) DO UPDATE SET setting_value = 'true'",
            [DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY],
        )?;
    }

    for table in [
        "sync_cursor",
        "sync_outbox",
        "sync_entity_metadata",
        "sync_device_config",
        "sync_engine_state",
        "sync_table_state",
        "sync_applied_events",
        "sync_pending_broker_patches",
    ] {
        conn.execute(&format!("DELETE FROM \"{table}\""), [])?;
    }
    conn.execute(
        "DELETE FROM app_settings WHERE setting_key IN (
            'device_sync.paused',
            'device_sync.portfolio_sync_enabled',
            'device_sync.last_successful_check_at',
            ?1
         )",
        [DEVICE_SYNC_PENDING_RECOVERY_SETTING_KEY],
    )?;
    conn.execute_batch(
        "INSERT INTO sync_cursor(id, cursor, updated_at)
            VALUES (1, 0, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
         INSERT INTO sync_engine_state(id, lock_version) VALUES (1, 0);
         INSERT INTO app_settings(setting_key, setting_value) VALUES ('restore_reconnect_required','true')
            ON CONFLICT(setting_key) DO UPDATE SET setting_value='true';",
    )?;
    validate_foreign_keys(conn)?;
    Ok(())
}

fn summary(conn: &Connection) -> anyhow::Result<BackupSummary> {
    let metadata_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        [METADATA],
        |r| r.get(0),
    )?;
    let (created_at, app_version) = if metadata_exists {
        conn.query_row(
            "SELECT created_at, app_version FROM wealthfolio_portable_backup WHERE id=1",
            [],
            |r| Ok((Some(r.get(0)?), Some(r.get(1)?))),
        )?
    } else {
        (None, None)
    };
    Ok(BackupSummary {
        created_at,
        app_version,
        account_count: conn.query_row("SELECT count(*) FROM accounts", [], |r| r.get(0))?,
        activity_count: conn.query_row("SELECT count(*) FROM activities", [], |r| r.get(0))?,
    })
}

/// Creates a faithful portable copy. All intermediate databases are encrypted,
/// including when the final output is explicitly requested as plaintext.
/// Preserve the snapshot schema and migration history; compatibility checks and
/// pending migrations belong to restore, not export.
pub fn export(
    source: &DbAccess,
    root: &Path,
    password: Option<&str>,
) -> anyhow::Result<PortableExport> {
    if let Some(password) = password {
        validate_password(password)?;
    }
    let work = workspace(root)?;
    let clean = encrypted_access(&work.path().join("clean.db"))?;
    copy_database(source, clean.path(), clean.key().map(Arc::as_ref))?;
    validate_integrity(
        &clean.connect_rusqlite()?,
        true,
        fs::metadata(clean.path())?.len(),
    )?;
    let conn = clean.connect_rusqlite()?;
    conn.execute_batch("DROP TABLE IF EXISTS wealthfolio_portable_backup;
        CREATE TABLE wealthfolio_portable_backup(id INTEGER PRIMARY KEY CHECK(id=1), profile INTEGER NOT NULL, created_at TEXT NOT NULL, app_version TEXT NOT NULL);")?;
    conn.execute(
        "INSERT INTO wealthfolio_portable_backup VALUES (1,1,?1,?2)",
        params![chrono::Utc::now().to_rfc3339(), env!("CARGO_PKG_VERSION")],
    )?;
    let filename = format!(
        "wealthfolio-{}.{}",
        chrono::Utc::now().format("%Y%m%d-%H%M%S"),
        if password.is_some() { "wfbackup" } else { "db" }
    );
    let output = work.path().join(&filename);
    if let Some(password) = password {
        let payload = work.path().join("payload.db");
        copy_with_key(&conn, &payload, &password_key(password))?;
        check_export_size(fs::metadata(&payload)?.len(), HEADER.len() as u64)?;
        let verified = password_connection(&payload, password)?;
        validate_integrity(&verified, true, fs::metadata(&payload)?.len())?;
        drop(verified);
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&output)?;
        out.write_all(HEADER)?;
        std::io::copy(&mut fs::File::open(&payload)?, &mut out)?;
        out.sync_all()?;
    } else {
        copy_with_key(&conn, &output, "")?;
        check_export_size(fs::metadata(&output)?.len(), 0)?;
    }
    Ok(PortableExport {
        path: output,
        filename,
        _workspace: work,
    })
}

fn check_export_size(payload: u64, header: u64) -> anyhow::Result<()> {
    ensure!(
        payload
            .checked_add(header)
            .is_some_and(|size| size <= MAX_BACKUP_BYTES),
        "Backup exceeds the supported 2 GiB limit"
    );
    Ok(())
}

pub fn needs_password(path: &Path) -> anyhow::Result<bool> {
    let mut header = [0; 16];
    fs::File::open(path)?
        .read_exact(&mut header)
        .context("The backup file is too short")?;
    if header.starts_with(b"WFOLIOBACKUP") {
        ensure!(&header == HEADER, "Unsupported portable backup version");
        return Ok(true);
    }
    Ok(false)
}

/// Validate and privately stage an input before asking the user to replace data.
/// The returned file uses a fresh random key; the password need not be retained.
/// Callers must separately quiesce the runtime and disconnect installation sync
/// credentials before starting services over this candidate. Database settings
/// alone do not prevent a retained device-sync session from starting.
pub fn prepare_import(
    path: &Path,
    root: &Path,
    password: Option<&str>,
    legacy_key: Option<Arc<DbEncryptionKey>>,
) -> anyhow::Result<PreparedBackup> {
    let size = fs::metadata(path)?.len();
    ensure!(
        (16..=MAX_BACKUP_BYTES).contains(&size),
        "Backup must be at most 2 GiB"
    );
    let protected = needs_password(path)?;
    if !protected {
        // A selected .db is a standalone backup, not a live database directory.
        // Silently omitting committed WAL transactions would lose user data.
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        match fs::metadata(Path::new(&wal)) {
            Ok(metadata) => ensure!(metadata.len() == 0,
                "This database has pending WAL data. Close the source app and create a complete backup first"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(error.into()),
        }
    }
    let work = workspace(root)?;
    let staged = work.path().join("input.db");
    let mut input = fs::File::open(path)?;
    let password = if protected {
        Some(password.context("A backup password is required")?)
    } else {
        None
    };
    if let Some(password) = password {
        validate_password(password)?;
        let mut header = [0; 16];
        input.read_exact(&mut header)?;
        ensure!(&header == HEADER, "Backup changed during import");
    }
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staged)?;
    let copied = std::io::copy(&mut input.take(MAX_BACKUP_BYTES + 1), &mut out)?;
    ensure!(
        copied == size - if protected { 16 } else { 0 },
        "Backup changed during import"
    );
    out.sync_all()?;
    drop(out);
    let conn = if let Some(password) = password {
        password_connection(&staged, password)?
    } else {
        super::probe(staged.to_str().context("Invalid backup path")?, legacy_key)
            .map_err(|_| {
                anyhow::anyhow!("This encrypted snapshot needs its original installation key")
            })?
            .connect_rusqlite()?
    };
    let mut database_header = [0; 16];
    fs::File::open(&staged)?.read_exact(&mut database_header)?;
    let encrypted = protected || &database_header != super::SQLITE_MAGIC;
    validate_database(&conn, encrypted, copied).map_err(|_| {
        anyhow::anyhow!(
            "The backup is invalid, damaged, from a newer version, or the password is incorrect"
        )
    })?;
    if protected {
        let profile: i64 = conn.query_row(
            "SELECT profile FROM wealthfolio_portable_backup WHERE id=1",
            [],
            |r| r.get(0),
        )?;
        ensure!(profile == 1, "Invalid backup profile");
    }
    let details = summary(&conn)?;
    let clean = encrypted_access(&work.path().join("clean.db"))?;
    let raw_key = Zeroizing::new(format!(
        "x'{}'",
        clean
            .key()
            .expect("encrypted_access should supply a key")
            .as_hex()
    ));
    copy_with_key(&conn, Path::new(clean.path()), &raw_key)?;
    drop(conn);
    migrate_and_validate(&clean, work.path())?;
    let conn = clean.connect_rusqlite()?;
    reset_restored_sync_state(&conn)?;
    // Recovery may have no readable destination identity. Normal maintenance
    // replaces this fallback with the destination installation ID before install.
    conn.execute_batch("INSERT INTO app_settings(setting_key, setting_value) VALUES ('instance_id', hex(randomblob(16))) ON CONFLICT(setting_key) DO UPDATE SET setting_value=excluded.setting_value;")?;
    conn.execute_batch("DROP TABLE IF EXISTS wealthfolio_portable_backup;")?;
    drop(conn);
    // Re-export into a fresh file so discarded sync state does not survive in
    // freelist pages, including if the destination will be plaintext.
    let access = encrypted_access(&work.path().join("restore.db"))?;
    copy_database(&clean, access.path(), access.key().map(Arc::as_ref))?;
    Ok(PreparedBackup {
        access,
        summary: details,
        _workspace: work,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{DbAccess, DbEncryptionKey};
    use rusqlite::OptionalExtension;
    use std::sync::Arc;
    use wealthfolio_spending::settings::{SETTING_KEY_ENABLED, SETTING_KEY_EXCLUDED_CATEGORY_IDS};

    fn seeded(dir: &Path, encrypted: bool) -> DbAccess {
        let access = DbAccess::new(
            dir.join("source.db").to_str().unwrap(),
            encrypted.then(|| Arc::new(DbEncryptionKey::generate())),
        );
        access.prepare().unwrap();
        access.run_migrations().unwrap();
        let conn = access.connect_rusqlite().unwrap();
        conn.execute_batch("INSERT INTO app_settings(setting_key,setting_value) VALUES ('theme','dark') ON CONFLICT(setting_key) DO UPDATE SET setting_value='dark';
            INSERT INTO app_settings(setting_key,setting_value) VALUES ('sync_enabled','true') ON CONFLICT(setting_key) DO UPDATE SET setting_value='true';
            INSERT INTO personal_access_tokens(id,name,token_prefix,token_hash) VALUES ('test','Synthetic token','wf','SYNTHETIC_TOKEN_HASH');").unwrap();
        access
    }

    fn assert_export_preserves_snapshot(
        source: &DbAccess,
        root: &Path,
        password: Option<&str>,
    ) -> PortableExport {
        let original = source.connect_rusqlite().unwrap();
        let schema = |conn: &Connection| {
            conn.prepare("SELECT type, name, sql FROM sqlite_master WHERE name NOT GLOB 'sqlite_*' AND name != 'wealthfolio_portable_backup' ORDER BY type, name")
                .unwrap()
                .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let before = schema(&original);
        let rows = before
            .iter()
            .filter(|(kind, _, _)| kind == "table")
            .map(|(_, name, _)| (name.clone(), table_rows(&original, name)))
            .collect::<Vec<_>>();
        let output = export(source, root, password).unwrap();
        let exported = if let Some(password) = password {
            let payload = root.join("exported-payload.db");
            let bytes = fs::read(&output.path).unwrap();
            assert_eq!(&bytes[..HEADER.len()], HEADER);
            fs::write(&payload, &bytes[HEADER.len()..]).unwrap();
            password_connection(&payload, password).unwrap()
        } else {
            Connection::open(&output.path).unwrap()
        };
        assert_eq!(schema(&exported), before);
        assert_eq!(schema(&original), before);
        for (table, expected) in rows {
            assert_eq!(table_rows(&exported, &table), expected, "exported {table}");
            assert_eq!(table_rows(&original, &table), expected, "source {table}");
        }
        output
    }

    #[test]
    fn export_preserves_unknown_migrations_while_restore_rejects_them() {
        for version in ["20260704000002", "20990101000001"] {
            for encrypted in [false, true] {
                for password in [None, Some("portable backup password")] {
                    let dir = tempfile::tempdir().unwrap();
                    let source = seeded(dir.path(), encrypted);
                    source
                        .connect_rusqlite()
                        .unwrap()
                        .execute(
                            "INSERT INTO __diesel_schema_migrations(version) VALUES (?1)",
                            [version],
                        )
                        .unwrap();
                    let output = assert_export_preserves_snapshot(&source, dir.path(), password);
                    let error = prepare_import(&output.path, dir.path(), password, None)
                        .err()
                        .unwrap();
                    assert_eq!(error.to_string(), "The backup is invalid, damaged, from a newer version, or the password is incorrect");
                }
            }
        }
    }

    #[test]
    fn export_preserves_older_schema_without_applying_pending_migrations() {
        use diesel::migration::{MigrationConnection, MigrationSource};
        use diesel_migrations::MigrationHarness;
        for encrypted in [false, true] {
            for password in [None, Some("portable backup password")] {
                let dir = tempfile::tempdir().unwrap();
                let source = DbAccess::new(
                    dir.path().join("source.db").to_str().unwrap(),
                    encrypted.then(|| Arc::new(DbEncryptionKey::generate())),
                );
                source.prepare().unwrap();
                {
                    let mut conn = source.connect().unwrap();
                    conn.setup().unwrap();
                    let mut migrations =
                        <diesel_migrations::EmbeddedMigrations as MigrationSource<
                            diesel::sqlite::Sqlite,
                        >>::migrations(&super::super::MIGRATIONS)
                        .unwrap();
                    migrations.sort_by(|a, b| a.name().version().cmp(&b.name().version()));
                    conn.run_migrations(&migrations[..2]).unwrap();
                }
                source.connect_rusqlite().unwrap().execute_batch(
                    "INSERT INTO settings(theme,font,base_currency) VALUES('dark','font-mono','USD');
                     INSERT INTO accounts(id,name,currency) VALUES('legacy-account','Legacy','USD');"
                ).unwrap();
                let output = assert_export_preserves_snapshot(&source, dir.path(), password);
                let restored = prepare_import(&output.path, dir.path(), password, None).unwrap();
                assert_eq!(restored.summary.account_count, 1);
            }
        }
    }

    #[test]
    fn portable_roundtrips_preserve_data_and_require_reconnection() {
        for encrypted in [false, true] {
            for password in [None, Some("a portable 日本語 password")] {
                let dir = tempfile::tempdir().unwrap();
                let source = seeded(dir.path(), encrypted);
                let output = export(&source, dir.path(), password).unwrap();
                assert_eq!(needs_password(&output.path).unwrap(), password.is_some());
                let prepared = prepare_import(&output.path, dir.path(), password, None).unwrap();
                let conn = prepared.access.connect_rusqlite().unwrap();
                let source_id: String = source
                    .connect_rusqlite()
                    .unwrap()
                    .query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key='instance_id'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                let restored_id: String = conn
                    .query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key='instance_id'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(restored_id.len(), 32);
                assert_ne!(source_id, restored_id);
                assert_eq!(conn.query_row(
                    "SELECT setting_value FROM app_settings WHERE setting_key='restore_reconnect_required'", [],
                    |r| r.get::<_, String>(0)).unwrap(), "true");
                assert_eq!(
                    conn.query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key='theme'",
                        [],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                    "dark"
                );
                assert_eq!(
                    conn.query_row("SELECT count(*) FROM personal_access_tokens", [], |r| r
                        .get::<_, i64>(0))
                        .unwrap(),
                    1
                );
                assert_eq!(
                    conn.query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key='sync_enabled'",
                        [],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                    "true"
                );
                assert_eq!(
                    source
                        .connect_rusqlite()
                        .unwrap()
                        .query_row("SELECT count(*) FROM personal_access_tokens", [], |r| r
                            .get::<_, i64>(0))
                        .unwrap(),
                    1
                );
                // Both destination policies use their own raw key, not the password.
                for key in [None, Some(Arc::new(DbEncryptionKey::generate()))] {
                    let destination = dir.path().join(format!("destination-{}.db", key.is_some()));
                    copy_database(
                        &prepared.access,
                        destination.to_str().unwrap(),
                        key.as_deref(),
                    )
                    .unwrap();
                    let restored = DbAccess::new(destination.to_str().unwrap(), key);
                    assert_eq!(
                        restored
                            .connect_rusqlite()
                            .unwrap()
                            .query_row(
                                "SELECT setting_value FROM app_settings WHERE setting_key='theme'",
                                [],
                                |r| r.get::<_, String>(0)
                            )
                            .unwrap(),
                        "dark"
                    );
                }
            }
        }
    }

    #[test]
    fn wrong_password_corruption_and_unsupported_headers_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), true);
        let password = "correct backup password";
        let output = export(&source, dir.path(), Some(password)).unwrap();
        assert!(prepare_import(
            &output.path,
            dir.path(),
            Some("wrong backup password"),
            None
        )
        .is_err());
        assert!(prepare_import(&output.path, dir.path(), None, None).is_err());
        let original = fs::read(&output.path).unwrap();
        for mode in ["header", "payload", "truncated", "appended"] {
            let mut changed = original.clone();
            match mode {
                "header" => changed[15] = 2,
                "payload" => changed[1024] ^= 1,
                "truncated" => {
                    changed.truncate(changed.len() - 1);
                }
                "appended" => changed.extend_from_slice(&[0; 4096]),
                _ => unreachable!(),
            }
            let damaged = dir.path().join("damaged.wfbackup");
            fs::write(&damaged, changed).unwrap();
            assert!(
                prepare_import(&damaged, dir.path(), Some(password), None).is_err(),
                "{mode}"
            );
        }
    }

    #[test]
    fn raw_key_looking_passwords_still_use_password_derivation() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), true);
        let password = format!("x'{}'", "a".repeat(64));
        let output = export(&source, dir.path(), Some(&password)).unwrap();
        assert!(prepare_import(&output.path, dir.path(), Some(&password), None).is_ok());
        assert!(prepare_import(&output.path, dir.path(), Some(&"a".repeat(64)), None).is_err());
    }

    #[test]
    fn password_errors_never_include_password_material() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), true);
        let password = "sentinel-secret\0with-nul";
        let output = export(&source, dir.path(), Some(password)).unwrap();
        assert!(prepare_import(&output.path, dir.path(), Some(password), None).is_ok());
        // Explicit byte lengths must also distinguish suffixes after NUL.
        assert!(prepare_import(
            &output.path,
            dir.path(),
            Some("sentinel-secret\0other"),
            None
        )
        .is_err());
        let error = prepare_import(
            &output.path,
            dir.path(),
            Some("sentinel-secret\0incorrect"),
            None,
        )
        .err()
        .unwrap();
        assert!(!format!("{error:?}").contains("sentinel-secret"));
    }

    #[test]
    fn portable_import_accepts_lf_and_crlf_schema_definitions() {
        for line_ending in ["\n", "\r\n"] {
            let dir = tempfile::tempdir().unwrap();
            let source = seeded(dir.path(), false);
            {
                let conn = source.connect_rusqlite().unwrap();
                // Simulate SQLite preserving migration text from either checkout
                // style. Reopen afterward so SQLite reloads the changed schema.
                conn.execute_batch("PRAGMA writable_schema = ON;").unwrap();
                conn.execute(
                    "UPDATE sqlite_master SET sql = replace(replace(sql, char(13) || char(10), char(10)), char(10), ?1) WHERE sql IS NOT NULL",
                    [line_ending],
                ).unwrap();
                conn.execute_batch("PRAGMA writable_schema = OFF;").unwrap();
            }
            let prepared = prepare_import(Path::new(source.path()), dir.path(), None, None)
                .expect("Platform line endings must not change schema compatibility");
            assert_eq!(prepared.summary.account_count, 0);
        }
    }

    #[test]
    fn known_migration_history_cannot_hide_a_broken_schema() {
        for mutation in [
            "DROP TABLE goals",
            "ALTER TABLE app_settings RENAME TO settings",
            "ALTER TABLE accounts ADD COLUMN unexpected TEXT",
            "DELETE FROM __diesel_schema_migrations",
            "CREATE TABLE sqliteXprivate(secret TEXT)",
            "CREATE VIEW unexpected AS SELECT id FROM accounts",
            "CREATE TRIGGER unexpected AFTER INSERT ON accounts BEGIN SELECT 1; END",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let source = seeded(dir.path(), false);
            source
                .connect_rusqlite()
                .unwrap()
                .execute_batch(mutation)
                .unwrap();
            assert!(
                prepare_import(Path::new(source.path()), dir.path(), None, None).is_err(),
                "{mutation}"
            );
        }
    }

    fn table_rows(conn: &Connection, table: &str) -> Vec<Vec<rusqlite::types::Value>> {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let columns = stmt.column_count();
        let order = (1..=columns)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        stmt = conn
            .prepare(&format!("SELECT * FROM \"{table}\" ORDER BY {order}"))
            .unwrap();
        stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn backups_preserve_configuration_and_grants_and_only_reset_restore_sync_state() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        let original = source.connect_rusqlite().unwrap();
        original.execute_batch(r#"
            INSERT INTO market_data_custom_providers(id,code,name,config,created_at,updated_at)
                VALUES('custom','custom','Private source','{"headers":{"Authorization":"synthetic"}}','now','now');
            UPDATE market_data_providers SET config='{"secret":"synthetic-reference"}', url='https://example.com/custom', enabled=1, priority=42;
            INSERT INTO assets(id,kind,quote_mode,quote_ccy,provider_config)
                VALUES('asset','INVESTMENT','MARKET','USD','{"preferred_provider":"CUSTOM_SCRAPER","custom_provider_id":"custom","overrides":{"custom":{"symbol":"TEST"}}}');
            INSERT INTO accounts(id,name,currency,provider,provider_account_id)
                VALUES('account','Test','USD','broker','remote-account');
            INSERT INTO brokers_sync_state(account_id,provider,checkpoint_json,last_successful_at)
                VALUES('account','broker','{"cursor":"saved"}','2026-01-01');
            INSERT INTO addon_storage(addon_id,key,value) VALUES('test','preferences','{"userData":"saved"}');
            INSERT INTO mcp_audit_log(id,session_id,actor_kind,actor_fingerprint,tool,outcome)
                VALUES('audit','session','pat','fingerprint','test','success');
            UPDATE personal_access_tokens SET scopes_json='["portfolio:read"]', expires_at='2099-01-01', revoked_at='2026-01-01';
            INSERT INTO app_settings(setting_key,setting_value) VALUES
                ('spending.excluded_category_ids','["excluded"]'),
                ('ai_provider_settings','{"providers":{"test":{"toolsAllowlist":[]}}}'),
                ('insights_overview_layout','{"custom":true}'),
                ('future.preference','keep');
            UPDATE sync_cursor SET cursor=123;
            UPDATE sync_engine_state SET lock_version=12, last_error='old error';
            INSERT INTO sync_outbox(event_id,entity,entity_id,op,client_timestamp,payload,payload_key_version,created_at)
                VALUES('event','account','account','upsert','now','{}',1,'now');
            INSERT INTO sync_entity_metadata(entity,entity_id,last_event_id,last_client_timestamp,last_seq)
                VALUES('account','account','event','now',123);
            INSERT INTO sync_device_config(device_id,key_version,trust_state) VALUES('source',1,'trusted');
            INSERT INTO sync_applied_events(event_id,seq,entity,entity_id,applied_at)
                VALUES('applied',122,'account','account','now');
        "#).unwrap();
        let tables: Vec<String> = original
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let output = export(&source, dir.path(), None).unwrap();
        let exported = DbAccess::plaintext(output.path.to_str().unwrap())
            .connect_rusqlite()
            .unwrap();
        for table in &tables {
            assert_eq!(
                table_rows(&original, table),
                table_rows(&exported, table),
                "export changed {table}"
            );
        }
        let prepared = prepare_import(&output.path, dir.path(), None, None).unwrap();
        let restored = prepared.access.connect_rusqlite().unwrap();
        let sync_tables = [
            "sync_cursor",
            "sync_outbox",
            "sync_entity_metadata",
            "sync_device_config",
            "sync_engine_state",
            "sync_table_state",
            "sync_applied_events",
        ];
        for table in &tables {
            if table == "app_settings" || sync_tables.contains(&table.as_str()) {
                continue;
            }
            assert_eq!(
                table_rows(&original, table),
                table_rows(&restored, table),
                "restore changed {table}"
            );
        }
        let settings: Vec<(String, String)> = original.prepare("SELECT setting_key,setting_value FROM app_settings WHERE setting_key NOT IN ('instance_id','restore_reconnect_required')")
            .unwrap().query_map([], |r| Ok((r.get(0)?,r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        for (key, value) in settings {
            assert_eq!(
                restored
                    .query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key=?1",
                        [&key],
                        |r| r.get::<_, String>(0)
                    )
                    .unwrap(),
                value,
                "{key}"
            );
        }
        for table in sync_tables {
            if table == "sync_cursor" || table == "sync_engine_state" {
                continue;
            }
            assert!(table_rows(&restored, table).is_empty(), "{table}");
        }
        assert_eq!(
            restored
                .query_row("SELECT cursor FROM sync_cursor", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            restored
                .query_row("SELECT lock_version FROM sync_engine_state", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            restored
                .query_row("SELECT last_error FROM sync_engine_state", [], |r| r
                    .get::<_, Option<String>>(0))
                .unwrap(),
            None
        );
        assert_eq!(restored.query_row("SELECT setting_value FROM app_settings WHERE setting_key='restore_reconnect_required'", [], |r| r.get::<_,String>(0)).unwrap(), "true");
    }

    #[test]
    fn portable_backup_scrubs_portfolio_sync_consent() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        {
            let conn = source.connect_rusqlite().unwrap();
            conn.execute_batch(
                "INSERT INTO app_settings(setting_key, setting_value) VALUES ('device_sync.portfolio_sync_enabled', 'true') ON CONFLICT(setting_key) DO UPDATE SET setting_value='true';",
            )
            .unwrap();
        }
        let output = export(&source, dir.path(), None).unwrap();
        let prepared = prepare_import(&output.path, dir.path(), None, None).unwrap();
        let conn = prepared.access.connect_rusqlite().unwrap();
        let restored: Option<String> = conn
            .query_row(
                "SELECT setting_value FROM app_settings WHERE setting_key='device_sync.portfolio_sync_enabled'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(restored, None);
    }

    #[test]
    fn portable_backup_preserves_local_edit_marker_when_sync_history_existed() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        {
            let conn = source.connect_rusqlite().unwrap();
            conn.execute_batch(
                "DELETE FROM taxonomy_categories WHERE taxonomy_id = 'income_sources' AND id = 'cat_income_gifts';
                 INSERT INTO sync_entity_metadata (entity, entity_id, last_event_id, last_client_timestamp, last_op, last_seq)
                 VALUES ('taxonomy_category', 'cat_income_gifts', 'evt-del-cat', '2026-03-01T00:00:00Z', 'delete', 1);",
            )
            .unwrap();
        }
        let output = export(&source, dir.path(), None).unwrap();
        let prepared = prepare_import(&output.path, dir.path(), None, None).unwrap();
        let conn = prepared.access.connect_rusqlite().unwrap();
        let marker: Option<String> = conn
            .query_row(
                "SELECT setting_value FROM app_settings WHERE setting_key = ?1",
                [DEVICE_SYNC_HAS_LOCAL_EDITS_SETTING_KEY],
                |r| r.get(0),
            )
            .optional()
            .unwrap();
        assert_eq!(marker.as_deref(), Some("true"));
    }

    #[test]
    fn export_size_includes_format_header() {
        assert!(check_export_size(MAX_BACKUP_BYTES - 16, 16).is_ok());
        assert!(check_export_size(MAX_BACKUP_BYTES - 15, 16).is_err());
        assert!(check_export_size(MAX_BACKUP_BYTES, 0).is_ok());
        assert!(check_export_size(u64::MAX, 16).is_err());
    }

    #[test]
    fn invalid_foreign_keys_are_rejected_before_restore() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        source.connect_rusqlite().unwrap().execute_batch(
            "PRAGMA foreign_keys=OFF;
             INSERT INTO import_runs(id,account_id,source_system,run_type,mode,status,started_at,review_mode)
             VALUES ('orphan','nonexistent','test','test','test','test','now','test');"
        ).unwrap();
        assert!(prepare_import(Path::new(source.path()), dir.path(), None, None).is_err());
    }

    #[test]
    fn legacy_encrypted_snapshot_requires_original_key() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), true);
        assert!(prepare_import(
            Path::new(source.path()),
            dir.path(),
            None,
            source.key().cloned()
        )
        .is_ok());
        assert!(prepare_import(
            Path::new(source.path()),
            dir.path(),
            None,
            Some(Arc::new(DbEncryptionKey::generate()))
        )
        .is_err());
    }

    #[test]
    fn never_silently_omit_legacy_wal_data() {
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        let conn = source.connect_rusqlite().unwrap();
        conn.execute_batch("PRAGMA wal_autocheckpoint=0; UPDATE app_settings SET setting_value='light' WHERE setting_key='theme'").unwrap();
        let error = prepare_import(Path::new(source.path()), dir.path(), None, None)
            .err()
            .unwrap();
        assert!(error.to_string().contains("WAL"));
    }

    #[test]
    fn portable_spending_settings_survive_roundtrip() {
        for password in [None, Some("synthetic backup password")] {
            let dir = tempfile::tempdir().unwrap();
            let source = seeded(dir.path(), false);
            let settings = [
                (SETTING_KEY_ENABLED, "true"),
                (SETTING_KEY_EXCLUDED_CATEGORY_IDS, r#"["cat_housing"]"#),
            ];
            {
                let conn = source.connect_rusqlite().unwrap();
                conn.execute_batch("INSERT INTO accounts(id,name,currency) VALUES('spending-account','Spending','USD'),('other-account','Other','USD');").unwrap();
                for (key, value) in settings {
                    conn.execute(
                        "INSERT INTO app_settings(setting_key,setting_value) VALUES (?1,?2) ON CONFLICT(setting_key) DO UPDATE SET setting_value=excluded.setting_value",
                        params![key, value],
                    )
                    .unwrap();
                }
            }
            let output = export(&source, dir.path(), password).unwrap();
            let restored = prepare_import(&output.path, dir.path(), password, None).unwrap();
            let conn = restored.access.connect_rusqlite().unwrap();
            assert_eq!(restored.summary.account_count, 2);
            for (key, value) in settings {
                let actual: Option<String> = conn
                    .query_row(
                        "SELECT setting_value FROM app_settings WHERE setting_key=?1",
                        [key],
                        |r| r.get(0),
                    )
                    .optional()
                    .unwrap();
                assert_eq!(actual.as_deref(), Some(value), "Lost {key}");
            }
        }
    }

    #[test]
    fn portable_quote_configuration_survives_roundtrip() {
        for password in [None, Some("synthetic backup password")] {
            let dir = tempfile::tempdir().unwrap();
            let source = seeded(dir.path(), false);
            let config = serde_json::json!({
                "preferred_provider": "YAHOO",
                "overrides": {
                    "YAHOO": {"type":"equity_symbol", "symbol":"SHOP.TO", "secret":"SYNTHETIC_NESTED_SECRET"},
                    "CUSTOM:private": {"type":"equity_symbol", "symbol":"SYNTHETIC_CUSTOM_SYMBOL"}
                },
                "custom_provider_code":"SYNTHETIC_CUSTOM_REFERENCE",
                "headers":{"Authorization":"SYNTHETIC_AUTHORIZATION"}
            });
            {
                let conn = source.connect_rusqlite().unwrap();
                conn.execute("INSERT INTO assets(id,kind,quote_mode,quote_ccy,instrument_type,instrument_symbol,provider_config) VALUES('quote-asset','INVESTMENT','MARKET','CAD','EQUITY','SHOP',?1)", [config.to_string()]).unwrap();
            }
            let output = export(&source, dir.path(), password).unwrap();
            let restored = prepare_import(&output.path, dir.path(), password, None).unwrap();
            let conn = restored.access.connect_rusqlite().unwrap();
            let actual: Option<String> = conn
                .query_row(
                    "SELECT provider_config FROM assets WHERE id='quote-asset'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let actual: serde_json::Value =
                serde_json::from_str(&actual.expect("Provider configuration must survive"))
                    .unwrap();
            assert_eq!(actual, config);
        }
    }

    #[test]
    fn portable_legacy_settings_table_reaches_staged_migrations() {
        use diesel::migration::{MigrationConnection, MigrationSource};
        use diesel_migrations::MigrationHarness;
        let dir = tempfile::tempdir().unwrap();
        let source = DbAccess::plaintext(dir.path().join("legacy.db").to_str().unwrap());
        source.prepare().unwrap();
        {
            let mut conn = source.connect().unwrap();
            conn.setup().unwrap();
            let mut migrations = <diesel_migrations::EmbeddedMigrations as MigrationSource<
                diesel::sqlite::Sqlite,
            >>::migrations(&super::super::MIGRATIONS)
            .unwrap();
            migrations.sort_by(|a, b| a.name().version().cmp(&b.name().version()));
            conn.run_migrations(&migrations[..2]).unwrap();
        }
        {
            let conn = source.connect_rusqlite().unwrap();
            conn.execute_batch("INSERT INTO settings(theme,font,base_currency) VALUES('dark','font-mono','USD'); INSERT INTO accounts(id,name,currency) VALUES('legacy-account','Legacy','USD');").unwrap();
        }
        let original = fs::read(source.path()).unwrap();
        let restored = prepare_import(Path::new(source.path()), dir.path(), None, None).unwrap();
        let conn = restored.access.connect_rusqlite().unwrap();
        assert_eq!(restored.summary.account_count, 1);
        assert_eq!(
            conn.query_row(
                "SELECT setting_value FROM app_settings WHERE setting_key='theme'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "dark"
        );
        assert_eq!(fs::read(source.path()).unwrap(), original);
    }

    #[test]
    fn older_schema_is_migrated_only_in_private_candidate() {
        use diesel_migrations::MigrationHarness;
        let dir = tempfile::tempdir().unwrap();
        let source = seeded(dir.path(), false);
        source
            .connect()
            .unwrap()
            .revert_last_migration(super::super::MIGRATIONS)
            .unwrap();
        let original = fs::read(source.path()).unwrap();
        assert!(prepare_import(Path::new(source.path()), dir.path(), None, None).is_ok());
        assert_eq!(fs::read(source.path()).unwrap(), original);
    }

    #[test]
    fn sqlcipher_password_export_is_independent_of_installation_keys() {
        let dir = tempfile::tempdir().unwrap();
        let source = DbAccess::encrypted(
            dir.path().join("source.db").to_str().unwrap(),
            Arc::new(DbEncryptionKey::generate()),
        );
        source.prepare().unwrap();
        let conn = source.connect_rusqlite().unwrap();
        conn.execute_batch(
            "CREATE TABLE proof(value TEXT); INSERT INTO proof VALUES ('preserved');",
        )
        .unwrap();
        let exported = dir.path().join("password.db");
        let password = "  user's long 日本語 passphrase  ";
        copy_with_key(&conn, &exported, &password_key(password)).unwrap();
        assert!(!std::fs::read(&exported)
            .unwrap()
            .starts_with(b"SQLite format 3\0"));
        let imported = password_connection(&exported, password).unwrap();
        let value: String = imported
            .query_row("SELECT value FROM proof", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "preserved");
        let wrong = password_connection(&exported, password.trim()).unwrap();
        assert!(wrong
            .query_row("SELECT value FROM proof", [], |row| row.get::<_, String>(0))
            .is_err());

        let other_key = DbEncryptionKey::generate();
        let restored = dir.path().join("destination.db");
        let raw_key = zeroize::Zeroizing::new(format!("x'{}'", other_key.as_hex()));
        // SQLCipher recognizes bound raw-key literals too; the destination can
        // retain its own key without storing the backup password.
        copy_with_key(&imported, &restored, &raw_key).unwrap();
        let destination = DbAccess::encrypted(restored.to_str().unwrap(), Arc::new(other_key));
        let value: String = destination
            .connect_rusqlite()
            .unwrap()
            .query_row("SELECT value FROM proof", [], |row| row.get(0))
            .unwrap();
        assert_eq!(value, "preserved");
    }
}
