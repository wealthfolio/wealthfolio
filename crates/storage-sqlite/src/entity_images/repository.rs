//! SQLite repository for entity images, with sync outbox capture.
//!
//! `entity_id` has no foreign key, so reads join each owner table: a row whose
//! owner is missing, or whose type this app does not know, is not returned.

use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use diesel::prelude::*;
use diesel::sql_types::{Bool, Nullable, Text};

use wealthfolio_core::entity_images::{
    EntityImage, EntityImageKey, EntityImageOwner, EntityImageRepositoryTrait, EntityImageRole,
    EntityImageSummary,
};
use wealthfolio_core::errors::{DatabaseError, Error, ValidationError};
use wealthfolio_core::Result;

use super::model::EntityImageDB;
use crate::db::{get_connection, DbPool, WriteHandle};
use crate::errors::StorageError;
use crate::schema::entity_images;
use crate::spending::payees::load_directory;

/// The table holding each owner type's records.
fn owner_table(owner: EntityImageOwner) -> &'static str {
    match owner {
        EntityImageOwner::Asset => "assets",
        EntityImageOwner::Platform => "platforms",
        EntityImageOwner::Account => "accounts",
        EntityImageOwner::Goal => "goals",
        EntityImageOwner::Payee => "spending_payees",
    }
}

#[derive(QueryableByName)]
struct ExistsRow {
    #[diesel(sql_type = Bool)]
    present: bool,
}

fn owner_exists(conn: &mut SqliteConnection, owner: EntityImageOwner, id: &str) -> Result<bool> {
    let row = diesel::sql_query(format!(
        "SELECT EXISTS(SELECT 1 FROM {} WHERE id = ?) AS present",
        owner_table(owner)
    ))
    .bind::<Text, _>(id)
    .get_result::<ExistsRow>(conn)
    .map_err(StorageError::from)?;
    Ok(row.present)
}

/// A payee merged into another is shown as that one, so an image of its own
/// would never be seen. A merge the directory ignores, such as one into a
/// payee deleted on another device, leaves the payee shown.
fn merged_away_payee(conn: &mut SqliteConnection, id: &str) -> Result<bool> {
    Ok(load_directory(conn)?.canonical_id(id) != Some(id))
}

#[derive(QueryableByName)]
struct SummaryRow {
    #[diesel(sql_type = Text)]
    entity_type: String,
    #[diesel(sql_type = Text)]
    entity_id: String,
    #[diesel(sql_type = Text)]
    role: String,
    #[diesel(sql_type = Nullable<Text>)]
    display_code: Option<String>,
    #[diesel(sql_type = Text)]
    sha256: String,
    #[diesel(sql_type = Text)]
    updated_at: String,
}

pub struct EntityImageRepository {
    pool: Arc<DbPool>,
    writer: WriteHandle,
}

impl EntityImageRepository {
    pub fn new(pool: Arc<DbPool>, writer: WriteHandle) -> Self {
        Self { pool, writer }
    }
}

#[async_trait]
impl EntityImageRepositoryTrait for EntityImageRepository {
    fn get(&self, key: &EntityImageKey) -> Result<Option<EntityImage>> {
        let mut conn = get_connection(&self.pool)?;
        if !owner_exists(&mut conn, key.owner, &key.entity_id)? {
            return Ok(None);
        }
        let row = entity_images::table
            .filter(entity_images::entity_type.eq(key.owner.as_str()))
            .filter(entity_images::entity_id.eq(&key.entity_id))
            .filter(entity_images::role.eq(key.role.as_str()))
            .select(EntityImageDB::as_select())
            .first::<EntityImageDB>(&mut conn)
            .optional()
            .map_err(StorageError::from)?;
        Ok(row.map(EntityImage::from))
    }

    fn list_summaries(&self) -> Result<Vec<EntityImageSummary>> {
        let mut conn = get_connection(&self.pool)?;
        // One predicate per known type: its role, and its owner present.
        let known = EntityImageOwner::ALL
            .iter()
            .map(|owner| {
                format!(
                    "(i.entity_type = '{}' AND i.role = '{}' AND EXISTS (SELECT 1 FROM {} o WHERE o.id = i.entity_id))",
                    owner.as_str(),
                    owner.role().as_str(),
                    owner_table(*owner)
                )
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        let rows = diesel::sql_query(format!(
            "SELECT i.entity_type, i.entity_id, i.role, a.display_code, i.sha256, i.updated_at
             FROM entity_images i
             LEFT JOIN assets a ON i.entity_type = 'asset' AND a.id = i.entity_id
             WHERE {known}
             ORDER BY i.id"
        ))
        .load::<SummaryRow>(&mut conn)
        .map_err(StorageError::from)?;

        rows.into_iter()
            .map(|row| {
                Ok(EntityImageSummary {
                    entity_type: EntityImageOwner::from_str(&row.entity_type)?,
                    entity_id: row.entity_id,
                    role: EntityImageRole::from_str(&row.role)?,
                    display_code: row.display_code,
                    sha256: row.sha256,
                    updated_at: row.updated_at,
                })
            })
            .collect()
    }

    async fn upsert(&self, image: EntityImage) -> Result<EntityImage> {
        let owner = EntityImageOwner::from_str(&image.entity_type)?;
        let db: EntityImageDB = image.into();
        self.writer
            .exec_tx(move |tx| -> Result<EntityImage> {
                if !owner_exists(tx.conn(), owner, &db.entity_id)? {
                    return Err(Error::Database(DatabaseError::NotFound(format!(
                        "{owner} {}",
                        db.entity_id
                    ))));
                }
                if owner == EntityImageOwner::Payee && merged_away_payee(tx.conn(), &db.entity_id)?
                {
                    return Err(Error::Validation(ValidationError::InvalidInput(
                        "This payee is merged into another; change that payee's logo".into(),
                    )));
                }
                let existed = entity_images::table
                    .find(&db.id)
                    .select(entity_images::id)
                    .first::<String>(tx.conn())
                    .optional()
                    .map_err(StorageError::from)?
                    .is_some();

                diesel::insert_into(entity_images::table)
                    .values(&db)
                    .on_conflict(entity_images::id)
                    .do_update()
                    .set((
                        entity_images::mime_type.eq(&db.mime_type),
                        entity_images::data.eq(&db.data),
                        entity_images::sha256.eq(&db.sha256),
                        entity_images::width.eq(db.width),
                        entity_images::height.eq(db.height),
                        entity_images::updated_at.eq(&db.updated_at),
                    ))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;

                let stored = entity_images::table
                    .find(&db.id)
                    .select(EntityImageDB::as_select())
                    .first::<EntityImageDB>(tx.conn())
                    .map_err(StorageError::from)?;
                if existed {
                    tx.update(&stored)?;
                } else {
                    tx.insert(&stored)?;
                }
                Ok(stored.into())
            })
            .await
    }

    async fn delete(&self, key: &EntityImageKey) -> Result<bool> {
        let id = key.id();
        self.writer
            .exec_tx(move |tx| -> Result<bool> {
                let deleted = diesel::delete(entity_images::table.find(&id))
                    .execute(tx.conn())
                    .map_err(StorageError::from)?;
                if deleted > 0 {
                    tx.delete::<EntityImageDB>(id);
                }
                Ok(deleted > 0)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{create_pool, run_migrations, write_actor::spawn_writer, TestDir};

    async fn setup() -> (EntityImageRepository, TestDir) {
        std::env::set_var("CONNECT_API_URL", "http://test.local");
        let dir = TestDir::new();
        let db_path = dir.path().join("test.db").to_string_lossy().to_string();
        run_migrations(&db_path).unwrap();
        let pool = create_pool(&db_path).unwrap();
        let writer = spawn_writer((*pool).clone()).unwrap();
        let repo = EntityImageRepository::new(Arc::clone(&pool), writer);
        (repo, dir)
    }

    fn exec(repo: &EntityImageRepository, sql: &str) {
        let mut conn = get_connection(&repo.pool).unwrap();
        diesel::sql_query(sql).execute(&mut conn).unwrap();
    }

    fn insert_owner(repo: &EntityImageRepository, owner: EntityImageOwner, id: &str) {
        let sql = match owner {
            EntityImageOwner::Asset => format!(
                "INSERT INTO assets (id, kind, name, display_code, is_active, quote_mode, quote_ccy, instrument_symbol, created_at, updated_at) \
                 VALUES ('{id}', 'INVESTMENT', 'Logo Test Asset', 'AAPL', 1, 'MANUAL', 'USD', 'AAPL', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)"
            ),
            EntityImageOwner::Platform => format!(
                "INSERT INTO platforms (id, name, url, kind) VALUES ('{id}', 'Broker', 'https://broker.example', 'BROKERAGE')"
            ),
            EntityImageOwner::Account => format!(
                "INSERT INTO accounts (id, name, account_type, currency, is_default, is_active, created_at, updated_at, is_archived, tracking_mode) \
                 VALUES ('{id}', 'Account', 'SECURITIES', 'USD', 0, 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 0, 'TRANSACTIONS')"
            ),
            EntityImageOwner::Goal => format!(
                "INSERT INTO goals (id, title, target_amount, goal_type, status_lifecycle, status_health, priority, created_at, updated_at) \
                 VALUES ('{id}', 'Goal', 1000, 'custom_save_up', 'active', 'not_applicable', 0, '2026-11-29', '2026-11-29')"
            ),
            EntityImageOwner::Payee => format!(
                "INSERT INTO spending_payees (id, name, normalized_name, created_at, updated_at) \
                 VALUES ('{id}', 'Payee', 'payee', '2026-11-29', '2026-11-29')"
            ),
        };
        exec(repo, &sql);
    }

    fn key(owner: EntityImageOwner, id: &str) -> EntityImageKey {
        EntityImageKey::new(owner, id, owner.role()).unwrap()
    }

    fn image(owner: EntityImageOwner, id: &str, data: &str) -> EntityImage {
        let key = key(owner, id);
        EntityImage {
            id: key.id(),
            entity_type: owner.as_str().to_string(),
            entity_id: id.to_string(),
            role: owner.role().as_str().to_string(),
            mime_type: owner.role().mime_type().to_string(),
            data_base64: data.to_string(),
            sha256: format!("sha-{data}"),
            width: 1,
            height: 1,
            created_at: "2026-11-29T00:00:00+00:00".to_string(),
            updated_at: "2026-11-29T00:00:00+00:00".to_string(),
        }
    }

    /// Outbox rows of the given entity, as (entity_id, op, payload_json).
    fn outbox(
        repo: &EntityImageRepository,
        entity: &str,
    ) -> Vec<(String, String, serde_json::Value)> {
        use crate::schema::sync_outbox;
        let mut conn = get_connection(&repo.pool).unwrap();
        sync_outbox::table
            .filter(sync_outbox::entity.eq(entity))
            .order(sync_outbox::created_at.asc())
            .select((
                sync_outbox::entity_id,
                sync_outbox::op,
                sync_outbox::payload,
            ))
            .load::<(String, String, String)>(&mut conn)
            .unwrap()
            .into_iter()
            .map(|(entity_id, op, payload)| {
                (entity_id, op, serde_json::from_str(&payload).unwrap())
            })
            .collect()
    }

    fn stored_ids(repo: &EntityImageRepository) -> Vec<String> {
        let mut conn = get_connection(&repo.pool).unwrap();
        entity_images::table
            .select(entity_images::id)
            .order(entity_images::id.asc())
            .load::<String>(&mut conn)
            .unwrap()
    }

    #[tokio::test]
    async fn upsert_then_get_and_list_summaries_for_every_owner() {
        let (repo, _dir) = setup().await;
        for owner in EntityImageOwner::ALL {
            insert_owner(&repo, owner, &format!("{owner}-1"));
            repo.upsert(image(owner, &format!("{owner}-1"), "AAAA"))
                .await
                .unwrap();
        }
        let stored = repo
            .get(&key(EntityImageOwner::Goal, "goal-1"))
            .unwrap()
            .unwrap();
        assert_eq!(stored.id, "goal:goal-1:cover");
        assert_eq!(stored.mime_type, "image/jpeg");

        let summaries = repo.list_summaries().unwrap();
        let listed: Vec<_> = summaries
            .iter()
            .map(|s| {
                (
                    s.entity_type,
                    s.entity_id.as_str(),
                    s.role,
                    s.display_code.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                (
                    EntityImageOwner::Account,
                    "account-1",
                    EntityImageRole::Logo,
                    None
                ),
                (
                    EntityImageOwner::Asset,
                    "asset-1",
                    EntityImageRole::Logo,
                    Some("AAPL")
                ),
                (
                    EntityImageOwner::Goal,
                    "goal-1",
                    EntityImageRole::Cover,
                    None
                ),
                (
                    EntityImageOwner::Payee,
                    "payee-1",
                    EntityImageRole::Logo,
                    None
                ),
                (
                    EntityImageOwner::Platform,
                    "platform-1",
                    EntityImageRole::Logo,
                    None
                ),
            ]
        );
    }

    #[tokio::test]
    async fn upsert_replaces_and_preserves_created_at() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Asset, "asset-a");

        repo.upsert(image(EntityImageOwner::Asset, "asset-a", "AAAA"))
            .await
            .unwrap();
        let mut second = image(EntityImageOwner::Asset, "asset-a", "BBBBBBBB");
        second.created_at = "2026-11-30T00:00:00+00:00".to_string();
        second.updated_at = "2026-11-30T00:00:00+00:00".to_string();
        let stored = repo.upsert(second).await.unwrap();

        assert_eq!(stored.data_base64, "BBBBBBBB");
        assert_eq!(stored.created_at, "2026-11-29T00:00:00+00:00");
        assert_eq!(stored.updated_at, "2026-11-30T00:00:00+00:00");
        assert_eq!(repo.list_summaries().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn upsert_rejects_missing_owner_without_an_outbox_event() {
        let (repo, _dir) = setup().await;
        for owner in EntityImageOwner::ALL {
            let err = repo
                .upsert(image(owner, "ghost", "AAAA"))
                .await
                .unwrap_err();
            assert!(
                matches!(err, Error::Database(DatabaseError::NotFound(_))),
                "{err:?}"
            );
        }
        assert!(outbox(&repo, "entity_image").is_empty());
        assert!(stored_ids(&repo).is_empty());
    }

    #[tokio::test]
    async fn upsert_rejects_a_payee_merged_into_another() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Payee, "old-cafe");
        insert_owner(&repo, EntityImageOwner::Payee, "cafe");
        exec(
            &repo,
            "INSERT INTO spending_payee_merges VALUES ('old-cafe', 'cafe', 't', 't')",
        );
        let err = repo
            .upsert(image(EntityImageOwner::Payee, "old-cafe", "AAAA"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Validation(_)), "{err:?}");
        assert!(outbox(&repo, "entity_image").is_empty());
        repo.upsert(image(EntityImageOwner::Payee, "cafe", "AAAA"))
            .await
            .unwrap();
    }

    /// The directory decides: a merge into a payee this device no longer has
    /// is ignored, and of two opposite merges the smallest ID is shown.
    #[tokio::test]
    async fn upsert_accepts_a_payee_whose_merge_is_ignored() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Payee, "old-cafe");
        insert_owner(&repo, EntityImageOwner::Payee, "a");
        insert_owner(&repo, EntityImageOwner::Payee, "b");
        exec(
            &repo,
            "INSERT INTO spending_payee_merges VALUES \
             ('old-cafe', 'gone', 't', 't'), ('a', 'b', 't', 't'), ('b', 'a', 't', 't')",
        );
        for id in ["old-cafe", "a"] {
            repo.upsert(image(EntityImageOwner::Payee, id, "AAAA"))
                .await
                .unwrap();
        }
        let err = repo
            .upsert(image(EntityImageOwner::Payee, "b", "AAAA"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Validation(_)), "{err:?}");
    }

    #[tokio::test]
    async fn delete_returns_whether_row_existed() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Asset, "asset-a");
        let slot = key(EntityImageOwner::Asset, "asset-a");

        assert!(!repo.delete(&slot).await.unwrap());
        repo.upsert(image(EntityImageOwner::Asset, "asset-a", "AAAA"))
            .await
            .unwrap();
        assert!(repo.delete(&slot).await.unwrap());
        assert_eq!(repo.get(&slot).unwrap(), None);
    }

    /// A new asset logo upload is sent as `entity_image`, never `asset_logo`.
    #[tokio::test]
    async fn outbox_captures_create_update_delete_as_entity_image() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Asset, "asset-a");
        let slot = key(EntityImageOwner::Asset, "asset-a");

        repo.upsert(image(EntityImageOwner::Asset, "asset-a", "AAAA"))
            .await
            .unwrap();
        repo.upsert(image(EntityImageOwner::Asset, "asset-a", "BBBBBBBB"))
            .await
            .unwrap();
        repo.delete(&slot).await.unwrap();
        // Deleting again must not emit a second delete event.
        repo.delete(&slot).await.unwrap();

        assert!(outbox(&repo, "asset_logo").is_empty());
        let rows = outbox(&repo, "entity_image");
        assert_eq!(rows.len(), 3, "expected create + update + delete");

        let (entity_id, op, payload) = &rows[0];
        assert_eq!(entity_id, "asset:asset-a:logo");
        assert_eq!(op, "create");
        assert_eq!(payload["id"], "asset:asset-a:logo");
        assert_eq!(payload["entity_type"], "asset");
        assert_eq!(payload["entity_id"], "asset-a");
        assert_eq!(payload["role"], "logo");
        assert_eq!(payload["mime_type"], "image/png");
        assert_eq!(payload["data"], "AAAA");
        assert!(payload.get("data_base64").is_none());

        let (_, op, payload) = &rows[1];
        assert_eq!(op, "update");
        assert_eq!(payload["data"], "BBBBBBBB");

        let (entity_id, op, payload) = &rows[2];
        assert_eq!(entity_id, "asset:asset-a:logo");
        assert_eq!(op, "delete");
        assert_eq!(payload, &serde_json::json!({ "id": "asset:asset-a:logo" }));
    }

    #[tokio::test]
    async fn deleting_an_owner_removes_its_image_for_each_owner_table() {
        let (repo, _dir) = setup().await;
        for owner in EntityImageOwner::ALL {
            insert_owner(&repo, owner, "kept");
            insert_owner(&repo, owner, "gone");
            repo.upsert(image(owner, "kept", "AAAA")).await.unwrap();
            repo.upsert(image(owner, "gone", "AAAA")).await.unwrap();
        }
        for owner in EntityImageOwner::ALL {
            exec(
                &repo,
                &format!("DELETE FROM {} WHERE id = 'gone'", owner_table(owner)),
            );
        }
        assert_eq!(
            stored_ids(&repo),
            [
                "account:kept:logo",
                "asset:kept:logo",
                "goal:kept:cover",
                "payee:kept:logo",
                "platform:kept:logo"
            ]
        );
    }

    #[tokio::test]
    async fn reads_skip_unknown_types_wrong_roles_and_missing_owners() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Account, "acc-1");
        for (id, entity_type, entity_id, role) in [
            ("event:e-1:logo", "event", "e-1", "logo"),
            ("account:acc-1:banner", "account", "acc-1", "banner"),
            (
                "account:no-such-account:logo",
                "account",
                "no-such-account",
                "logo",
            ),
        ] {
            exec(
                &repo,
                &format!(
                    "INSERT INTO entity_images VALUES ('{id}', '{entity_type}', '{entity_id}', '{role}', 'image/png', 'AAAA', 'sha', 1, 1, 't', 't')"
                ),
            );
        }
        assert!(repo.list_summaries().unwrap().is_empty());
        assert_eq!(
            repo.get(&key(EntityImageOwner::Account, "no-such-account"))
                .unwrap(),
            None
        );
        assert_eq!(
            repo.get(&key(EntityImageOwner::Account, "acc-1")).unwrap(),
            None
        );
    }

    /// An asset id with a colon, possible for an id supplied on creation or
    /// synced from a peer: its logo is moved, read, replaced and deleted.
    #[tokio::test]
    async fn owner_id_with_a_colon_round_trips() {
        let (repo, _dir) = setup().await;
        insert_owner(&repo, EntityImageOwner::Asset, "SEC:AAPL:XNAS");
        repo.upsert(image(EntityImageOwner::Asset, "SEC:AAPL:XNAS", "AAAA"))
            .await
            .unwrap();
        repo.upsert(image(EntityImageOwner::Asset, "SEC:AAPL:XNAS", "BBBB"))
            .await
            .unwrap();
        let slot = key(EntityImageOwner::Asset, "SEC:AAPL:XNAS");
        assert_eq!(repo.get(&slot).unwrap().unwrap().data_base64, "BBBB");
        assert_eq!(repo.list_summaries().unwrap()[0].entity_id, "SEC:AAPL:XNAS");
        assert!(repo.delete(&slot).await.unwrap());
        let ids: Vec<_> = outbox(&repo, "entity_image")
            .into_iter()
            .map(|row| row.0)
            .collect();
        assert!(
            ids.iter().all(|id| id == "asset:SEC:AAPL:XNAS:logo"),
            "{ids:?}"
        );
    }

    /// The largest image row, serialized as the outbox does and encrypted with
    /// the real key path, fits the relay's per-event payload cap of 350,000
    /// chars (wealthfolio-cloud `payload: z.string().max(350000)`). A goal
    /// cover is the worst case: the longest MIME type, and the shortest
    /// prefix, so the longest owner id within the 256-character id limit.
    #[test]
    fn largest_image_event_fits_the_relay_cap() {
        use wealthfolio_core::entity_images::MAX_ENTITY_IMAGE_BYTES;
        use wealthfolio_core::sync::MAX_SYNC_ENTITY_ID_LEN;
        use wealthfolio_device_sync::crypto;

        const RELAY_MAX_EVENT_PAYLOAD_CHARS: usize = 350_000;
        let owner = EntityImageOwner::Goal;
        let prefix_len = key(owner, "x").id().len() - 1;
        let entity_id = "g".repeat(MAX_SYNC_ENTITY_ID_LEN - prefix_len);
        let slot = key(owner, &entity_id);
        slot.check_writable().expect("longest writable id");
        assert_eq!(slot.id().len(), MAX_SYNC_ENTITY_ID_LEN);

        let row = EntityImageDB {
            id: slot.id(),
            entity_type: owner.as_str().to_string(),
            entity_id,
            role: owner.role().as_str().to_string(),
            mime_type: owner.role().mime_type().to_string(),
            // Canonical base64 of the largest accepted image.
            data: "A".repeat(MAX_ENTITY_IMAGE_BYTES.div_ceil(3) * 4),
            sha256: "0".repeat(64),
            width: 1400,
            height: 580,
            created_at: "2026-11-29T21:56:26.440073123+00:00".to_string(),
            updated_at: "2026-11-29T21:56:26.440073123+00:00".to_string(),
        };
        let request = crate::sync::outbox_request_for_model(
            &row,
            wealthfolio_core::sync::SyncOperation::Create,
        )
        .expect("outbox request");
        let plaintext = serde_json::to_string(&request.payload).expect("serialize payload");
        let dek = crypto::derive_dek(&crypto::generate_root_key(), 1).expect("dek");
        let encrypted = crypto::encrypt(&dek, &plaintext).expect("encrypt");
        assert!(
            encrypted.len() <= RELAY_MAX_EVENT_PAYLOAD_CHARS,
            "{} chars",
            encrypted.len()
        );
    }
}
